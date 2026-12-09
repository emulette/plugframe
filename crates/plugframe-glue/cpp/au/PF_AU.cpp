// A plugframe plugin as an AU v2 effect: one input, one output, in one of the plugin's layouts. The SDK's effect base
// pulls the input and handles the stream formats and the class info; this hands each host call on to the Rust
// instance, which it holds.
//
// - The main elements start in the plugin's default layout's channels. Each element offers the channel layout tags of
//   the layouts it takes, and processing is set up in the layout the host set: the one its tag's channel labels are,
//   or, where the host set none, the plugin's first of as many channels. The channels come to the plugin in
//   plugframe's order, which a tag's need not be in.
// - A plugin with a key input has a second input element, Sidechain, mono, stereo or one of the plugin's layouts,
//   which each render pulls before the main input and hands the plugin as the key; an element the host feeds nothing
//   gives no key.
// - The parameters are the plugin's, each group of them a clump, without plugframe's host bypass: AU has its own, the bypass property, which the
//   render passes on, so that the plugin keeps its latency while bypassed. Hosts set and schedule them through the SDK's
//   global element, which passes each value on to plugframe at the frame of the next render it names. A parameter that
//   changes the latency is not set in real time; set on the main thread, it makes the processor again with the new
//   latency and tells the host, and set on another, the main thread's timer does so.
// - Processing is set up when the host initializes the unit, and ends when it uninitializes it; a reset clears what
//   the processor holds.
// - Each block goes to the plugin with the transport the host callbacks give during the render.
// - What the plugin tells the host, its latency, its tail and a changed state, reaches the host from a timer on the
//   main thread, where the host's listeners expect to be called: a parameter that changes the latency, set from another
//   thread, is noted there, and the processor is made again on the main thread. So is the latency of processing that a
//   host sets up on another thread, as it initializes the unit. A host that never runs the main thread's run loop
//   learns of none of them. The timer's work on the plugin holds a lock of the unit's, which the host's calls that set
//   processing up, end or reset it and its changes to the listeners take too, and waits for none: a tick that finds one
//   under way skips. The timer calls the host's listeners holding no lock a host's call takes, so a listener may wait
//   for another thread that calls the unit.
// - Continuous parameters have their values as plugframe's text, without the unit, which the host shows beside it.
// - Offline rendering comes as a property the SDK does not handle.
// - The class info holds plugframe's state under a key of its own: AU has one state for sessions and presets alike.
// - The editor's view comes from a view factory class the Rust side registers; a private property gives the view the
//   unit's instance.

#include <AudioToolbox/AudioFormat.h>
#include <AudioToolbox/AudioUnitUtilities.h>
#include <AudioUnitSDK/AUEffectBase.h>
#include <CoreFoundation/CoreFoundation.h>
#include <dispatch/dispatch.h>
#include <pthread.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <cstddef>
#include <condition_variable>
#include <cstring>
#include <memory>
#include <mutex>
#include <vector>

#include "plugframe.h"
#include "plugframe_au.h"

namespace
{

constexpr UInt32 cPF_MaxChannels = PF_MAX_CHANNELS;
/// The longest name of a factory preset, in UTF-8 bytes with its nul.
constexpr size_t cPF_PresetNameBytes = 256;
/// An infinite tail, as AU has none: an hour.
constexpr Float64 cPF_InfiniteTailSeconds = 3600.0;
constexpr size_t cPF_TextCapacity = 256;

/// The input element the key comes in on, for a plugin with a key input.
constexpr AudioUnitElement cPF_KeyElement = 1;

/// The class info's key for plugframe's state.
CFStringRef StateKey()
{
	return CFSTR("PlugframeState");
}

/// The layouts, by number: the plugin's, without an instance.
std::vector<uint32_t> Layouts()
{
	std::vector<uint32_t> layouts(plugframe_layouts(nullptr, 0));
	plugframe_layouts(layouts.data(), static_cast<uint32_t>(layouts.size()));
	return layouts;
}

/// The channel layout tags an AU offers for layouts.
std::vector<AudioChannelLayoutTag> Tags(const std::vector<uint32_t>& layouts)
{
	std::vector<AudioChannelLayoutTag> tags;
	for (const uint32_t layout : layouts)
	{
		std::vector<uint32_t> each(plugframe_au_tags(layout, nullptr, 0));
		plugframe_au_tags(layout, each.data(), static_cast<uint32_t>(each.size()));
		tags.insert(tags.end(), each.begin(), each.end());
	}
	return tags;
}

/// Tells the host of unit, an AU of any kind, that its latency changed as processing was set up anew, as initializing
/// it does: at once on the main thread, where the host's listeners expect to be called, and elsewhere by setting toTell,
/// for the main thread's timer. The timer tells it without comparing the latency with the one the host was last told,
/// which setting processing up already made the new one.
void TellSetUpLatency(ausdk::AUBase& unit, std::atomic<bool>& toTell)
{
	if (pthread_main_np() != 0)
		unit.PropertyChanged(kAudioUnitProperty_Latency, kAudioUnitScope_Global, 0);
	else
		toTell.store(true, std::memory_order_release);
}

/// The labels of the channels of the layout tag names, in its order, as the system gives them; none where it gives
/// none. An element's layout always has a tag: the SDK sets only the tags the element offers.
std::vector<uint32_t> Labels(AudioChannelLayoutTag tag)
{
	UInt32 size = 0;
	if (AudioFormatGetPropertyInfo(kAudioFormatProperty_ChannelLayoutForTag, sizeof(tag), &tag, &size) != noErr ||
	    size < offsetof(AudioChannelLayout, mChannelDescriptions))
		return {};
	// Whole layouts, as the SDK holds a variable-length one, for its alignment.
	std::vector<AudioChannelLayout> expanded((size + sizeof(AudioChannelLayout) - 1) / sizeof(AudioChannelLayout));
	if (AudioFormatGetProperty(kAudioFormatProperty_ChannelLayoutForTag, sizeof(tag), &tag, &size, expanded.data()) !=
	    noErr)
		return {};
	const AudioChannelLayout& described = expanded.front();
	std::vector<uint32_t> labels;
	for (UInt32 channel = 0; channel < described.mNumberChannelDescriptions; channel++)
		labels.push_back(described.mChannelDescriptions[channel].mChannelLabel);
	return labels;
}

/// An element's layout, and for each of its channels in plugframe's order, the element's channel it is.
struct PF_ElementLayout
{
	uint32_t layout{ PF_LAYOUT_NONE };
	std::array<uint32_t, PF_MAX_CHANNELS> order{};

	/// Whether other has the same layout, its channels in the same order.
	[[nodiscard]] bool Same(const PF_ElementLayout& other) const
	{
		const uint32_t channels = plugframe_layout_channels(layout);
		return layout == other.layout && std::equal(order.begin(), order.begin() + channels, other.order.begin());
	}
};

/// text as a CFString the caller owns; an empty one when it is not UTF-8.
CFStringRef String(const char* text)
{
	CFStringRef const string = CFStringCreateWithCString(nullptr, text, kCFStringEncodingUTF8);
	return string ? string : CFSTR("");
}

} // namespace

AUSDK_BEGIN_NO_RT_WARNINGS

class PF_AU final : public ausdk::AUEffectBase
{
public:
	explicit PF_AU(AudioComponentInstance unit)
		: AUEffectBase(unit, true)
		, mPlugin(plugframe_new("AU", PF_KIND_EFFECT))
		, mSidechain(plugframe_sidechain())
		, mLayouts(Layouts())
	{
		plugframe_glue_abi_12();
		// The host fails to open the unit, rather than stopping, when the plugin panicked as it was made.
		ausdk::ThrowExceptionIf(mPlugin == nullptr, kAudioUnitErr_FailedInitialization);
		for (const uint32_t layout : mLayouts)
		{
			const auto channels = static_cast<SInt16>(plugframe_layout_channels(layout));
			if (std::none_of(mChannelInfo.begin(), mChannelInfo.end(),
			                 [channels](const AUChannelInfo& info) { return info.inChannels == channels; }))
				mChannelInfo.push_back(AUChannelInfo{ channels, channels });
		}
		mTags = Tags(mLayouts);
		mKeyLayouts = { PF_LAYOUT_MONO, PF_LAYOUT_STEREO };
		for (const uint32_t layout : mLayouts)
			if (std::find(mKeyLayouts.begin(), mKeyLayouts.end(), layout) == mKeyLayouts.end())
				mKeyLayouts.push_back(layout);
		mKeyTags = Tags(mKeyLayouts);
		const UInt32 count = plugframe_parameter_count(mPlugin);
		mIds.reserve(count);
		for (UInt32 index = 0; index < count; index++)
		{
			const PfParameterInfo info = plugframe_parameter_info(mPlugin, index);
			mIds.push_back(info.id);
			Globals()->SetParameter(info.id, static_cast<AudioUnitParameterValue>(plugframe_parameter_value(mPlugin, index)));
		}
		const UInt32 presets = plugframe_preset_count(mPlugin);
		for (UInt32 index = 0; index < presets; index++)
		{
			std::array<char, cPF_PresetNameBytes> name{};
			plugframe_preset_name(mPlugin, index, name.data(), name.size());
			mPresets.push_back(AUPreset{ static_cast<SInt32>(index),
			                             CFStringCreateWithCString(nullptr, name.data(), kCFStringEncodingUTF8) });
		}
		mNotices->owner = this;
		OnMain(mNotices, &Notices::Start);
	}

	~PF_AU() override
	{
		{
			const std::lock_guard<std::recursive_mutex> held(mNotices->lock);
			mNotices->owner = nullptr;
		}
		OnMain(mNotices, &Notices::Stop);
		for (const AUPreset& preset : mPresets)
			if (preset.presetName)
				CFRelease(preset.presetName);
		plugframe_free(mPlugin);
	}

	PF_AU(const PF_AU&) = delete;
	PF_AU(PF_AU&&) = delete;
	PF_AU& operator=(const PF_AU&) = delete;
	PF_AU& operator=(PF_AU&&) = delete;

	/// The main elements in the plugin's default layout's channels, which the base makes stereo, and the key's element,
	/// named for the host, once the base made the main ones.
	void CreateExtendedElements() override
	{
		const auto channels = static_cast<UInt32>(plugframe_layout_channels(plugframe_layout(mPlugin)));
		for (ausdk::AUIOElement* const element : { static_cast<ausdk::AUIOElement*>(&Input(0)),
		                                           static_cast<ausdk::AUIOElement*>(&Output(0)) })
		{
			AudioStreamBasicDescription format = element->GetStreamFormat();
			format.mChannelsPerFrame = channels;
			element->SetStreamFormat(format);
		}
		if (!mSidechain)
			return;
		SetNumberOfElements(kAudioUnitScope_Input, cPF_KeyElement + 1);
		Input(cPF_KeyElement).SetName(CFSTR("Sidechain"));
	}

	OSStatus Initialize() override
	{
		const OSStatus result = AUEffectBase::Initialize();
		if (result != noErr)
			return result;
		if (!SetUp())
			return kAudioUnitErr_FormatNotSupported;
		TellSetUpLatency(*this, mNotices->latencyToTell);
		return noErr;
	}

	/// Sets processing up in the elements' layouts, holding the work lock; whether the plugin took them.
	bool SetUp()
	{
		const std::lock_guard<std::recursive_mutex> work(mNotices->work);
		// The input and the output have one layout, their channels in one order: a buffer processed in place is the same
		// channel on both sides.
		mLayout = LayoutOf(kAudioUnitScope_Input, 0, mLayouts);
		mKeyLayout = mSidechain ? LayoutOf(kAudioUnitScope_Input, cPF_KeyElement, mKeyLayouts) : PF_ElementLayout{};
		if (mLayout.layout == PF_LAYOUT_NONE || !mLayout.Same(LayoutOf(kAudioUnitScope_Output, 0, mLayouts)) ||
		    (mSidechain && mKeyLayout.layout == PF_LAYOUT_NONE) ||
		    !plugframe_prepare(mPlugin, GetSampleRate(), mLayout.layout, mLayout.layout, mKeyLayout.layout,
		                       GetMaxFramesPerSlice()))
			return false;
		mChannels = plugframe_layout_channels(mLayout.layout);
		const UInt32 keyChannels = plugframe_layout_channels(mKeyLayout.layout);
		mKeyLayoutChannels = keyChannels;
		for (UInt32 channel = 0; channel < keyChannels; channel++)
			mKeyCopy[channel].assign(GetMaxFramesPerSlice(), 0.0F);
		// The key's copies in plugframe's order.
		for (UInt32 channel = 0; channel < keyChannels; channel++)
			mKey[channel] = mKeyCopy[mKeyLayout.order[channel]].data();
		mPrepared = true;
		return true;
	}

	void Cleanup() override
	{
		{
			const std::lock_guard<std::recursive_mutex> work(mNotices->work);
			plugframe_stop(mPlugin);
			mPrepared = false;
		}
		AUEffectBase::Cleanup();
	}

	/// The host's next render does not follow on from the last: the processor forgets what it holds.
	OSStatus Reset(AudioUnitScope inScope, AudioUnitElement inElement) override
	{
		const OSStatus result = AUEffectBase::Reset(inScope, inElement);
		const std::lock_guard<std::recursive_mutex> work(mNotices->work);
		plugframe_reset(mPlugin);
		return result;
	}

	/// A listener added or removed while the timer copies the listeners to call waits for the copy, and one removed off
	/// the main thread while the timer calls it waits for the call to end, so that the host may free its context then.
	OSStatus AddPropertyListener(
		AudioUnitPropertyID inID, AudioUnitPropertyListenerProc inProc, void* inProcRefCon) override
	{
		const std::lock_guard<std::recursive_mutex> work(mNotices->work);
		return AUEffectBase::AddPropertyListener(inID, inProc, inProcRefCon);
	}

	OSStatus RemovePropertyListener(AudioUnitPropertyID inID, AudioUnitPropertyListenerProc inProc, void* inProcRefCon,
	                                bool refConSpecified) override
	{
		std::unique_lock<std::recursive_mutex> work(mNotices->work);
		const OSStatus result = AUEffectBase::RemovePropertyListener(inID, inProc, inProcRefCon, refConSpecified);
		if (pthread_main_np() == 0)
			mNotices->called.wait(work, [&] {
				const Notices::Call& call = mNotices->call;
				return !call.on || call.id != inID || call.proc != inProc ||
				       (refConSpecified && call.refCon != inProcRefCon);
			});
		return result;
	}

	/// The channels of each of the plugin's layouts, as many in as out.
	UInt32 SupportedNumChannels(const AUChannelInfo** outInfo) override
	{
		if (outInfo)
			*outInfo = mChannelInfo.data();
		return static_cast<UInt32>(mChannelInfo.size());
	}

	/// The tags of the layouts each element takes: the main ones the plugin's, the key's mono, stereo and the plugin's.
	std::vector<AudioChannelLayoutTag> GetChannelLayoutTags(AudioUnitScope inScope, AudioUnitElement inElement) override
	{
		if (mSidechain && inScope == kAudioUnitScope_Input && inElement == cPF_KeyElement)
			return mKeyTags;
		if ((inScope == kAudioUnitScope_Input || inScope == kAudioUnitScope_Output) && inElement == 0)
			return mTags;
		return AUEffectBase::GetChannelLayoutTags(inScope, inElement);
	}

	Float64 GetLatency() AUSDK_RTSAFE override
	{
		return static_cast<Float64>(plugframe_latency(mPlugin)) / GetSampleRate();
	}

	bool SupportsTail() AUSDK_RTSAFE override { return true; }

	Float64 GetTailTime() AUSDK_RTSAFE override
	{
		const int64_t tail = plugframe_tail(mPlugin);
		return tail < 0 ? cPF_InfiniteTailSeconds : static_cast<Float64>(tail) / GetSampleRate();
	}

	OSStatus GetParameterList(AudioUnitScope inScope, AudioUnitParameterID* outParameterList,
	                          UInt32& outNumParameters) override
	{
		if (inScope != kAudioUnitScope_Global)
			return AUEffectBase::GetParameterList(inScope, outParameterList, outNumParameters);
		outNumParameters = static_cast<UInt32>(mIds.size());
		if (outParameterList)
			std::copy(mIds.begin(), mIds.end(), outParameterList);
		return noErr;
	}

	OSStatus GetParameterInfo(AudioUnitScope inScope, AudioUnitParameterID inParameterID,
	                          AudioUnitParameterInfo& outParameterInfo) override
	{
		const int index = IndexOf(inScope, inParameterID);
		if (index < 0)
			return kAudioUnitErr_InvalidParameter;
		const PfParameterInfo info = plugframe_parameter_info(mPlugin, static_cast<uint32_t>(index));
		std::array<char, cPF_TextCapacity> text{};
		plugframe_parameter_label(mPlugin, static_cast<uint32_t>(index), PF_LABEL_NAME, text.data(), text.size());
		FillInParameterName(outParameterInfo, String(text.data()), true);
		const uint32_t group = plugframe_parameter_group(mPlugin, static_cast<uint32_t>(index));
		if (group != 0)
			HasClump(outParameterInfo, group);
		outParameterInfo.flags |= kAudioUnitParameterFlag_IsReadable | kAudioUnitParameterFlag_IsWritable;
		if (!info.choice && !info.toggle)
			outParameterInfo.flags |= kAudioUnitParameterFlag_ValuesHaveStrings;
		if (!info.automatable)
			outParameterInfo.flags |= kAudioUnitParameterFlag_NonRealTime;
		if (info.logarithmic)
			outParameterInfo.flags |= kAudioUnitParameterFlag_DisplayLogarithmic;
		if (info.choice)
			outParameterInfo.unit = kAudioUnitParameterUnit_Indexed;
		else if (info.toggle)
			outParameterInfo.unit = kAudioUnitParameterUnit_Boolean;
		else
		{
			text.fill(0);
			plugframe_parameter_label(mPlugin, static_cast<uint32_t>(index), PF_LABEL_UNIT, text.data(), text.size());
			if (text[0] != 0)
			{
				outParameterInfo.unit = kAudioUnitParameterUnit_CustomUnit;
				outParameterInfo.unitName = String(text.data());
			}
			else
				outParameterInfo.unit = kAudioUnitParameterUnit_Generic;
		}
		outParameterInfo.minValue = static_cast<AudioUnitParameterValue>(info.min);
		outParameterInfo.maxValue = static_cast<AudioUnitParameterValue>(info.max);
		outParameterInfo.defaultValue = static_cast<AudioUnitParameterValue>(info.default_value);
		return noErr;
	}

	OSStatus GetParameterValueStrings(AudioUnitScope inScope, AudioUnitParameterID inParameterID,
	                                  CFArrayRef* outStrings) override
	{
		const int index = IndexOf(inScope, inParameterID);
		if (index < 0)
			return kAudioUnitErr_InvalidProperty;
		const PfParameterInfo info = plugframe_parameter_info(mPlugin, static_cast<uint32_t>(index));
		if (!info.choice)
			return kAudioUnitErr_InvalidProperty;
		if (!outStrings)
			return noErr;
		CFMutableArrayRef const strings = CFArrayCreateMutable(nullptr, info.steps + 1, &kCFTypeArrayCallBacks);
		for (uint32_t step = 0; step <= info.steps; step++)
		{
			std::array<char, cPF_TextCapacity> text{};
			plugframe_parameter_text(mPlugin, static_cast<uint32_t>(index), static_cast<double>(step), text.data(),
			                         text.size());
			CFStringRef const label = String(text.data());
			CFArrayAppendValue(strings, label);
			CFRelease(label);
		}
		*outStrings = strings;
		return noErr;
	}

	/// The value takes effect from the frame of the next render the offset names, which plugframe splits the render at.
	OSStatus SetParameter(AudioUnitParameterID inID, AudioUnitScope inScope, AudioUnitElement inElement,
	                      AudioUnitParameterValue inValue, UInt32 inBufferOffsetInFrames) override
	{
		const OSStatus result = AUEffectBase::SetParameter(inID, inScope, inElement, inValue, inBufferOffsetInFrames);
		const int index = IndexOf(inScope, inID);
		if (result == noErr && index >= 0 &&
		    plugframe_set_parameter_at(mPlugin, static_cast<uint32_t>(index), inValue, inBufferOffsetInFrames))
		{
			LatencyMayChange();
		}
		return result;
	}

	/// Scheduled parameters reach plugframe through SetParameter, each at its frame, rather than the SDK's own slicing
	/// of the render: plugframe splits the render itself, without allocating, and keeps the transport of the whole
	/// render. A ramp is its value at its start, or at the render's first frame for one that began before it, and its end
	/// value at its end.
	[[nodiscard]] bool CanScheduleParameters() const AUSDK_RTSAFE override { return false; }

	OSStatus ScheduleParameter(const AudioUnitParameterEvent* inParameterEvent, UInt32 inNumEvents) AUSDK_RTSAFE override
	{
		for (UInt32 index = 0; index < inNumEvents; index++)
		{
			const AudioUnitParameterEvent& event = inParameterEvent[index];
			if (event.eventType == kParameterEvent_Immediate)
			{
				const auto& immediate = event.eventValues.immediate;
				SetParameter(event.parameter, event.scope, event.element, immediate.value, immediate.bufferOffset);
				continue;
			}
			// A ramp that began before this render, as a host sends one again for each render it spans, starts here at
			// the value it has reached; one that ended before it is its end value.
			const auto& ramp = event.eventValues.ramp;
			const SInt64 start = ramp.startBufferOffset;
			const SInt64 end = start + static_cast<SInt64>(ramp.durationInFrames);
			if (end > 0)
			{
				const AudioUnitParameterValue reached =
					start < 0 ? ramp.startValue + (ramp.endValue - ramp.startValue) * static_cast<AudioUnitParameterValue>(
					                                                                     -start) /
					                                  static_cast<AudioUnitParameterValue>(ramp.durationInFrames)
					          : ramp.startValue;
				SetParameter(event.parameter, event.scope, event.element, reached,
				             static_cast<UInt32>(std::max<SInt64>(start, 0)));
			}
			SetParameter(event.parameter, event.scope, event.element, ramp.endValue,
			             static_cast<UInt32>(std::max<SInt64>(end, 0)));
		}
		return noErr;
	}

	/// The name of a clump, which is a group of the plugin's parameters, numbered from 1 as the glue numbers them.
	OSStatus CopyClumpName(AudioUnitScope inScope, UInt32 inClumpID, UInt32 /*inDesiredNameLength*/,
	                       CFStringRef* outClumpName) override
	{
		if (inScope != kAudioUnitScope_Global)
			return kAudioUnitErr_InvalidScope;
		std::array<char, cPF_TextCapacity> text{};
		if (!plugframe_group_name(mPlugin, inClumpID, text.data(), text.size()))
			return kAudioUnitErr_InvalidPropertyValue;
		*outClumpName = String(text.data());
		return noErr;
	}

	OSStatus GetPropertyInfo(AudioUnitPropertyID inID, AudioUnitScope inScope, AudioUnitElement inElement,
	                         UInt32& outDataSize, bool& outWritable) override
	{
		if (inScope == kAudioUnitScope_Global)
		{
			switch (inID)
			{
				case kAudioUnitProperty_OfflineRender:
					outDataSize = sizeof(UInt32);
					outWritable = true;
					return noErr;
				case kAudioUnitProperty_CocoaUI:
					outDataSize = sizeof(AudioUnitCocoaViewInfo);
					outWritable = false;
					return noErr;
				case PLUGFRAME_AU_PROPERTY_PLUGIN:
					outDataSize = sizeof(mPlugin);
					outWritable = false;
					return noErr;
				case kAudioUnitProperty_ParameterStringFromValue:
					outDataSize = sizeof(AudioUnitParameterStringFromValue);
					outWritable = false;
					return noErr;
				case kAudioUnitProperty_ParameterValueFromString:
					outDataSize = sizeof(AudioUnitParameterValueFromString);
					outWritable = false;
					return noErr;
				default: break;
			}
		}
		return AUEffectBase::GetPropertyInfo(inID, inScope, inElement, outDataSize, outWritable);
	}

	OSStatus GetProperty(AudioUnitPropertyID inID, AudioUnitScope inScope, AudioUnitElement inElement,
	                     void* outData) override
	{
		if (inScope == kAudioUnitScope_Global)
		{
			switch (inID)
			{
				case kAudioUnitProperty_OfflineRender:
				{
					const UInt32 offline = mOffline ? 1 : 0;
					std::memcpy(outData, &offline, sizeof(offline));
					return noErr;
				}
				case kAudioUnitProperty_CocoaUI:
				{
					const PfCocoaView view = plugframe_au_cocoa_view();
					if (!view.bundle || !view.class_name)
						return kAudioUnitErr_InvalidProperty;
					AudioUnitCocoaViewInfo info{};
					info.mCocoaAUViewBundleLocation = static_cast<CFURLRef>(view.bundle);
					info.mCocoaAUViewClass[0] = static_cast<CFStringRef>(view.class_name);
					std::memcpy(outData, &info, sizeof(info));
					return noErr;
				}
				case PLUGFRAME_AU_PROPERTY_PLUGIN:
					std::memcpy(outData, &mPlugin, sizeof(mPlugin));
					return noErr;
				case kAudioUnitProperty_ParameterStringFromValue:
				{
					AudioUnitParameterStringFromValue asked{};
					std::memcpy(&asked, outData, sizeof(asked));
					const int index = IndexOf(inScope, asked.inParamID);
					if (index < 0)
						return kAudioUnitErr_InvalidParameter;
					const double value = asked.inValue ? static_cast<double>(*asked.inValue)
					                                   : plugframe_parameter_value(mPlugin, static_cast<uint32_t>(index));
					std::array<char, cPF_TextCapacity> text{};
					if (!plugframe_parameter_text(mPlugin, static_cast<uint32_t>(index), value, text.data(), text.size()))
						return kAudioUnitErr_InvalidPropertyValue;
					asked.outString = String(text.data());
					std::memcpy(outData, &asked, sizeof(asked));
					return noErr;
				}
				case kAudioUnitProperty_ParameterValueFromString:
				{
					AudioUnitParameterValueFromString asked{};
					std::memcpy(&asked, outData, sizeof(asked));
					const int index = IndexOf(inScope, asked.inParamID);
					if (index < 0)
						return kAudioUnitErr_InvalidParameter;
					std::array<char, cPF_TextCapacity> text{};
					double value = 0.0;
					if (!asked.inString ||
					    !CFStringGetCString(asked.inString, text.data(), static_cast<CFIndex>(text.size()), kCFStringEncodingUTF8) ||
					    !plugframe_parameter_parse(mPlugin, static_cast<uint32_t>(index), text.data(), &value))
						return kAudioUnitErr_InvalidPropertyValue;
					asked.outValue = static_cast<AudioUnitParameterValue>(value);
					std::memcpy(outData, &asked, sizeof(asked));
					return noErr;
				}
				default: break;
			}
		}
		return AUEffectBase::GetProperty(inID, inScope, inElement, outData);
	}

	OSStatus SetProperty(AudioUnitPropertyID inID, AudioUnitScope inScope, AudioUnitElement inElement,
	                     const void* inData, UInt32 inDataSize) override
	{
		if (inScope == kAudioUnitScope_Global && inID == kAudioUnitProperty_OfflineRender)
		{
			if (inDataSize < sizeof(UInt32))
				return kAudioUnitErr_InvalidPropertyValue;
			UInt32 offline = 0;
			std::memcpy(&offline, inData, sizeof(offline));
			mOffline = offline != 0;
			plugframe_set_offline(mPlugin, mOffline);
			return noErr;
		}
		// The bypass is set here rather than by the base class, which resets the unit as the bypass ends: plugframe's
		// processor runs while bypassed, so that it is ready, with its audio, when the bypass ends. The editor bypasses
		// the unit through this property too: the host's listeners hear of it.
		if (inScope == kAudioUnitScope_Global && inID == kAudioUnitProperty_BypassEffect)
		{
			if (inDataSize < sizeof(UInt32))
				return kAudioUnitErr_InvalidPropertyValue;
			UInt32 bypassed = 0;
			std::memcpy(&bypassed, inData, sizeof(bypassed));
			SetBypassEffect(bypassed != 0);
			PropertyChanged(kAudioUnitProperty_BypassEffect, kAudioUnitScope_Global, 0);
			return noErr;
		}
		return AUEffectBase::SetProperty(inID, inScope, inElement, inData, inDataSize);
	}

	OSStatus SaveState(CFPropertyListRef* outData) override
	{
		const OSStatus result = AUEffectBase::SaveState(outData);
		if (result != noErr)
			return result;
		const PfBytes bytes = plugframe_save(mPlugin, false);
		CFDataRef const state = CFDataCreate(nullptr, bytes.data, static_cast<CFIndex>(bytes.len));
		plugframe_bytes_free(bytes);
		if (!state)
			return kAudio_MemFullError;
		// The base class makes the class info a mutable dictionary.
		auto* const classInfo = static_cast<CFMutableDictionaryRef>(const_cast<void*>(*outData));
		CFDictionarySetValue(classInfo, StateKey(), state);
		CFRelease(state);
		return noErr;
	}

	OSStatus RestoreState(CFPropertyListRef plist) override
	{
		if (!plist || CFGetTypeID(plist) != CFDictionaryGetTypeID())
			return kAudioUnitErr_InvalidPropertyValue;
		// The base class reads the parameters' values from the class info's data without checking its length, so broken
		// data is read past its end. plugframe's state holds the values, so the base class is given the class info
		// without the data, and checks it is this unit's.
		const auto classInfo = ausdk::Owned<CFMutableDictionaryRef>::from_create(
			CFDictionaryCreateMutableCopy(nullptr, 0, static_cast<CFDictionaryRef>(plist)));
		if (!*classInfo)
			return kAudio_MemFullError;
		CFDictionaryRemoveValue(*classInfo, CFSTR(kAUPresetDataKey));
		const OSStatus result = AUEffectBase::RestoreState(*classInfo);
		if (result != noErr)
			return result;
		const auto* const state =
			static_cast<CFDataRef>(CFDictionaryGetValue(static_cast<CFDictionaryRef>(plist), StateKey()));
		const uint32_t restored =
			state && CFGetTypeID(state) == CFDataGetTypeID()
				? plugframe_restore(mPlugin, CFDataGetBytePtr(state), static_cast<size_t>(CFDataGetLength(state)), false)
				: PF_RESTORED_NOTHING;
		// The element's parameters take the values plugframe holds: the state's, though the plugin did not take back its
		// own part of it, or, for a state plugframe refused, those from before, which the plugin goes on processing with.
		TakeValues(false);
		return restored == PF_RESTORED_ALL ? noErr : kAudioUnitErr_InvalidPropertyValue;
	}

	/// The plugin's factory presets, for the host's preset menu; none is no property.
	OSStatus GetPresets(CFArrayRef* outData) const override
	{
		if (mPresets.empty())
			return kAudioUnitErr_InvalidProperty;
		if (!outData)
			return noErr;
		CFMutableArrayRef const presets = CFArrayCreateMutable(nullptr, static_cast<CFIndex>(mPresets.size()), nullptr);
		if (!presets)
			return kAudio_MemFullError;
		for (const AUPreset& preset : mPresets)
			CFArrayAppendValue(presets, &preset);
		*outData = presets;
		return noErr;
	}

	/// The host chose a factory preset from its menu: the parameters take its values, and the host's listeners hear of
	/// each.
	OSStatus NewFactoryPresetSet(const AUPreset& inNewFactoryPreset) override
	{
		const SInt32 index = inNewFactoryPreset.presetNumber;
		if (index < 0 || static_cast<size_t>(index) >= mPresets.size() ||
		    !plugframe_apply_preset(mPlugin, static_cast<uint32_t>(index)))
			return kAudioUnitErr_InvalidPropertyValue;
		TakeValues(true);
		SetAFactoryPresetAsCurrent(mPresets[static_cast<size_t>(index)]);
		return noErr;
	}

	/// The key's element, in as many channels as one of its layouts.
	bool ValidFormat(AudioUnitScope inScope, AudioUnitElement inElement,
	                 const AudioStreamBasicDescription& inNewFormat) override
	{
		if (inScope == kAudioUnitScope_Input && inElement == cPF_KeyElement &&
		    std::none_of(mKeyLayouts.begin(), mKeyLayouts.end(), [&inNewFormat](uint32_t layout) {
			    return plugframe_layout_channels(layout) == inNewFormat.mChannelsPerFrame;
		    }))
			return false;
		return AUEffectBase::ValidFormat(inScope, inElement, inNewFormat);
	}

	/// Pulls the key, where the host feeds the key's element, and copies it before the base pulls the main input and
	/// processes: a host may render the main input into the buffers it gave the key.
	OSStatus Render(AudioUnitRenderActionFlags& ioActionFlags, const AudioTimeStamp& inTimeStamp,
	                UInt32 nFrames) AUSDK_RTSAFE override
	{
		mKeyChannels = 0;
		if (mSidechain)
		{
			ausdk::AUInputElement& key = Input(cPF_KeyElement);
			// The key's flags are its own: a silent key says nothing of the output.
			AudioUnitRenderActionFlags flags = 0;
			if (key.IsActive() && key.PullInput(flags, inTimeStamp, cPF_KeyElement, nFrames) == noErr)
			{
				const AudioBufferList& buffers = key.GetBufferList();
				const UInt32 channels = mKeyLayoutChannels;
				if (buffers.mNumberBuffers == channels)
				{
					// Copied in the element's order; mKey has them in plugframe's.
					for (UInt32 channel = 0; channel < channels; channel++)
						std::memcpy(mKeyCopy[channel].data(), buffers.mBuffers[channel].mData, nFrames * sizeof(float));
					mKeyChannels = channels;
				}
			}
		}
		return AUEffectBase::Render(ioActionFlags, inTimeStamp, nFrames);
	}

	OSStatus ProcessBufferLists(AudioUnitRenderActionFlags& /*ioActionFlags*/, const AudioBufferList& inBuffer,
	                            AudioBufferList& outBuffer, UInt32 inFramesToProcess) AUSDK_RTSAFE override
	{
		const UInt32 channels = mChannels;
		if (inBuffer.mNumberBuffers != channels || outBuffer.mNumberBuffers != channels)
			return kAudioUnitErr_FormatNotSupported;
		plugframe_set_bypass(mPlugin, IsBypassEffect());
		// In plugframe's order: the element's channel each of the layout's is.
		std::array<const float*, cPF_MaxChannels> inputs{};
		std::array<float*, cPF_MaxChannels> outputs{};
		for (UInt32 channel = 0; channel < channels; channel++)
		{
			const uint32_t theirs = mLayout.order[channel];
			inputs[channel] = static_cast<const float*>(inBuffer.mBuffers[theirs].mData);
			outputs[channel] = static_cast<float*>(outBuffer.mBuffers[theirs].mData);
		}
		plugframe_process(mPlugin, inputs.data(), channels, outputs.data(), channels, inFramesToProcess,
		                  mKeyChannels > 0 ? mKey.data() : nullptr, mKeyChannels, Transport());
		return noErr;
	}

protected:
	/// plugframe bypasses itself, keeping the latency.
	bool ShouldBypassEffect() AUSDK_RTSAFE override { return false; }

private:
	/// The layout the host gave the element of scope, and its channels' order: the one its channel layout tag's labels are,
	/// or, where the host set none, the first of layouts with as many channels, in plugframe's order.
	PF_ElementLayout LayoutOf(AudioUnitScope scope, AudioUnitElement element, const std::vector<uint32_t>& layouts)
	{
		PF_ElementLayout found;
		ausdk::AUIOElement& io = IOElement(scope, element);
		if (io.ChannelLayout().IsValid())
		{
			const std::vector<uint32_t> labels = Labels(io.ChannelLayout().Tag());
			found.layout =
				plugframe_au_layout(labels.data(), static_cast<uint32_t>(labels.size()), found.order.data());
			return found;
		}
		const UInt32 channels = io.GetStreamFormat().mChannelsPerFrame;
		for (const uint32_t layout : layouts)
			if (plugframe_layout_channels(layout) == channels)
			{
				found.layout = layout;
				break;
			}
		for (UInt32 channel = 0; channel < PF_MAX_CHANNELS; channel++)
			found.order[channel] = channel;
		return found;
	}

	/// Gives the element the parameters' values as plugframe holds them, after a state or a preset set them, telling the
	/// host's listeners of each when notify, and has the latency checked.
	void TakeValues(bool notify)
	{
		for (size_t index = 0; index < mIds.size(); index++)
		{
			Globals()->SetParameter(mIds[index], static_cast<AudioUnitParameterValue>(
			                                         plugframe_parameter_value(mPlugin, static_cast<uint32_t>(index))));
			if (notify)
			{
				const AudioUnitParameter parameter{ GetComponentInstance(), mIds[index], kAudioUnitScope_Global, 0 };
				AUParameterListenerNotify(nullptr, nullptr, &parameter);
			}
		}
		LatencyMayChange();
	}

	/// Checks the latency at once on the main thread. Making the processor again allocates and waits, and the host's
	/// listeners run where they are told: off the main thread, the render's above all, the change is only noted, for
	/// the timer.
	void LatencyMayChange()
	{
		if (pthread_main_np() != 0)
			CheckLatency();
		else
			mLatencyChecked.store(false, std::memory_order_release);
	}

	/// The latency the parameters give, made the processor's and told the host where it changed; on the main thread.
	void CheckLatency()
	{
		if (UpdateLatency())
			PropertyChanged(kAudioUnitProperty_Latency, kAudioUnitScope_Global, 0);
	}

	/// The latency the parameters give, made the processor's, holding the work lock; whether it changed. An AU host
	/// does not prepare the unit again for a new latency, as a VST3 host does: it reads the new latency and goes on
	/// rendering. So an initialized unit makes its processor again now, with the new latency, before the host reads it.
	bool UpdateLatency()
	{
		const std::lock_guard<std::recursive_mutex> work(mNotices->work);
		if (!plugframe_update_latency(mPlugin))
			return false;
		if (mPrepared)
			plugframe_restart(mPlugin);
		return true;
	}

	struct Notices;

	/// On the main thread, at each tick of the timer, unless a call that holds the work lock is under way: tells the host
	/// what the plugin told, and what changed off the main thread, the latency and the tail. The plugin's work and the
	/// copy of the listeners hold the work lock; the listeners are called without it, each only while it still listens,
	/// so that one may wait for a thread that calls the unit, but not for one that removes that listener. A listener may
	/// dispose of the unit on the main thread, whose listener list AudioToolbox goes on reading: the calls stop there.
	void TellNotices(Notices& notices)
	{
		std::array<AudioUnitPropertyID, 3> changed{};
		size_t count = 0;
		PropertyListeners listeners;
		{
			const std::unique_lock<std::recursive_mutex> work(notices.work, std::try_to_lock);
			if (!work.owns_lock())
				return;
			const uint32_t taken = plugframe_take_notices(mPlugin);
			const bool noted = !mLatencyChecked.exchange(true, std::memory_order_acq_rel);
			const bool setUp = notices.latencyToTell.exchange(false, std::memory_order_acq_rel);
			if ((((taken & PF_NOTICE_LATENCY) != 0 || noted) && UpdateLatency()) || setUp)
				changed[count++] = kAudioUnitProperty_Latency;
			if (plugframe_update_tail(mPlugin))
				changed[count++] = kAudioUnitProperty_TailTime;
			if ((taken & PF_NOTICE_STATE) != 0)
				changed[count++] = kAudioUnitProperty_ClassInfo;
			if (count == 0)
				return;
			listeners = GetPropertyListeners();
		}
		const AudioComponentInstance unit = GetComponentInstance();
		for (size_t index = 0; index < count; index++)
			for (const PropertyListener& listener : listeners)
			{
				if (listener.propertyID != changed[index])
					continue;
				{
					const std::lock_guard<std::recursive_mutex> work(notices.work);
					if (!Listens(listener))
						continue;
					notices.call = Notices::Call{ true, listener.propertyID, listener.listenerProc, listener.listenerRefCon };
				}
				listener.listenerProc(listener.listenerRefCon, unit, changed[index], kAudioUnitScope_Global, 0);
				{
					const std::lock_guard<std::recursive_mutex> work(notices.work);
					notices.call = Notices::Call{};
				}
				notices.called.notify_all();
				if (notices.owner != this)
					return;
			}
	}

	/// Whether listener is still among the unit's listeners.
	bool Listens(const PropertyListener& listener)
	{
		const std::lock_guard<std::recursive_mutex> work(mNotices->work);
		const PropertyListeners& now = GetPropertyListeners();
		return std::any_of(now.begin(), now.end(), [&](const PropertyListener& kept) {
			return kept.propertyID == listener.propertyID && kept.listenerProc == listener.listenerProc &&
			       kept.listenerRefCon == listener.listenerRefCon;
		});
	}

	/// The timer that tells the host the plugin's notices, shared with the main thread's work on it: the host may make and
	/// dispose of the unit on another thread, and the timer is started and stopped on the main one. The unit is gone once
	/// owner is null. It holds the unit's work lock too, which outlives a unit disposed of while the timer holds it.
	struct Notices : std::enable_shared_from_this<Notices>
	{
		std::recursive_mutex lock;
		std::recursive_mutex work;

		/// The listener the timer calls, under the work lock.
		struct Call
		{
			bool on{ false };
			AudioUnitPropertyID id{ 0 };
			AudioUnitPropertyListenerProc proc{ nullptr };
			void* refCon{ nullptr };
		};
		Call call;
		/// Told as a call of the timer's ends.
		std::condition_variable_any called;
		PF_AU* owner{ nullptr };
		PfTimer* timer{ nullptr };
		/// Set where processing was set up off the main thread, for the timer to tell the host its latency.
		std::atomic<bool> latencyToTell{ false };

		static void Start(Notices& notices)
		{
			const std::lock_guard<std::recursive_mutex> held(notices.lock);
			if (notices.owner && !notices.timer)
				notices.timer = plugframe_timer_start(&notices, &Notices::Tick);
		}

		static void Stop(Notices& notices)
		{
			const std::lock_guard<std::recursive_mutex> held(notices.lock);
			plugframe_timer_stop(notices.timer);
			notices.timer = nullptr;
		}

		static void Tick(void* context) noexcept
		{
			auto& notices = *static_cast<Notices*>(context);
			// Kept through the tick, whatever the host does in its listeners.
			const std::shared_ptr<Notices> kept = notices.shared_from_this();
			const std::lock_guard<std::recursive_mutex> held(notices.lock);
			if (notices.owner)
				notices.owner->TellNotices(notices);
		}
	};

	/// Runs work on notices on the main thread: at once on it, otherwise as the main queue gets to it, notices kept until
	/// then.
	static void OnMain(const std::shared_ptr<Notices>& notices, void (*work)(Notices&))
	{
		if (pthread_main_np() != 0)
		{
			work(*notices);
			return;
		}
		struct Queued
		{
			std::shared_ptr<Notices> notices;
			void (*work)(Notices&);
		};
		dispatch_async_f(dispatch_get_main_queue(), new Queued{ notices, work }, [](void* context) {
			const std::unique_ptr<Queued> queued(static_cast<Queued*>(context));
			queued->work(*queued->notices);
		});
	}

	/// The index of the parameter with id, in the global scope; -1 for none.
	int IndexOf(AudioUnitScope scope, AudioUnitParameterID id) const
	{
		if (scope != kAudioUnitScope_Global)
			return -1;
		for (size_t index = 0; index < mIds.size(); index++)
			if (mIds[index] == id)
				return static_cast<int>(index);
		return -1;
	}

	/// What the host callbacks say about the block being rendered: tempo and musical position, the bar and time
	/// signature, and the transport. A host without a callback, or one whose callback fails, leaves its part unsaid: a
	/// stopped transport with no position.
	PfTransport Transport()
	{
		PfTransport transport{};
		const HostCallbackInfo& callbacks = GetHostCallbackInfo();
		if (callbacks.beatAndTempoProc)
		{
			Float64 beat = 0.0;
			Float64 tempo = 0.0;
			if (callbacks.beatAndTempoProc(callbacks.hostUserData, &beat, &tempo) == noErr)
			{
				transport.tempo = tempo;
				transport.has_beats = true;
				transport.beats = beat;
			}
		}
		if (callbacks.musicalTimeLocationProc)
		{
			UInt32 toNextBeat = 0;
			Float32 numerator = 0.0F;
			UInt32 denominator = 0;
			Float64 downBeat = 0.0;
			if (callbacks.musicalTimeLocationProc(callbacks.hostUserData, &toNextBeat, &numerator, &denominator,
			                                      &downBeat) == noErr)
			{
				transport.has_bar_start = true;
				transport.bar_start = downBeat;
				if (numerator >= 1.0F && denominator > 0)
				{
					transport.time_signature_numerator = static_cast<uint32_t>(numerator);
					transport.time_signature_denominator = denominator;
				}
			}
		}
		Boolean playing = false;
		Boolean recording = false;
		Boolean changed = false;
		Boolean cycling = false;
		Float64 sample = 0.0;
		Float64 cycleStart = 0.0;
		Float64 cycleEnd = 0.0;
		OSStatus result = kAudioUnitErr_CannotDoInCurrentContext;
		if (callbacks.transportStateProc2)
			result = callbacks.transportStateProc2(callbacks.hostUserData, &playing, &recording, &changed, &sample,
			                                       &cycling, &cycleStart, &cycleEnd);
		else if (callbacks.transportStateProc)
			result = callbacks.transportStateProc(callbacks.hostUserData, &playing, &changed, &sample, &cycling,
			                                      &cycleStart, &cycleEnd);
		if (result != noErr)
			return transport;
		transport.playing = playing;
		transport.recording = recording;
		transport.looping = cycling;
		transport.has_position = true;
		transport.position = static_cast<int64_t>(sample);
		if (cycling)
		{
			transport.has_loop_range = true;
			transport.loop_start = cycleStart;
			transport.loop_end = cycleEnd;
		}
		return transport;
	}

	PfPlugin* const mPlugin;
	/// The plugin takes a key input, on the key's element.
	const bool mSidechain;
	/// The layouts the main elements take, the plugin's, and the key's: mono, stereo and the plugin's.
	const std::vector<uint32_t> mLayouts;
	std::vector<uint32_t> mKeyLayouts;
	/// The channels of each of the plugin's layouts, as many in as out, and the tags of the layouts each element takes.
	std::vector<AUChannelInfo> mChannelInfo;
	std::vector<AudioChannelLayoutTag> mTags;
	std::vector<AudioChannelLayoutTag> mKeyTags;
	/// The layout processing is set up in, of the input and the output, and its channels; the key's layout.
	PF_ElementLayout mLayout;
	UInt32 mChannels{ 0 };
	PF_ElementLayout mKeyLayout;
	UInt32 mKeyLayoutChannels{ 0 };
	/// The key as the host gave it in this render, in its element's order, held in buffers of the slice's most frames.
	std::array<std::vector<float>, cPF_MaxChannels> mKeyCopy;
	/// The key the render pulled, for the block it processes: its channels in plugframe's order, none where the host
	/// feeds no key.
	std::array<const float*, cPF_MaxChannels> mKey{};
	UInt32 mKeyChannels{ 0 };
	/// Each parameter's id, by index.
	std::vector<AudioUnitParameterID> mIds;
	/// The factory presets, by index, with their names.
	std::vector<AUPreset> mPresets;
	/// The host renders offline.
	bool mOffline{ false };
	/// Cleared where a parameter that changes the latency was set off the main thread, for the timer to check it.
	std::atomic<bool> mLatencyChecked{ true };
	/// Processing is set up, from a set-up the plugin took to the cleanup; under the work lock.
	bool mPrepared{ false };
	std::shared_ptr<Notices> mNotices{ std::make_shared<Notices>() };
};

AUSDK_END_NO_RT_WARNINGS

AUSDK_COMPONENT_ENTRY(ausdk::AUBaseFactory, PF_AU)
