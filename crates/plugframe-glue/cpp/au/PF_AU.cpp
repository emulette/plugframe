// A plugframe plugin as an AU v2 effect: one input, one output, mono or stereo. The SDK's effect base pulls the input
// and handles the stream formats and the class info; this hands each host call on to the Rust instance, which it holds.
//
// - A plugin with a key input has a second input element, Sidechain, mono or stereo, which each render pulls before
//   the main input and hands the plugin as the key; an element the host feeds nothing gives no key.
// - The parameters are the plugin's, each group of them a clump, without plugframe's host bypass: AU has its own, the bypass property, which the
//   render passes on, so that the plugin keeps its latency while bypassed. Hosts set and schedule them through the SDK's
//   global element, which passes each value on to plugframe at the frame of the next render it names. A parameter that
//   changes the latency is not set in real time; setting it makes the processor again with the new latency and tells
//   the host.
// - Processing is set up when the host initializes the unit, and ends when it uninitializes it; a reset clears what
//   the processor holds.
// - Each block goes to the plugin with the transport the host callbacks give during the render.
// - Offline rendering comes as a property the SDK does not handle.
// - The class info holds plugframe's state under a key of its own: AU has one state for sessions and presets alike.
// - The editor's view comes from a view factory class the Rust side registers; a private property gives the view the
//   unit's instance.

#include <AudioToolbox/AudioUnitUtilities.h>
#include <AudioUnitSDK/AUEffectBase.h>
#include <CoreFoundation/CoreFoundation.h>

#include <algorithm>
#include <array>
#include <cstring>
#include <vector>

#include "plugframe.h"
#include "plugframe_au.h"

namespace
{

constexpr std::array<AUChannelInfo, 2> cPF_Channels{ { { 1, 1 }, { 2, 2 } } };
constexpr UInt32 cPF_MaxChannels = 2;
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
		, mPlugin(plugframe_new("AU"))
		, mSidechain(plugframe_sidechain())
	{
		plugframe_glue_abi_9();
		// The host fails to open the unit, rather than stopping, when the plugin panicked as it was made.
		ausdk::ThrowExceptionIf(mPlugin == nullptr, kAudioUnitErr_FailedInitialization);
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
	}

	~PF_AU() override
	{
		for (const AUPreset& preset : mPresets)
			if (preset.presetName)
				CFRelease(preset.presetName);
		plugframe_free(mPlugin);
	}

	PF_AU(const PF_AU&) = delete;
	PF_AU(PF_AU&&) = delete;
	PF_AU& operator=(const PF_AU&) = delete;
	PF_AU& operator=(PF_AU&&) = delete;

	/// The key's element, named for the host, once the base made the main ones.
	void CreateExtendedElements() override
	{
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
		if (!plugframe_prepare(mPlugin, GetSampleRate(), GetNumberOfChannels(), GetMaxFramesPerSlice()))
			return kAudioUnitErr_FormatNotSupported;
		for (std::vector<float>& channel : mKeyCopy)
			channel.assign(GetMaxFramesPerSlice(), 0.0F);
		PropertyChanged(kAudioUnitProperty_Latency, kAudioUnitScope_Global, 0);
		return noErr;
	}

	void Cleanup() override
	{
		plugframe_stop(mPlugin);
		AUEffectBase::Cleanup();
	}

	/// The host's next render does not follow on from the last: the processor forgets what it holds.
	OSStatus Reset(AudioUnitScope inScope, AudioUnitElement inElement) override
	{
		const OSStatus result = AUEffectBase::Reset(inScope, inElement);
		plugframe_reset(mPlugin);
		return result;
	}

	UInt32 SupportedNumChannels(const AUChannelInfo** outInfo) override
	{
		if (outInfo)
			*outInfo = cPF_Channels.data();
		return static_cast<UInt32>(cPF_Channels.size());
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
			LatencyChanged();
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
		if (CFGetTypeID(plist) != CFDictionaryGetTypeID())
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

	/// The key's element, mono or stereo, as the main ones are.
	bool ValidFormat(AudioUnitScope inScope, AudioUnitElement inElement,
	                 const AudioStreamBasicDescription& inNewFormat) override
	{
		if (inScope == kAudioUnitScope_Input && inElement == cPF_KeyElement &&
		    inNewFormat.mChannelsPerFrame > cPF_MaxChannels)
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
				mKeyChannels = std::min(buffers.mNumberBuffers, cPF_MaxChannels);
				for (UInt32 channel = 0; channel < mKeyChannels; channel++)
				{
					std::memcpy(mKeyCopy[channel].data(), buffers.mBuffers[channel].mData, nFrames * sizeof(float));
					mKey[channel] = mKeyCopy[channel].data();
				}
			}
		}
		return AUEffectBase::Render(ioActionFlags, inTimeStamp, nFrames);
	}

	OSStatus ProcessBufferLists(AudioUnitRenderActionFlags& /*ioActionFlags*/, const AudioBufferList& inBuffer,
	                            AudioBufferList& outBuffer, UInt32 inFramesToProcess) AUSDK_RTSAFE override
	{
		const UInt32 channels = inBuffer.mNumberBuffers;
		if (channels > cPF_MaxChannels || outBuffer.mNumberBuffers != channels)
			return kAudioUnitErr_FormatNotSupported;
		plugframe_set_bypass(mPlugin, IsBypassEffect());
		std::array<const float*, cPF_MaxChannels> inputs{};
		std::array<float*, cPF_MaxChannels> outputs{};
		for (UInt32 channel = 0; channel < channels; channel++)
		{
			inputs[channel] = static_cast<const float*>(inBuffer.mBuffers[channel].mData);
			outputs[channel] = static_cast<float*>(outBuffer.mBuffers[channel].mData);
		}
		plugframe_process(mPlugin, inputs.data(), outputs.data(), channels, inFramesToProcess,
		                  mKeyChannels > 0 ? mKey.data() : nullptr, mKeyChannels, Transport());
		return noErr;
	}

protected:
	/// plugframe bypasses itself, keeping the latency.
	bool ShouldBypassEffect() AUSDK_RTSAFE override { return false; }

private:
	/// Gives the element the parameters' values as plugframe holds them, after a state or a preset set them, telling the
	/// host's listeners of each when notify, and checks the latency.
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
		if (plugframe_update_latency(mPlugin))
			LatencyChanged();
	}

	/// The parameters give a new latency. An AU host does not prepare the unit again for it, as a VST3 host does: it
	/// reads the new latency and goes on rendering. So an initialized unit makes its processor again now, with the new
	/// latency, before the host reads it.
	void LatencyChanged()
	{
		if (IsInitialized())
			plugframe_restart(mPlugin);
		PropertyChanged(kAudioUnitProperty_Latency, kAudioUnitScope_Global, 0);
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
	/// The key as the host gave it in this render, held in buffers of the slice's most frames.
	std::array<std::vector<float>, cPF_MaxChannels> mKeyCopy;
	/// The key the render pulled, for the block it processes: its channels, none where the host feeds no key.
	std::array<const float*, cPF_MaxChannels> mKey{};
	UInt32 mKeyChannels{ 0 };
	/// Each parameter's id, by index.
	std::vector<AudioUnitParameterID> mIds;
	/// The factory presets, by index, with their names.
	std::vector<AUPreset> mPresets;
	/// The host renders offline.
	bool mOffline{ false };
};

AUSDK_END_NO_RT_WARNINGS

AUSDK_COMPONENT_ENTRY(ausdk::AUBaseFactory, PF_AU)
