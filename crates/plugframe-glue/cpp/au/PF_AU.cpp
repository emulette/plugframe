// A plugframe plugin as an AU v2 unit of the kind its bundle is built as, which the build passes as PF_KIND: an effect
// (aufx) on the SDK's effect base, a MIDI-controlled effect (aumf) on its MIDI effect base, and an instrument (aumu) and
// a MIDI effect (aumi) on its music device base. The bases handle the stream formats and the class info; one template,
// PF_Unit, holds what every kind does, handing each host call on to the Rust instance it holds, and the kinds add their
// render and their MIDI input on top of it.
//
// - The unit is of another kind than the plugin where the manifest says so, which the build passes as PF_UNIT_KIND: a
//   MIDI-controlled effect's an effect (aufx), and an instrument's that takes no notes and MIDI a generator (augn), on
//   the SDK's plain base. Neither gets MIDI or says it takes it; everything else is as the plugin's kind has it.
// - An effect has one input and one output element, an instrument one output element and no input, and a MIDI effect
//   one output element that carries no audio: its render is silence. Each main element offers the channel layout tags
//   of the layouts its side of the plugin's pairs takes, and where one of them has none, takes any channel layout but
//   another ambisonic one, as AU has it of a unit that takes one by its channels' descriptions. Processing is set up in
//   the first pair the elements match: an element matches the layout its channel layout's labels are, or, where the
//   host set none or one of no layout the element takes, each layout of as many channels. The channels come to the
//   plugin in plugframe's order, which a tag's need not be in. A pair of one layout in and out is processed in place,
//   its elements' channels in one order, unless the host sets the unit not to; a pair of two, or an instrument's, has
//   the plugin read the input apart from the output, and the unit refuses to process in place.
// - A plugin that allows it (Plugin::PROCESSOR_PER_CHANNEL) processes an effect's stream of as many channels in and out
//   that match none of its pairs with a processor for each, in place as a pair of one layout. The unit reports its
//   pairs alone, so that a host that asks makes an instance for each channel, as Logic Pro does: it is for one that
//   sets the stream's channels without asking, as Audacity does.
// - A plugin with a key input has another input element, Sidechain, mono, stereo or one of the layouts of the plugin's
//   pairs: an effect's second, an instrument's only. Each render pulls it before the main input and hands the plugin
//   the key; an element the host feeds nothing gives no key, nor does one Logic Pro feeds the main input's audio, as it
//   does while its Side Chain menu has None. The key's element is stereo until the host sets it. The channel
//   configurations a unit reports give input element 0's channels, which hosts and auval read as the input's:
//   an instrument with a key reports each of the key's layouts with each output layout, as it initializes with any
//   of them, one without a key its first auxiliary input's layout, and one without either no input.
// - Each auxiliary input of the plugin is an input element after the key's, or after the main input's, and each
//   auxiliary output an output element after the main one's, named as the plugin names it and of its layout alone,
//   but that a stereo input's element also takes mono, which the plugin gets on both channels, and a mono input's
//   stereo, which it gets as the two channels' mean: Logic sets every input element to the track's channels, and does
//   not initialize a unit that refuses them.
//   Each render pulls the auxiliary inputs with the key, and hands the plugin those the host feeds; it renders every
//   output element once, whichever the host pulls first, and keeps the others' audio for the host's pulls of them at
//   the same time. An output element the host gives no buffer of the unit's is silence when pulled after another.
// - A plugin that takes notes and MIDI gets the host's MIDI events, each at its offset in the next render, and its
//   system exclusive messages at the next render's start; an event a host sends from another thread while a render is
//   under way is dropped, and those a render that processes no block was given reach the plugin at its start, in a
//   block of no frames; an instrument also gets the notes the host starts and stops through the music device calls,
//   which it says it supports, a note's key its pitch rounded, the rest of the pitch its tuning, and its id its own.
//   The unit says it takes MIDI 2.0, and a host sends it event lists of that, or of MIDI 1.0's packets, or else MIDI
//   1.0 through the MIDI event and system exclusive calls. A plugin that sends notes and MIDI has one MIDI output,
//   "MIDI Out", or those it names, and gives the host the events each render sent, one output's after the other's, each
//   at its offset in the render: through the event list block the host set, in the MIDI protocol the host said it
//   takes, the output its cable, or else through the callback the host set, each in packets of its own of 256 bytes at
//   most.
// - A unit that takes notes and MIDI has the host map messages to its parameters, one a parameter, or have it learn
//   the next message, through the parameter MIDI mapping properties: a message mapped sets the parameter at its offset,
//   as the host's automation does, and reaches the plugin too, and the host hears of the parameter from the main
//   thread's timer, as of an edit of the plugin's, and there too of a mapping the unit learned. The mappings are a
//   project's: the class info holds them beside plugframe's state, and one taken back as a preset's leaves them.
// - The parameters are the plugin's, each group of them a clump, without plugframe's host bypass: AU has its own, the
//   bypass property, which the render passes on, so that the plugin keeps its latency while bypassed. Hosts set and
//   schedule them through the SDK's global element, which passes each value on to plugframe at the frame of the next
//   render it names. A parameter that changes the latency is not set in real time; set on the main thread, it makes the
//   processor again with the new latency and tells the host, and set on another, the main thread's timer does so.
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
// - A changed state reaches the host as the class info and the present preset changing, which Logic Pro hears where it
//   does not hear the class info, once no gesture of the plugin's edits is open.
// - Continuous parameters have their values as plugframe's text, without the unit, which the host shows beside it. A unit
//   Apple's hosts know is given as theirs where they may write the values themselves (PF_UNIT_*).
// - Offline rendering comes as a property the SDK does not handle.
// - The class info holds plugframe's state under a key of its own, a project's whole state, as a host asks for the same
//   class info for its sessions and its presets. Taken back, it is a preset's where the host sets it outside a document
//   once it has set a document's.
// - The unit takes the place of the older plugins its manifest lists (PF_AU_Config.h): a host reads them, asks what an
//   older one's parameter and value become, and gives the class info of an older unit, whose ids become the unit's own.
//   A class info without plugframe's state has its data offered to the plugin (Plugin::adopt_state).
// - The editor's view comes from a view factory class the Rust side registers; a private property gives the view the
//   unit's instance. A plugin without an editor has no Cocoa UI property, so that its host shows its own view.
// - The icon the manifest gives, whose file's name the build passes as PF_ICON, is the unit's and its bundle's.
// - The Rust side refuses an instance whose plugin's buses and MIDI make it another kind than the bundle's, so that
//   the host fails to open the unit.

#include <AudioToolbox/AudioFormat.h>
#include <AudioToolbox/AudioUnitUtilities.h>
#include <AudioUnitSDK/AUEffectBase.h>
#include <AudioUnitSDK/AUMIDIEffectBase.h>
#include <AudioUnitSDK/AUPlugInDispatch.h>
#include <AudioUnitSDK/MusicDeviceBase.h>
#include <Block.h>
#include <CoreFoundation/CoreFoundation.h>
#include <CoreMIDI/CoreMIDI.h>
#include <dispatch/dispatch.h>
#include <dlfcn.h>
#include <pthread.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <condition_variable>
#include <cstring>
#include <filesystem>
#include <memory>
#include <mutex>
#include <string>
#include <string_view>
#include <type_traits>
#include <utility>
#include <vector>

#include "PF_AU_Config.h"
#include "plugframe.h"
#include "plugframe_au.h"
#if defined(PF_RELOAD)
#include "pf_reload.h"
#endif

namespace
{

/// The kind of plugin the bundle is built as.
constexpr uint32_t cPF_Kind = PF_KIND;
/// The kind of the unit, a PF_KIND_* number: the plugin's, or the one its manifest gives the AU in its place.
constexpr uint32_t cPF_UnitKind = PF_UNIT_KIND;
/// The unit gets the plugin's notes and MIDI from the host, where the plugin takes them.
constexpr bool cPF_UnitTakesMIDI = cPF_UnitKind != PF_KIND_EFFECT && cPF_UnitKind != PF_KIND_GENERATOR;
/// An effect, with a main input element, as against a music device.
constexpr bool cPF_Effect = cPF_Kind == PF_KIND_EFFECT || cPF_Kind == PF_KIND_MIDI_CONTROLLED_EFFECT;
/// A unit whose output element carries audio: all but a MIDI effect.
constexpr bool cPF_Audio = cPF_Kind != PF_KIND_MIDI_EFFECT;

constexpr UInt32 cPF_MaxChannels = PF_MAX_CHANNELS;
/// The longest name of a factory preset, in UTF-8 bytes with its nul.
constexpr size_t cPF_PresetNameBytes = 256;
/// An infinite tail, as AU has none: an hour.
constexpr Float64 cPF_InfiniteTailSeconds = 3600.0;
constexpr size_t cPF_TextCapacity = 256;
/// The least frames from one value of a ramp to the next, fewer than which a smoothed parameter does not show.
constexpr UInt32 cPF_RampStepFrames = 32;
/// The most steps ramps take a render in, half the times plugframe splits a block for its changes (MAX_SPLITS in
/// bypass.rs), so that as many are left for the host's others.
constexpr UInt32 cPF_RampSteps = 16;
/// The most scheduled events held for a render: as many as the ramps whose steps fill the 1,024 changes plugframe holds
/// for one.
constexpr size_t cPF_HeldEvents = 1024 / cPF_RampSteps;
/// The most bytes of a MIDI packet the unit sends: Logic Pro reads no more of one.
constexpr size_t cPF_PacketBytes = 256;
/// The room for the MIDI packets a render sends, in 4-byte words: the list's count, a block's most events, each in a
/// packet of its own, and its most system exclusive bytes, with a packet's header for each part of them. A render that
/// sends more is given to the host in more than one list.
constexpr size_t cPF_PacketListWords = (4 + 4096 * 16 + 65536 + 65536 / cPF_PacketBytes * 16) / 4;

/// The input element the key comes in on, for a plugin with a key input: an effect's second, an instrument's only.
constexpr AudioUnitElement cPF_KeyElement = cPF_Effect ? 1 : 0;
/// The most auxiliary inputs, and the most auxiliary outputs, a plugin has.
constexpr UInt32 cPF_MaxAux = PF_MAX_AUX;
/// The longest name of an auxiliary bus, in UTF-8 bytes with its nul.
constexpr size_t cPF_AuxNameBytes = 256;

/// The version of the class info the SDK's base saves, the only one it restores.
constexpr SInt32 cPF_ClassInfoVersion = 0;

/// The class info's key for plugframe's state.
CFStringRef StateKey()
{
	return CFSTR("PlugframeState");
}

/// The name of the key's element.
CFStringRef KeyName()
{
	return CFSTR("Sidechain");
}

/// The class info's key for the host's mappings of MIDI messages to parameters, in a project's where there are any.
CFStringRef MappingsKey()
{
	return CFSTR("PlugframeMIDIMappings");
}

// The glue's side takes the host's mappings as they are.
static_assert(sizeof(PfMidiMapping) == sizeof(AUParameterMIDIMapping) &&
              offsetof(PfMidiMapping, parameter) == offsetof(AUParameterMIDIMapping, mParameterID) &&
              offsetof(PfMidiMapping, flags) == offsetof(AUParameterMIDIMapping, mFlags) &&
              offsetof(PfMidiMapping, sub_range_min) == offsetof(AUParameterMIDIMapping, mSubRangeMin) &&
              offsetof(PfMidiMapping, sub_range_max) == offsetof(AUParameterMIDIMapping, mSubRangeMax) &&
              offsetof(PfMidiMapping, status) == offsetof(AUParameterMIDIMapping, mStatus) &&
              offsetof(PfMidiMapping, data1) == offsetof(AUParameterMIDIMapping, mData1) &&
              offsetof(PfMidiMapping, reserved3) == offsetof(AUParameterMIDIMapping, reserved3));
/// How many mappings GetPropertyInfo said there are, on the thread it said so: the SDK asks it before each GetProperty,
/// whose data is of that size.
thread_local uint32_t tMappingsTold{ 0 };

/// A pair of the plugin's main input and output layouts, by number, PF_LAYOUT_NONE for none.
struct PF_Pair
{
	uint32_t input{ PF_LAYOUT_NONE };
	uint32_t output{ PF_LAYOUT_NONE };
};

/// The name an auxiliary element was last given, as text and as the string the element holds.
struct PF_AuxName
{
	std::string text;
	ausdk::Owned<CFStringRef> string;
	/// The string before it, kept until the next change, as the base hands a thread that reads the element's name the
	/// string without a lock.
	ausdk::Owned<CFStringRef> replaced;
};

/// A MIDI output callback the host set, with what it is called with.
struct PF_MIDIOutput
{
	AUMIDIOutputCallback callback{ nullptr };
	void* userData{ nullptr };
};

/// An event list block the host set as the MIDI output, copied, or none.
class PF_MIDIListOutput
{
public:
	explicit PF_MIDIListOutput(AUMIDIEventListBlock inBlock) : block(inBlock)
	{
		if (block)
			block = Block_copy(block);
	}
	~PF_MIDIListOutput()
	{
		if (block)
			Block_release(block);
	}
	PF_MIDIListOutput(const PF_MIDIListOutput&) = delete;
	PF_MIDIListOutput& operator=(const PF_MIDIListOutput&) = delete;

	AUMIDIEventListBlock block;
};

/// The plugin's pairs, without an instance, in its order.
std::vector<PF_Pair> Pairs()
{
	const uint32_t count = plugframe_buses(nullptr, nullptr, 0);
	std::vector<uint32_t> inputs(count);
	std::vector<uint32_t> outputs(count);
	plugframe_buses(inputs.data(), outputs.data(), count);
	std::vector<PF_Pair> pairs;
	for (uint32_t index = 0; index < count; index++)
		pairs.push_back(PF_Pair{ inputs[index], outputs[index] });
	return pairs;
}

/// Adds layout to layouts, once, unless it is none.
void AddLayout(std::vector<uint32_t>& layouts, uint32_t layout)
{
	if (layout != PF_LAYOUT_NONE && std::find(layouts.begin(), layouts.end(), layout) == layouts.end())
		layouts.push_back(layout);
}

/// The channel layout tags an AU offers for layouts, that of a layout given by its channels' descriptions last where one
/// of them has no tag of its own.
std::vector<AudioChannelLayoutTag> Tags(const std::vector<uint32_t>& layouts)
{
	std::vector<AudioChannelLayoutTag> tags;
	bool described = false;
	for (const uint32_t layout : layouts)
	{
		std::vector<uint32_t> each(plugframe_au_tags(layout, nullptr, 0));
		plugframe_au_tags(layout, each.data(), static_cast<uint32_t>(each.size()));
		tags.insert(tags.end(), each.begin(), each.end());
		described = described || each.empty();
	}
	if (described)
		tags.push_back(kAudioChannelLayoutTag_UseChannelDescriptions);
	return tags;
}

/// The layouts of the plugin's auxiliary inputs if input, or of its auxiliary outputs, in its order.
std::vector<uint32_t> AuxLayouts(bool input)
{
	std::vector<uint32_t> layouts(std::min<uint32_t>(plugframe_aux_buses(input, nullptr, 0), cPF_MaxAux));
	plugframe_aux_buses(input, layouts.data(), static_cast<uint32_t>(layouts.size()));
	return layouts;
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

/// The labels of the channels layout describes, in its order.
std::vector<uint32_t> DescribedLabels(const AudioChannelLayout& layout)
{
	std::vector<uint32_t> labels;
	for (UInt32 channel = 0; channel < layout.mNumberChannelDescriptions; channel++)
		labels.push_back(layout.mChannelDescriptions[channel].mChannelLabel);
	return labels;
}

/// The labels of the channels of layout, in its order: those it describes, or, of a tag or a bitmap, as the system
/// gives them; none where it gives none.
std::vector<uint32_t> Labels(const AudioChannelLayout& layout)
{
	if (layout.mChannelLayoutTag == kAudioChannelLayoutTag_UseChannelDescriptions)
		return DescribedLabels(layout);
	const bool bitmap = layout.mChannelLayoutTag == kAudioChannelLayoutTag_UseChannelBitmap;
	const AudioFormatPropertyID property =
		bitmap ? kAudioFormatProperty_ChannelLayoutForBitmap : kAudioFormatProperty_ChannelLayoutForTag;
	// A tag and a bitmap are each a UInt32.
	const UInt32 name = bitmap ? static_cast<UInt32>(layout.mChannelBitmap) : layout.mChannelLayoutTag;
	UInt32 size = 0;
	if (AudioFormatGetPropertyInfo(property, sizeof(name), &name, &size) != noErr ||
	    size < offsetof(AudioChannelLayout, mChannelDescriptions))
		return {};
	// Whole layouts, as the SDK holds a variable-length one, for its alignment.
	std::vector<AudioChannelLayout> expanded((size + sizeof(AudioChannelLayout) - 1) / sizeof(AudioChannelLayout));
	if (AudioFormatGetProperty(property, sizeof(name), &name, &size, expanded.data()) != noErr)
		return {};
	return DescribedLabels(expanded.front());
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

/// The layout whose channels layout's labels are, and their order; a layout of none for labels of no layout.
PF_ElementLayout Labelled(const AudioChannelLayout& layout)
{
	const std::vector<uint32_t> labels = Labels(layout);
	PF_ElementLayout found;
	found.layout = plugframe_au_layout(labels.data(), static_cast<uint32_t>(labels.size()), found.order.data());
	return found;
}

/// Whether layout's channels are ambisonic components in ACN order: Core Audio labels each with its normalization above
/// the component's number.
bool IsAmbisonic(const AudioChannelLayout& layout)
{
	const std::vector<uint32_t> labels = Labels(layout);
	return !labels.empty() && std::all_of(labels.begin(), labels.end(), [](uint32_t label) {
		const uint32_t normalization = label >> 16 << 16;
		return normalization == kAudioChannelLabel_HOA_SN3D || normalization == kAudioChannelLabel_HOA_N3D;
	});
}

/// The bins a host reads a frequency response into.
using PF_FrequencyResponse = std::array<PfResponseBin, kNumberOfResponseFrequencies>;
static_assert(sizeof(PfResponseBin) == sizeof(AudioUnitFrequencyResponseBin) &&
                  offsetof(PfResponseBin, magnitude) == offsetof(AudioUnitFrequencyResponseBin, mMagnitude),
              "PfResponseBin is AU's bin");

/// How the host set an element: the layout its channels' labels are, where it set a channel layout of one the element
/// takes, and its channels.
struct PF_Element
{
	bool labelled{ false };
	PF_ElementLayout named;
	UInt32 channels{ 0 };

	/// The element as layout, and its channels' order, where it matches it: its labels', or, where they are of none it
	/// takes, one of as many channels, in plugframe's order. A layout of none where it does not.
	[[nodiscard]] PF_ElementLayout As(uint32_t layout) const
	{
		if (labelled)
			return named.layout == layout ? named : PF_ElementLayout{};
		PF_ElementLayout found;
		if (layout == PF_LAYOUT_NONE || plugframe_layout_channels(layout) != channels)
			return found;
		found.layout = layout;
		for (UInt32 channel = 0; channel < PF_MAX_CHANNELS; channel++)
			found.order[channel] = channel;
		return found;
	}
};

/// Zeroes each of buffers.
void Silence(const AudioBufferList& buffers) AUSDK_RTSAFE
{
	for (UInt32 buffer = 0; buffer < buffers.mNumberBuffers; buffer++)
		if (buffers.mBuffers[buffer].mData)
			std::memset(buffers.mBuffers[buffer].mData, 0, buffers.mBuffers[buffer].mDataByteSize);
}

/// text as a CFString the caller owns; an empty one when it is not UTF-8.
CFStringRef String(const char* text)
{
	CFStringRef const string = CFStringCreateWithCString(nullptr, text, kCFStringEncodingUTF8);
	return string ? string : CFSTR("");
}

/// text, which this releases, as the host asks for it in length characters: whole where it is no longer or length is 0
/// or below, as kAudioUnitParameterName_Full, and otherwise cut to it, a composed character the cut would part left
/// out. The caller owns it.
CFStringRef Cut(CFStringRef text, SInt32 length)
{
	if (length <= 0 || CFStringGetLength(text) <= length)
		return text;
	const CFRange parted = CFStringGetRangeOfComposedCharactersAtIndex(text, length);
	const CFRange kept = CFRangeMake(0, std::min<CFIndex>(parted.location, length));
	CFStringRef const cut = CFStringCreateWithSubstring(nullptr, text, kept);
	CFRelease(text);
	return cut;
}

/// The AudioUnitParameterUnit of unit, one of PF_UNIT_*.
AudioUnitParameterUnit UnitOf(uint32_t unit)
{
	switch (unit)
	{
		case PF_UNIT_HERTZ: return kAudioUnitParameterUnit_Hertz;
		case PF_UNIT_DECIBELS: return kAudioUnitParameterUnit_Decibels;
		case PF_UNIT_MILLISECONDS: return kAudioUnitParameterUnit_Milliseconds;
		case PF_UNIT_SECONDS: return kAudioUnitParameterUnit_Seconds;
		case PF_UNIT_PERCENT: return kAudioUnitParameterUnit_Percent;
		default: return kAudioUnitParameterUnit_CustomUnit;
	}
}

/// The URL of the icon the bundle carries, which the caller owns; null for none. The bundle is the one this function's
/// image is in, whatever its identifier: the copy cargo plugframe validate-au checks has another.
CFURLRef CopyIcon()
{
	constexpr std::string_view icon = PF_ICON;
	Dl_info image{};
	if (icon.empty() || dladdr(reinterpret_cast<const void*>(&CopyIcon), &image) == 0 || !image.dli_fname)
		return nullptr;
	// The binary is in the bundle's Contents/MacOS, and the icon in its Contents/Resources.
	const std::filesystem::path binary = image.dli_fname;
	const std::string path = (binary.parent_path().parent_path() / "Resources" / icon).string();
	return CFURLCreateFromFileSystemRepresentation(nullptr, reinterpret_cast<const UInt8*>(path.data()),
	                                               static_cast<CFIndex>(path.size()), false);
}

/// text as UTF-8, up to its first nul; empty when it does not convert.
std::string Utf8(CFStringRef text)
{
	const CFIndex size = CFStringGetMaximumSizeForEncoding(CFStringGetLength(text), kCFStringEncodingUTF8) + 1;
	std::vector<char> utf8(static_cast<size_t>(size), '\0');
	if (!CFStringGetCString(text, utf8.data(), size, kCFStringEncodingUTF8))
		return {};
	return utf8.data();
}

/// Whether the host of the bundle identifier name is Logic Pro, whatever its version.
bool IsLogic(const std::string& name)
{
	return name.rfind("com.apple.logic", 0) == 0;
}

/// `version`, a host's, as its numbers joined by dots: "13.0.1" for Logic's 0x13018000. Its first number is two
/// binary-coded decimal digits, and its second and third a digit each; the stage and the revision are left out.
std::string VersionText(AUNumVersion version)
{
	const unsigned major = (version.majorRev >> 4) * 10U + (version.majorRev & 0xFU);
	return std::to_string(major) + "." + std::to_string(version.minorAndBugRev >> 4) + "." +
	       std::to_string(version.minorAndBugRev & 0xFU);
}

} // namespace

AUSDK_BEGIN_NO_RT_WARNINGS

/// What a unit of every kind does, on the SDK's base for its kind.
template <class Base>
class PF_Unit : public Base
{
public:
	template <class... BaseArguments>
	explicit PF_Unit(AudioComponentInstance unit, BaseArguments... arguments)
		: Base(unit, arguments...)
		, mPlugin(plugframe_new("AU", cPF_UnitKind == PF_KIND_GENERATOR ? PF_KIND_GENERATOR : cPF_Kind))
		, mSidechain(plugframe_sidechain())
		, mPairs(Pairs())
		, mAuxInputLayouts(AuxLayouts(true))
		, mAuxOutputLayouts(AuxLayouts(false))
	{
		plugframe_glue_abi_21();
		// The host fails to open the unit, rather than stopping, when the plugin panicked as it was made, or is another
		// kind of plugin than the bundle.
		ausdk::ThrowExceptionIf(mPlugin == nullptr, kAudioUnitErr_FailedInitialization);
		mMIDIOutputCount = plugframe_midi_outputs();
		mSendsMIDI = mMIDIOutputCount > 0;
		mTakesMIDI = cPF_UnitTakesMIDI && (plugframe_shape() & PF_SHAPE_MIDI_INPUT) != 0;
		mKeyLayouts = { PF_LAYOUT_MONO, PF_LAYOUT_STEREO };
		for (const PF_Pair& pair : mPairs)
		{
			AddLayout(mInputLayouts, pair.input);
			AddLayout(mOutputLayouts, pair.output);
			AddLayout(mKeyLayouts, pair.input);
			AddLayout(mKeyLayouts, pair.output);
		}
		const auto addChannelInfo = [this](uint32_t input, uint32_t output) {
			const AUChannelInfo info{ static_cast<SInt16>(plugframe_layout_channels(input)),
				                      static_cast<SInt16>(plugframe_layout_channels(output)) };
			if (std::none_of(mChannelInfo.begin(), mChannelInfo.end(), [&info](const AUChannelInfo& each) {
				    return each.inChannels == info.inChannels && each.outChannels == info.outChannels;
			    }))
				mChannelInfo.push_back(info);
		};
		for (const PF_Pair& pair : mPairs)
		{
			// A MIDI effect's output takes any channels, its audio silence: it says none.
			if (pair.output == PF_LAYOUT_NONE)
				continue;
			// Hosts and auval read the input channels as input element 0's: an effect's main input, and an instrument's
			// key, which takes each of its layouts with each output, or else its first auxiliary input, of its one
			// layout, or none for an instrument without either.
			if (cPF_Effect || (!mSidechain && mAuxInputLayouts.empty()))
				addChannelInfo(pair.input, pair.output);
			else if (!mSidechain)
				addChannelInfo(mAuxInputLayouts.front(), pair.output);
			else
				for (const uint32_t key : mKeyLayouts)
					addChannelInfo(key, pair.output);
		}
		mInitializeInfo = mChannelInfo;
		mInitializeInfo.push_back(AUChannelInfo{ -1, -1 });
		if (mSendsMIDI)
			mPackets.assign(cPF_PacketListWords, 0);
		const UInt32 count = plugframe_parameter_count(mPlugin);
		mParameters.reserve(count);
		for (UInt32 index = 0; index < count; index++)
		{
			const PfParameterInfo info = plugframe_parameter_info(mPlugin, index);
			mParameters.emplace_back(info.id, info.flags);
			if (!IsHosts(index))
				continue;
			this->Globals()->SetParameter(info.id,
			                              static_cast<AudioUnitParameterValue>(plugframe_parameter_value(mPlugin, index)));
		}
		mMoved.resize(count);
		this->GetParamEventList().reserve(cPF_HeldEvents);
		for (size_t index = 0; index + 1 < std::size(cPF_ReplacedParameters); index++)
			mReplacedParameters.push_back(plugframe_replaced_parameter(mPlugin, cPF_ReplacedParameters[index].id));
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

	~PF_Unit() override
	{
		{
			const std::lock_guard<std::recursive_mutex> held(mNotices->lock);
			mNotices->owner = nullptr;
			plugframe_au_unit_gone(mPlugin);
		}
		OnMain(mNotices, &Notices::Stop);
		for (const AUPreset& preset : mPresets)
			if (preset.presetName)
				CFRelease(preset.presetName);
		FreeOnMain(mPlugin);
	}

	PF_Unit(const PF_Unit&) = delete;
	PF_Unit(PF_Unit&&) = delete;
	PF_Unit& operator=(const PF_Unit&) = delete;
	PF_Unit& operator=(PF_Unit&&) = delete;

	/// The main elements in the channels of the plugin's default pair, which the base makes stereo, and the key's
	/// element and the auxiliary ones, named for the host, each auxiliary one in its layout's channels, once the base
	/// made the main ones.
	void CreateExtendedElements() override
	{
		const auto setChannels = [](ausdk::AUIOElement& element, UInt32 channels) {
			AudioStreamBasicDescription format = element.GetStreamFormat();
			format.mChannelsPerFrame = channels;
			element.SetStreamFormat(format);
		};
		if constexpr (cPF_Effect)
			setChannels(this->Input(0), plugframe_layout_channels(plugframe_input_layout(mPlugin)));
		if constexpr (cPF_Audio)
			setChannels(this->Output(0), plugframe_layout_channels(plugframe_layout(mPlugin)));
		if (cPF_Effect && (mSidechain || !mAuxInputLayouts.empty()))
			this->SetNumberOfElements(kAudioUnitScope_Input,
			                          AuxInputElement(0) + static_cast<UInt32>(mAuxInputLayouts.size()));
		if (!mAuxOutputLayouts.empty())
			this->SetNumberOfElements(kAudioUnitScope_Output, 1 + static_cast<UInt32>(mAuxOutputLayouts.size()));
		if (mSidechain)
			this->Input(cPF_KeyElement).SetName(KeyName());
		for (UInt32 index = 0; index < mAuxInputLayouts.size(); index++)
		{
			NameAux(true, index);
			setChannels(this->Input(AuxInputElement(index)), plugframe_layout_channels(mAuxInputLayouts[index]));
		}
		for (UInt32 index = 0; index < mAuxOutputLayouts.size(); index++)
		{
			NameAux(false, index);
			setChannels(this->Output(1 + index), plugframe_layout_channels(mAuxOutputLayouts[index]));
		}
	}

	OSStatus Initialize() override
	{
		// The effect base refuses channels SupportedNumChannels does not name, which SetUp may process one by one.
		const OSStatus result = [this] {
			// Off again however the base leaves, which may throw.
			struct Initializing
			{
				bool& on;
				explicit Initializing(bool& flag) : on(flag) { on = true; }
				~Initializing() { on = false; }
			} initializing(mInitializing);
			return Base::Initialize();
		}();
		if (result != noErr)
			return result;
		if (!SetUp())
			return kAudioUnitErr_FormatNotSupported;
		TellSetUpLatency(*this, mNotices->latencyToTell);
		return noErr;
	}

	void Cleanup() override
	{
		{
			const std::lock_guard<std::recursive_mutex> work(mNotices->work);
			plugframe_stop(mPlugin);
			mPrepared = false;
			// No pair is set up until the next initialization, so the host may ask for in-place processing again.
			mApart = false;
		}
		this->GetParamEventList().clear();
		Base::Cleanup();
	}

	/// The host's next render does not follow on from the last: the processor forgets what it holds.
	OSStatus Reset(AudioUnitScope inScope, AudioUnitElement inElement) override
	{
		const OSStatus result = Base::Reset(inScope, inElement);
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
		return Base::AddPropertyListener(inID, inProc, inProcRefCon);
	}

	OSStatus RemovePropertyListener(AudioUnitPropertyID inID, AudioUnitPropertyListenerProc inProc, void* inProcRefCon,
	                                bool refConSpecified) override
	{
		std::unique_lock<std::recursive_mutex> work(mNotices->work);
		const OSStatus result = Base::RemovePropertyListener(inID, inProc, inProcRefCon, refConSpecified);
		if (pthread_main_np() == 0)
			mNotices->called.wait(work, [&] {
				const typename Notices::Call& call = mNotices->call;
				return !call.on || call.id != inID || call.proc != inProc ||
				       (refConSpecified && call.refCon != inProcRefCon);
			});
		return result;
	}

	/// The SDK answers the property where this gives one.
	CFURLRef CopyIconLocation() override { return CopyIcon(); }

	/// The channels of each of the plugin's pairs, the input's those of input element 0: an instrument's key's, in each
	/// of its layouts, or else its first auxiliary input's, and none for an instrument without either; nothing for a
	/// MIDI effect. The effect base, as it initializes the unit, is given as many channels in as out too, for a plugin
	/// that may process each with a processor of its own; a host is not.
	UInt32 SupportedNumChannels(const AUChannelInfo** outInfo) override
	{
		const std::vector<AUChannelInfo>& info =
			cPF_Effect && mInitializing && plugframe_processor_per_channel() ? mInitializeInfo : mChannelInfo;
		if (outInfo)
			*outInfo = info.data();
		return static_cast<UInt32>(info.size());
	}

	/// The tags of the layouts each element takes: the main ones those of their side of the plugin's pairs, the key's
	/// mono, stereo and those of the pairs, and an auxiliary one its layout's.
	std::vector<AudioChannelLayoutTag> GetChannelLayoutTags(AudioUnitScope inScope, AudioUnitElement inElement) override
	{
		const std::vector<uint32_t> layouts = Layouts(inScope, inElement);
		return layouts.empty() ? Base::GetChannelLayoutTags(inScope, inElement) : Tags(layouts);
	}

	/// The SDK has an element that takes a layout by its channels' descriptions take any of as many channels, whatever tag
	/// names it, as auval asks. An ambisonic one the element does not list is refused all the same: a component is no
	/// speaker's signal, so that no layout of as many channels stands in for its own.
	OSStatus SetAudioChannelLayout(AudioUnitScope scope, AudioUnitElement element,
	                               const AudioChannelLayout* inLayout) override
	{
		const std::vector<uint32_t> layouts = Layouts(scope, element);
		if (!layouts.empty() && IsAmbisonic(*inLayout) &&
		    std::find(layouts.begin(), layouts.end(), Labelled(*inLayout).layout) == layouts.end())
			return kAudioUnitErr_InvalidPropertyValue;
		return Base::SetAudioChannelLayout(scope, element, inLayout);
	}

	bool StreamFormatWritable(AudioUnitScope /*scope*/, AudioUnitElement /*element*/) override
	{
		return !this->IsInitialized();
	}

	Float64 GetLatency() AUSDK_RTSAFE override
	{
		return static_cast<Float64>(plugframe_latency(mPlugin)) / SampleRate();
	}

	bool SupportsTail() AUSDK_RTSAFE override { return true; }

	Float64 GetTailTime() AUSDK_RTSAFE override
	{
		const int64_t tail = plugframe_tail(mPlugin);
		return tail < 0 ? cPF_InfiniteTailSeconds : static_cast<Float64>(tail) / SampleRate();
	}

	OSStatus GetParameterList(AudioUnitScope inScope, AudioUnitParameterID* outParameterList,
	                          UInt32& outNumParameters) override
	{
		if (inScope != kAudioUnitScope_Global)
			return Base::GetParameterList(inScope, outParameterList, outNumParameters);
		outNumParameters = 0;
		for (const auto& [id, flags] : mParameters)
		{
			if ((flags & PF_PARAMETER_HIDDEN) != 0)
				continue;
			if (outParameterList)
				outParameterList[outNumParameters] = id;
			outNumParameters++;
		}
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
		ausdk::AUBase::FillInParameterName(outParameterInfo, String(text.data()), true);
		const uint32_t group = plugframe_parameter_group(mPlugin, static_cast<uint32_t>(index));
		if (group != 0)
			ausdk::AUBase::HasClump(outParameterInfo, group);
		const bool readOnly = (info.flags & PF_PARAMETER_READ_ONLY) != 0;
		outParameterInfo.flags |= kAudioUnitParameterFlag_IsReadable;
		outParameterInfo.flags |= readOnly ? kAudioUnitParameterFlag_MeterReadOnly : kAudioUnitParameterFlag_IsWritable;
		if (info.choices == 0 && !info.toggle)
			outParameterInfo.flags |= kAudioUnitParameterFlag_ValuesHaveStrings;
		if (!info.automatable && !readOnly)
			outParameterInfo.flags |= kAudioUnitParameterFlag_NonRealTime;
		if (!info.in_presets)
			outParameterInfo.flags |= kAudioUnitParameterFlag_OmitFromPresets;
		if (info.steps == 0)
			outParameterInfo.flags |= kAudioUnitParameterFlag_IsHighResolution;
		if (info.flags & PF_PARAMETER_FOR_EXPERTS)
			outParameterInfo.flags |= kAudioUnitParameterFlag_ExpertMode;
		if (info.flags & PF_PARAMETER_HAS_DEPENDENTS)
			outParameterInfo.flags |= kAudioUnitParameterFlag_IsGlobalMeta;
		if (info.flags & PF_PARAMETER_RAMPS)
			outParameterInfo.flags |= kAudioUnitParameterFlag_CanRamp;
		// Logic places a new insert's sliders linearly but applies the display curve on the first edit,
		// so even the smallest move can send the plugin a very different value.
		if (!mInLogic.load(std::memory_order_relaxed))
			outParameterInfo.flags |= info.au_display;
		if (info.choices > 0)
			outParameterInfo.unit = kAudioUnitParameterUnit_Indexed;
		else if (info.toggle)
			outParameterInfo.unit = kAudioUnitParameterUnit_Boolean;
		else if (info.unit != PF_UNIT_CUSTOM)
			outParameterInfo.unit = UnitOf(info.unit);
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
		// Hosts save an AU's plain values, so a slotted choice's slots left for later choices keep nothing in place: only
		// its choices are listed, and one added later only raises the most.
		const double most = info.choices > 0 ? info.min + info.choices - 1 : info.max;
		outParameterInfo.minValue = static_cast<AudioUnitParameterValue>(info.min);
		outParameterInfo.maxValue = static_cast<AudioUnitParameterValue>(most);
		outParameterInfo.defaultValue = static_cast<AudioUnitParameterValue>(std::min(info.default_value, most));
		return noErr;
	}

	OSStatus GetParameterValueStrings(AudioUnitScope inScope, AudioUnitParameterID inParameterID,
	                                  CFArrayRef* outStrings) override
	{
		const int index = IndexOf(inScope, inParameterID);
		if (index < 0)
			return kAudioUnitErr_InvalidProperty;
		const PfParameterInfo info = plugframe_parameter_info(mPlugin, static_cast<uint32_t>(index));
		if (info.choices == 0)
			return kAudioUnitErr_InvalidProperty;
		if (!outStrings)
			return noErr;
		CFMutableArrayRef const strings = CFArrayCreateMutable(nullptr, info.choices, &kCFTypeArrayCallBacks);
		for (uint32_t step = 0; step < info.choices; step++)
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

	/// A read-only parameter's value is the one the processor showed last, which the element does not hold.
	OSStatus GetParameter(AudioUnitParameterID inID, AudioUnitScope inScope, AudioUnitElement inElement,
	                      AudioUnitParameterValue& outValue) AUSDK_RTSAFE override
	{
		const int index = IndexOf(inScope, inID);
		if (index < 0 || inElement != 0 || IsHosts(static_cast<uint32_t>(index)))
			return Base::GetParameter(inID, inScope, inElement, outValue);
		outValue =
			static_cast<AudioUnitParameterValue>(plugframe_parameter_value(mPlugin, static_cast<uint32_t>(index)));
		return noErr;
	}

	/// The value takes effect from the frame of the next render the offset names, which plugframe splits the render at.
	OSStatus SetParameter(AudioUnitParameterID inID, AudioUnitScope inScope, AudioUnitElement inElement,
	                      AudioUnitParameterValue inValue, UInt32 inBufferOffsetInFrames) override
	{
		const int index = IndexOf(inScope, inID);
		if ((index >= 0 && !IsHosts(static_cast<uint32_t>(index))) || IsHidden(inScope, inID))
			return kAudioUnitErr_InvalidParameter;
		const OSStatus result = Base::SetParameter(inID, inScope, inElement, inValue, inBufferOffsetInFrames);
		if (result == noErr && index >= 0 &&
		    plugframe_set_parameter_at(mPlugin, static_cast<uint32_t>(index), inValue, inBufferOffsetInFrames))
		{
			LatencyMayChange();
		}
		return result;
	}

	/// Scheduled parameters reach plugframe through SetParameter, each at its frame, rather than the SDK's own slicing
	/// of the render: plugframe splits the render itself, without allocating, and keeps the transport of the whole
	/// render. A ramp waits in the SDK's list for its render, which alone tells how many frames it has, and so do the
	/// events after it, so that they keep their order. plugframe holds 1,024 changes for a render, the ramps of some 60
	/// parameters at once: one more takes effect at once, in place of the parameter's earlier ones.
	[[nodiscard]] bool CanScheduleParameters() const AUSDK_RTSAFE override { return false; }

	/// As the SDK has it, on the thread that renders, between renders or as one begins. An event with no render to wait
	/// for, or no room left in the list, is taken as one of the longest render.
	OSStatus ScheduleParameter(const AudioUnitParameterEvent* inParameterEvent, UInt32 inNumEvents) AUSDK_RTSAFE override
	{
		auto& held = this->GetParamEventList();
		for (UInt32 index = 0; index < inNumEvents; index++)
		{
			const AudioUnitParameterEvent& event = inParameterEvent[index];
			const bool waits = event.eventType != kParameterEvent_Immediate || !held.empty();
			if (waits && this->IsInitialized() && held.size() < cPF_HeldEvents)
				// Within what the constructor reserved, so that it allocates nothing.
				held.push_back(event);
			else
				TakeEvent(event, this->GetMaxFramesPerSlice());
		}
		return noErr;
	}

	/// The name of a clump, which is a group of the plugin's parameters, numbered from 1 as the glue numbers them. The
	/// SDK passes a length of 0 for a host that asks for the full name.
	OSStatus CopyClumpName(AudioUnitScope inScope, UInt32 inClumpID, UInt32 inDesiredNameLength,
	                       CFStringRef* outClumpName) override
	{
		if (inScope != kAudioUnitScope_Global)
			return kAudioUnitErr_InvalidScope;
		std::array<char, cPF_TextCapacity> text{};
		if (!plugframe_group_name(mPlugin, inClumpID, text.data(), text.size()))
			return kAudioUnitErr_InvalidPropertyValue;
		*outClumpName = Cut(String(text.data()), static_cast<SInt32>(inDesiredNameLength));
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
				case kAudioUnitProperty_BypassEffect:
					outDataSize = sizeof(UInt32);
					outWritable = true;
					return noErr;
				// The class info as a document holds it, which Logic and REAPER set first as they open a project, falling
				// back on the class info where a unit refuses it. It reads the same as the class info, and set, it is a
				// project's.
				case kAudioUnitProperty_ClassInfoFromDocument:
					outDataSize = sizeof(CFPropertyListRef);
					outWritable = true;
					return noErr;
				// The host's bundle identifier and version, which Logic sets as it makes the unit and other hosts leave
				// unset.
				case kAudioUnitProperty_AUHostIdentifier:
					outDataSize = sizeof(AUHostIdentifier);
					outWritable = true;
					return noErr;
				case kAudioUnitProperty_CocoaUI:
					// A host that finds the property opens a view, which a plugin without an editor leaves empty.
					if (!HasEditor())
						return kAudioUnitErr_InvalidProperty;
					outDataSize = sizeof(AudioUnitCocoaViewInfo);
					outWritable = false;
					return noErr;
				// The older plugins the unit takes the place of, and what a value of one's parameter becomes.
				case kAudioUnitMigrateProperty_FromPlugin:
				case kAudioUnitMigrateProperty_OldAutomation:
					if (std::size(cPF_Replaced) == 1)
						return kAudioUnitErr_InvalidProperty;
					outDataSize = inID == kAudioUnitMigrateProperty_FromPlugin ? sizeof(CFArrayRef)
					                                                          : sizeof(AudioUnitParameterValueTranslation);
					outWritable = false;
					return noErr;
				case PLUGFRAME_AU_PROPERTY_PLUGIN:
					outDataSize = sizeof(mPlugin);
					outWritable = false;
					return noErr;
				case kAudioUnitProperty_ParameterIDName:
					outDataSize = sizeof(AudioUnitParameterIDName);
					outWritable = false;
					return noErr;
				// The element is the id of the parameter the others depend on.
				case kAudioUnitProperty_DependentParameters:
				{
					const int index = IndexOf(inScope, inElement);
					const uint32_t count = index < 0 ? 0 : Dependents(index, nullptr, 0);
					if (count == 0)
						return kAudioUnitErr_InvalidProperty;
					outDataSize = count * static_cast<UInt32>(sizeof(AUDependentParameter));
					outWritable = false;
					return noErr;
				}
				case kAudioUnitProperty_ParametersForOverview:
				{
					const uint32_t count = plugframe_overview(mPlugin, nullptr, 0);
					if (count == 0)
						return kAudioUnitErr_InvalidProperty;
					outDataSize = count * static_cast<UInt32>(sizeof(AudioUnitParameter));
					outWritable = false;
					return noErr;
				}
				case kAudioUnitProperty_ParameterStringFromValue:
					outDataSize = sizeof(AudioUnitParameterStringFromValue);
					outWritable = false;
					return noErr;
				case kAudioUnitProperty_ParameterValueFromString:
					outDataSize = sizeof(AudioUnitParameterValueFromString);
					outWritable = false;
					return noErr;
				case kAudioUnitProperty_MIDIOutputCallbackInfo:
					if (!mSendsMIDI)
						return kAudioUnitErr_InvalidProperty;
					outDataSize = sizeof(CFArrayRef);
					outWritable = false;
					return noErr;
				case kAudioUnitProperty_MIDIOutputCallback:
					if (!mSendsMIDI)
						return kAudioUnitErr_InvalidProperty;
					outDataSize = sizeof(AUMIDIOutputCallbackStruct);
					outWritable = true;
					return noErr;
				case kAudioUnitProperty_MIDIOutputEventListCallback:
					if (!mSendsMIDI)
						return kAudioUnitErr_InvalidProperty;
					outDataSize = sizeof(AUMIDIEventListBlock);
					outWritable = true;
					return noErr;
				case kAudioUnitProperty_HostMIDIProtocol:
					if (!mSendsMIDI && !mTakesMIDI)
						return kAudioUnitErr_InvalidProperty;
					outDataSize = sizeof(SInt32);
					outWritable = true;
					return noErr;
				case kAudioUnitProperty_AudioUnitMIDIProtocol:
					if (!mSendsMIDI && !mTakesMIDI)
						return kAudioUnitErr_InvalidProperty;
					outDataSize = sizeof(SInt32);
					outWritable = false;
					return noErr;
				// An instrument alone has the calls, as its factory is the one that looks them up.
				case kMusicDeviceProperty_SupportsStartStopNote:
					if (cPF_UnitKind != PF_KIND_INSTRUMENT)
						return kAudioUnitErr_InvalidProperty;
					outDataSize = sizeof(UInt32);
					outWritable = false;
					return noErr;
				case kAudioUnitProperty_AllParameterMIDIMappings:
					if (!mTakesMIDI)
						return kAudioUnitErr_InvalidProperty;
					tMappingsTold = plugframe_au_midi_mappings(mPlugin, nullptr, 0);
					outDataSize = tMappingsTold * static_cast<UInt32>(sizeof(AUParameterMIDIMapping));
					outWritable = true;
					return noErr;
				case kAudioUnitProperty_AddParameterMIDIMapping:
				case kAudioUnitProperty_RemoveParameterMIDIMapping:
				case kAudioUnitProperty_HotMapParameterMIDIMapping:
					if (!mTakesMIDI)
						return kAudioUnitErr_InvalidProperty;
					outDataSize = sizeof(AUParameterMIDIMapping);
					outWritable = true;
					return noErr;
				case kAudioUnitProperty_SupportsMPE:
					if ((plugframe_shape() & PF_SHAPE_MPE) == 0)
						return kAudioUnitErr_InvalidProperty;
					outDataSize = sizeof(UInt32);
					outWritable = false;
					return noErr;
				case kAudioUnitProperty_FrequencyResponse:
					if (!HasFrequencyResponse())
						return kAudioUnitErr_InvalidProperty;
					if (inElement != 0)
						return kAudioUnitErr_InvalidElement;
					outDataSize = sizeof(PF_FrequencyResponse);
					outWritable = false;
					return noErr;
				default: break;
			}
		}
		return Base::GetPropertyInfo(inID, inScope, inElement, outDataSize, outWritable);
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
				case kAudioUnitProperty_BypassEffect:
				{
					const UInt32 bypassed = mBypassed.load(std::memory_order_relaxed) ? 1 : 0;
					std::memcpy(outData, &bypassed, sizeof(bypassed));
					return noErr;
				}
				case kAudioUnitProperty_ClassInfoFromDocument:
				{
					CFPropertyListRef classInfo = nullptr;
					const OSStatus result = SaveState(&classInfo);
					if (result == noErr)
						std::memcpy(outData, &classInfo, sizeof(classInfo));
					return result;
				}
				case kAudioUnitProperty_CocoaUI:
				{
					if (!HasEditor())
						return kAudioUnitErr_InvalidProperty;
					const PfCocoaView view = plugframe_au_cocoa_view();
					if (!view.bundle || !view.class_name)
						return kAudioUnitErr_InvalidProperty;
					AudioUnitCocoaViewInfo info{};
					info.mCocoaAUViewBundleLocation = static_cast<CFURLRef>(view.bundle);
					info.mCocoaAUViewClass[0] = static_cast<CFStringRef>(view.class_name);
					std::memcpy(outData, &info, sizeof(info));
					return noErr;
				}
				// The array, which the host releases, holds plain pointers.
				case kAudioUnitMigrateProperty_FromPlugin:
				{
					std::array<const void*, std::size(cPF_Replaced)> plugins{};
					for (size_t index = 0; index < plugins.size(); index++)
						plugins[index] = &cPF_Replaced[index];
					CFArrayRef const replaced =
						CFArrayCreate(nullptr, plugins.data(), static_cast<CFIndex>(plugins.size() - 1), nullptr);
					if (!replaced)
						return kAudio_MemFullError;
					std::memcpy(outData, &replaced, sizeof(replaced));
					return noErr;
				}
				case kAudioUnitMigrateProperty_OldAutomation:
				{
					AudioUnitParameterValueTranslation translation{};
					std::memcpy(&translation, outData, sizeof(translation));
					const OSStatus result = Translate(translation);
					if (result == noErr)
						std::memcpy(outData, &translation, sizeof(translation));
					return result;
				}
				case PLUGFRAME_AU_PROPERTY_PLUGIN:
				{
#if defined(PF_RELOAD)
					// The Rust view takes the instance the forwarder's handle is bound to, of its own image.
					const PfPlugin* const given = PF_ReloadInner(mPlugin);
#else
					const PfPlugin* const given = mPlugin;
#endif
					std::memcpy(outData, &given, sizeof(given));
					return noErr;
				}
				// The name in the length the host asks for: the whole one where it fits, or else the short one. The
				// host releases it.
				case kAudioUnitProperty_ParameterIDName:
				{
					AudioUnitParameterIDName asked{};
					std::memcpy(&asked, outData, sizeof(asked));
					const int index = IndexOf(inScope, asked.inID);
					if (index < 0)
						return kAudioUnitErr_InvalidParameter;
					const auto label = [this, index](uint32_t kind) {
						std::array<char, cPF_TextCapacity> text{};
						plugframe_parameter_label(mPlugin, static_cast<uint32_t>(index), kind, text.data(),
						                          text.size());
						return String(text.data());
					};
					CFStringRef name = label(PF_LABEL_NAME);
					if (asked.inDesiredLength > 0 && CFStringGetLength(name) > asked.inDesiredLength)
					{
						CFRelease(name);
						name = Cut(label(PF_LABEL_SHORT_NAME), asked.inDesiredLength);
					}
					asked.outName = name;
					std::memcpy(outData, &asked, sizeof(asked));
					return noErr;
				}
				// The SDK gives outData the size GetPropertyInfo said.
				case kAudioUnitProperty_DependentParameters:
				{
					const int index = IndexOf(inScope, inElement);
					std::vector<uint32_t> ids(index < 0 ? 0 : Dependents(index, nullptr, 0));
					if (ids.empty())
						return kAudioUnitErr_InvalidProperty;
					Dependents(index, ids.data(), static_cast<uint32_t>(ids.size()));
					auto* const dependents = static_cast<AUDependentParameter*>(outData);
					for (size_t at = 0; at < ids.size(); ++at)
						dependents[at] = {kAudioUnitScope_Global, ids[at]};
					return noErr;
				}
				// The SDK gives outData the size GetPropertyInfo said, and hands a host with less room the first ones.
				case kAudioUnitProperty_ParametersForOverview:
				{
					std::vector<uint32_t> ids(plugframe_overview(mPlugin, nullptr, 0));
					if (ids.empty())
						return kAudioUnitErr_InvalidProperty;
					plugframe_overview(mPlugin, ids.data(), static_cast<uint32_t>(ids.size()));
					auto* const overview = static_cast<AudioUnitParameter*>(outData);
					for (size_t at = 0; at < ids.size(); ++at)
						overview[at] = {this->GetComponentInstance(), ids[at], kAudioUnitScope_Global, 0};
					return noErr;
				}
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
				case kAudioUnitProperty_MIDIOutputCallbackInfo:
				{
					if (!mSendsMIDI)
						return kAudioUnitErr_InvalidProperty;
					// The host releases the names.
					CFMutableArrayRef const names = CFArrayCreateMutable(nullptr, 0, &kCFTypeArrayCallBacks);
					if (!names)
						return kAudio_MemFullError;
					for (UInt32 index = 0; index < mMIDIOutputCount; index++)
					{
						std::array<char, 256> text{};
						CFStringRef name = nullptr;
						if (plugframe_midi_output_name(index, text.data(), text.size()))
							name = CFStringCreateWithCString(nullptr, text.data(), kCFStringEncodingUTF8);
						CFArrayAppendValue(names, name ? name : CFSTR("MIDI Out"));
						if (name)
							CFRelease(name);
					}
					std::memcpy(outData, &names, sizeof(names));
					return noErr;
				}
				case kAudioUnitProperty_HostMIDIProtocol:
				case kAudioUnitProperty_AudioUnitMIDIProtocol:
				{
					if (!mSendsMIDI && !mTakesMIDI)
						return kAudioUnitErr_InvalidProperty;
					const SInt32 protocol = inID == kAudioUnitProperty_HostMIDIProtocol ? mHostProtocol : kMIDIProtocol_2_0;
					std::memcpy(outData, &protocol, sizeof(protocol));
					return noErr;
				}
				case kMusicDeviceProperty_SupportsStartStopNote:
				{
					if (cPF_UnitKind != PF_KIND_INSTRUMENT)
						return kAudioUnitErr_InvalidProperty;
					const UInt32 supported = 1;
					std::memcpy(outData, &supported, sizeof(supported));
					return noErr;
				}
				case kAudioUnitProperty_AllParameterMIDIMappings:
				{
					if (!mTakesMIDI)
						return kAudioUnitErr_InvalidProperty;
					// outData holds as many as GetPropertyInfo said in this same call of the host's, on this thread:
					// a message learned since may have added one, and another thread taken some away.
					auto* const mappings = static_cast<PfMidiMapping*>(outData);
					const uint32_t count = plugframe_au_midi_mappings(mPlugin, mappings, tMappingsTold);
					if (count < tMappingsTold)
						std::fill(mappings + count, mappings + tMappingsTold, PfMidiMapping{});
					return noErr;
				}
				case kAudioUnitProperty_HotMapParameterMIDIMapping:
					if (!mTakesMIDI)
						return kAudioUnitErr_InvalidProperty;
					if (!plugframe_au_learned_midi_mapping(mPlugin, static_cast<PfMidiMapping*>(outData)))
						return kAudioUnitErr_InvalidPropertyValue;
					return noErr;
				case kAudioUnitProperty_SupportsMPE:
				{
					if ((plugframe_shape() & PF_SHAPE_MPE) == 0)
						return kAudioUnitErr_InvalidProperty;
					const UInt32 supported = 1;
					std::memcpy(outData, &supported, sizeof(supported));
					return noErr;
				}
				case kAudioUnitProperty_FrequencyResponse:
					return FrequencyResponse(inElement, outData);
				default: break;
			}
		}
		return Base::GetProperty(inID, inScope, inElement, outData);
	}

	void PropertyChanged(AudioUnitPropertyID inID, AudioUnitScope inScope, AudioUnitElement inElement) override
	{
		// The SDK keeps the context name the host sets, the track's, and the nickname, the unit's own, and tells only
		// the properties' listeners of them. A host may set them off the main thread, where the plugin is not told: the
		// timer tells it.
		if ((inID == kAudioUnitProperty_ContextName || inID == kAudioUnitProperty_NickName) &&
		    inScope == kAudioUnitScope_Global)
		{
			CFStringRef const track = this->GetContextName();
			CFStringRef const own = this->GetNickName();
			plugframe_set_track(mPlugin, track ? Utf8(track).c_str() : nullptr, own ? Utf8(own).c_str() : nullptr, 0,
			                    pthread_main_np() != 0);
		}
		Base::PropertyChanged(inID, inScope, inElement);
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
		if (inScope == kAudioUnitScope_Global && inID == kAudioUnitProperty_ClassInfoFromDocument)
		{
			if (inDataSize != sizeof(CFPropertyListRef))
				return kAudioUnitErr_InvalidPropertyValue;
			CFPropertyListRef classInfo = nullptr;
			std::memcpy(&classInfo, inData, sizeof(classInfo));
			const OSStatus result = TakeBack(classInfo, false);
			mTookDocument = result == noErr;
			return result;
		}
		if (inScope == kAudioUnitScope_Global && inID == kAudioUnitProperty_AUHostIdentifier)
		{
			if (inDataSize < sizeof(AUHostIdentifier))
				return kAudioUnitErr_InvalidPropertyValue;
			AUHostIdentifier identifier{};
			std::memcpy(&identifier, inData, sizeof(identifier));
			const std::string version = VersionText(identifier.hostVersion);
			const std::string name = identifier.hostName ? Utf8(identifier.hostName) : std::string();
			mInLogic.store(IsLogic(name), std::memory_order_relaxed);
			plugframe_set_host(mPlugin, identifier.hostName ? name.c_str() : nullptr, version.c_str(),
			                   pthread_main_np() != 0);
			return noErr;
		}
		// The bypass is set here rather than by the effect base, which resets the unit as the bypass ends and which a
		// music device does not have: plugframe's processor runs while bypassed, so that it is ready, with its audio,
		// when the bypass ends. The editor bypasses the unit through this property too: the host's listeners hear of it.
		if (inScope == kAudioUnitScope_Global && inID == kAudioUnitProperty_BypassEffect)
		{
			if (inDataSize < sizeof(UInt32))
				return kAudioUnitErr_InvalidPropertyValue;
			UInt32 bypassed = 0;
			std::memcpy(&bypassed, inData, sizeof(bypassed));
			mBypassed.store(bypassed != 0, std::memory_order_relaxed);
			this->PropertyChanged(kAudioUnitProperty_BypassEffect, kAudioUnitScope_Global, 0);
			return noErr;
		}
		// A pair of two layouts has buffers of its own for each side: processing it in place would fail every render.
		// The host's choice holds for the pairs of one layout processing is set up in afterwards.
		if constexpr (cPF_Effect)
			if (inScope == kAudioUnitScope_Global && inID == kAudioUnitProperty_InPlaceProcessing)
			{
				if (inDataSize != sizeof(UInt32))
					return kAudioUnitErr_InvalidPropertyValue;
				UInt32 inPlace = 0;
				std::memcpy(&inPlace, inData, sizeof(inPlace));
				if (inPlace != 0 && mApart)
					return kAudioUnitErr_InvalidPropertyValue;
				mInPlaceAsked = inPlace != 0;
			}
		if (inScope == kAudioUnitScope_Global && inID == kAudioUnitProperty_MIDIOutputCallback && mSendsMIDI)
		{
			if (inDataSize < sizeof(AUMIDIOutputCallbackStruct))
				return kAudioUnitErr_InvalidPropertyValue;
			AUMIDIOutputCallbackStruct callback{};
			std::memcpy(&callback, inData, sizeof(callback));
			// The render takes the callback and its user data together, as one pair the host set; the pairs set before
			// stay until the unit ends, as a render may still be calling one.
			auto output = std::make_unique<const PF_MIDIOutput>(PF_MIDIOutput{ callback.midiOutputCallback,
			                                                                  callback.userData });
			mMIDIOutput.store(output.get(), std::memory_order_release);
			mMIDIOutputs.push_back(std::move(output));
			return noErr;
		}
		if (inScope == kAudioUnitScope_Global && inID == kAudioUnitProperty_MIDIOutputEventListCallback && mSendsMIDI)
		{
			if (inDataSize < sizeof(AUMIDIEventListBlock))
				return kAudioUnitErr_InvalidPropertyValue;
			AUMIDIEventListBlock block = nullptr;
			std::memcpy(&block, inData, sizeof(block));
			// Kept until the unit ends, as the callbacks are.
			auto output = std::make_unique<const PF_MIDIListOutput>(block);
			mMIDIListOutput.store(output.get(), std::memory_order_release);
			mMIDIListOutputs.push_back(std::move(output));
			return noErr;
		}
		if (inScope == kAudioUnitScope_Global && inID == kAudioUnitProperty_HostMIDIProtocol && (mSendsMIDI || mTakesMIDI))
		{
			if (this->IsInitialized())
				return kAudioUnitErr_Initialized;
			SInt32 protocol = 0;
			if (inDataSize != sizeof(protocol))
				return kAudioUnitErr_InvalidPropertyValue;
			std::memcpy(&protocol, inData, sizeof(protocol));
			if (protocol != kMIDIProtocol_1_0 && protocol != kMIDIProtocol_2_0)
				return kAudioUnitErr_InvalidPropertyValue;
			mHostProtocol = protocol;
			return noErr;
		}
		if (inScope == kAudioUnitScope_Global && mTakesMIDI)
			switch (inID)
			{
				case kAudioUnitProperty_AllParameterMIDIMappings:
					return SetMappings(PF_MAPPINGS_SET_ALL, inData, inDataSize);
				case kAudioUnitProperty_AddParameterMIDIMapping: return SetMappings(PF_MAPPINGS_ADD, inData, inDataSize);
				case kAudioUnitProperty_RemoveParameterMIDIMapping:
					return SetMappings(PF_MAPPINGS_REMOVE, inData, inDataSize);
				case kAudioUnitProperty_HotMapParameterMIDIMapping:
					if (inDataSize != sizeof(AUParameterMIDIMapping) ||
					    !plugframe_au_learn_midi_mapping(mPlugin, static_cast<const PfMidiMapping*>(inData)))
						return kAudioUnitErr_InvalidPropertyValue;
					return noErr;
				default: break;
			}
		return Base::SetProperty(inID, inScope, inElement, inData, inDataSize);
	}

	/// The SDK's call for a property set to null data, which takes every mapping away, or ends the host's wait for a
	/// message to map.
	OSStatus RemovePropertyValue(AudioUnitPropertyID inID, AudioUnitScope inScope, AudioUnitElement inElement) override
	{
		if (inScope == kAudioUnitScope_Global && inID == kAudioUnitProperty_AllParameterMIDIMappings && mTakesMIDI)
		{
			// The SDK tells no listener of a value removed, as it does of one set.
			if (plugframe_au_change_midi_mappings(mPlugin, PF_MAPPINGS_REPLACE, nullptr, 0))
				this->PropertyChanged(kAudioUnitProperty_AllParameterMIDIMappings, kAudioUnitScope_Global, 0);
			return noErr;
		}
		if (inScope == kAudioUnitScope_Global && inID == kAudioUnitProperty_HotMapParameterMIDIMapping && mTakesMIDI)
		{
			plugframe_au_learn_midi_mapping(mPlugin, nullptr);
			return noErr;
		}
		return Base::RemovePropertyValue(inID, inScope, inElement);
	}

	/// The class info holds plugframe's state and the host's mappings, and of the elements' names those the host set.
	OSStatus SaveState(CFPropertyListRef* outData) override
	{
		// No bytes are a plugin that could not save: a class info without them would open as the defaults.
		const PfBytes bytes = plugframe_save(mPlugin, false);
		if (!bytes.data)
			return kAudioUnitErr_CannotDoInCurrentContext;
		const auto state =
			ausdk::Owned<CFDataRef>::from_create(CFDataCreate(nullptr, bytes.data, static_cast<CFIndex>(bytes.len)));
		plugframe_bytes_free(bytes);
		if (!*state)
			return kAudio_MemFullError;
		// The timer names the elements holding the lock, so that the names saved are those looked at here.
		const std::lock_guard<std::recursive_mutex> work(mNotices->work);
		const OSStatus result = Base::SaveState(outData);
		if (result != noErr)
			return result;
		// The base class makes the class info a mutable dictionary.
		auto* const classInfo = static_cast<CFMutableDictionaryRef>(const_cast<void*>(*outData));
		LeaveOutGivenNames(classInfo);
		CFDictionarySetValue(classInfo, StateKey(), *state);
		if (const std::vector<PfMidiMapping> mappings = Mappings(); !mappings.empty())
		{
			CFDataRef const data = CFDataCreate(nullptr, reinterpret_cast<const UInt8*>(mappings.data()),
			                                    static_cast<CFIndex>(mappings.size() * sizeof(PfMidiMapping)));
			if (!data)
				return kAudio_MemFullError;
			CFDictionarySetValue(classInfo, MappingsKey(), data);
			CFRelease(data);
		}
		return noErr;
	}

	/// The base's call for the class info set outside a document.
	OSStatus RestoreState(CFPropertyListRef plist) override { return TakeBack(plist, mTookDocument); }

	/// Takes back a class info, a preset's or a project's. One that is neither this unit's nor an older one's whose place
	/// it takes, or that holds no state plugframe or the plugin takes back, as one the plugin's check_state refuses, is an
	/// error that changes nothing: plugframe takes its state back before the base restores the rest of the class info, the
	/// preset's name, the element names and the render quality.
	OSStatus TakeBack(CFPropertyListRef plist, bool preset)
	{
		if (!plist || CFGetTypeID(plist) != CFDictionaryGetTypeID())
			return kAudioUnitErr_InvalidPropertyValue;
		const auto* const given = static_cast<CFDictionaryRef>(plist);
		const bool own = IsOwn(given);
		if (!own && !IsReplaced(given))
			return kAudioUnitErr_InvalidPropertyValue;
		// The base class reads the parameters' values from the class info's data without checking its length, so broken
		// data is read past its end. plugframe's state holds the values, so the base class is given the class info
		// without the data.
		const auto classInfo = ausdk::Owned<CFMutableDictionaryRef>::from_create(
			CFDictionaryCreateMutableCopy(nullptr, 0, static_cast<CFDictionaryRef>(plist)));
		if (!*classInfo)
			return kAudio_MemFullError;
		CFDictionaryRemoveValue(*classInfo, CFSTR(kAUPresetDataKey));
		// The base class takes the unit's own alone.
		if (!own && !SetOwnIDs(*classInfo))
			return kAudio_MemFullError;
		const auto* const state = static_cast<CFDataRef>(CFDictionaryGetValue(given, StateKey()));
		const uint32_t restored =
			state && CFGetTypeID(state) == CFDataGetTypeID()
				? plugframe_restore(mPlugin, CFDataGetBytePtr(state), static_cast<size_t>(CFDataGetLength(state)), preset)
				: Adopt(given, preset);
		if (restored == PF_RESTORED_NOTHING)
			return kAudioUnitErr_InvalidPropertyValue;
		if (!preset && mTakesMIDI)
			TakeMappings(given);
		const OSStatus result = Base::RestoreState(*classInfo);
		// The element's parameters take the values plugframe holds: the state's, though the plugin did not take back its
		// own part of it.
		TakeValues(false);
		if (result != noErr)
			return result;
		if (restored != PF_RESTORED_ALL)
			return kAudioUnitErr_InvalidPropertyValue;
		return noErr;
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
		this->SetAFactoryPresetAsCurrent(mPresets[static_cast<size_t>(index)]);
		return noErr;
	}

	/// The key's element, in as many channels as one of its layouts, and an auxiliary one in its layout's, or an
	/// auxiliary input in mono or stereo where its layout is the other.
	bool ValidFormat(AudioUnitScope inScope, AudioUnitElement inElement,
	                 const AudioStreamBasicDescription& inNewFormat) override
	{
		if (const uint32_t aux = AuxLayout(inScope, inElement);
		    aux != PF_LAYOUT_NONE && plugframe_layout_channels(aux) != inNewFormat.mChannelsPerFrame &&
		    !(inScope == kAudioUnitScope_Input && MonoOrStereo(aux, inNewFormat.mChannelsPerFrame)))
			return false;
		if (mSidechain && inScope == kAudioUnitScope_Input && inElement == cPF_KeyElement &&
		    std::none_of(mKeyLayouts.begin(), mKeyLayouts.end(), [&inNewFormat](uint32_t layout) {
			    return plugframe_layout_channels(layout) == inNewFormat.mChannelsPerFrame;
		    }))
			return false;
		return Base::ValidFormat(inScope, inElement, inNewFormat);
	}

protected:
	/// The host's mappings of MIDI messages to parameters.
	[[nodiscard]] std::vector<PfMidiMapping> Mappings() const
	{
		std::vector<PfMidiMapping> mappings(plugframe_au_midi_mappings(mPlugin, nullptr, 0));
		const uint32_t count =
			plugframe_au_midi_mappings(mPlugin, mappings.data(), static_cast<uint32_t>(mappings.size()));
		mappings.resize(std::min<size_t>(mappings.size(), count));
		return mappings;
	}

	/// Changes the mappings by those in data, of size bytes, as how says (PF_MAPPINGS_*), and tells the host's listeners
	/// where that changed any: but not of all put in the others' place, which the SDK tells, as of each property set.
	OSStatus SetMappings(uint32_t how, const void* data, UInt32 size)
	{
		// None is what a host reads of a unit without a mapping, and sets back to have none again.
		if ((size == 0 && how != PF_MAPPINGS_SET_ALL) || size % sizeof(PfMidiMapping) != 0)
			return kAudioUnitErr_InvalidPropertyValue;
		const bool result = plugframe_au_change_midi_mappings(mPlugin, how, static_cast<const PfMidiMapping*>(data),
		                                                      size / sizeof(PfMidiMapping));
		if (how == PF_MAPPINGS_SET_ALL && !result)
			return kAudioUnitErr_InvalidPropertyValue;
		if (how != PF_MAPPINGS_SET_ALL && result)
			this->PropertyChanged(kAudioUnitProperty_AllParameterMIDIMappings, kAudioUnitScope_Global, 0);
		return noErr;
	}

	/// The mappings classInfo, a project's, holds take the place of the unit's: none where it holds none. Its data may
	/// be anything's: what is past the last whole mapping is not read.
	void TakeMappings(CFDictionaryRef classInfo)
	{
		const auto* const data = static_cast<CFDataRef>(CFDictionaryGetValue(classInfo, MappingsKey()));
		const bool given = data && CFGetTypeID(data) == CFDataGetTypeID();
		const auto* const mappings = given ? reinterpret_cast<const PfMidiMapping*>(CFDataGetBytePtr(data)) : nullptr;
		const size_t count = given ? static_cast<size_t>(CFDataGetLength(data)) / sizeof(PfMidiMapping) : 0;
		if (plugframe_au_change_midi_mappings(mPlugin, PF_MAPPINGS_REPLACE, mappings, count))
			this->PropertyChanged(kAudioUnitProperty_AllParameterMIDIMappings, kAudioUnitScope_Global, 0);
	}

	/// The sample rate of the output's format, which every kind has.
	Float64 SampleRate() AUSDK_RTSAFE { return this->Output(0).GetStreamFormat().mSampleRate; }

	/// The element of the plugin's auxiliary input at index, after the main input's and the key's.
	[[nodiscard]] AudioUnitElement AuxInputElement(UInt32 index) const
	{
		return (cPF_Effect ? 1 : 0) + (mSidechain ? 1 : 0) + index;
	}

	/// Names the element of the plugin's auxiliary input at index if input, or of its auxiliary output, as the plugin
	/// names it now, or else by the bus's own name; whether that changed since the last time. A name the host set stays
	/// until it does. As the unit is made, and then on the main thread.
	bool NameAux(bool input, UInt32 index)
	{
		std::array<char, cPF_AuxNameBytes> name{};
		if (!plugframe_given_aux_name(mPlugin, input, index, name.data(), name.size()))
			plugframe_aux_name(input, index, name.data(), name.size());
		std::vector<PF_AuxName>& names = input ? mAuxInputNames : mAuxOutputNames;
		if (names.size() <= index)
			names.resize(index + 1);
		PF_AuxName& given = names[index];
		if (*given.string && given.text == name.data())
			return false;
		given.text = name.data();
		given.replaced = std::move(given.string);
		given.string = ausdk::Owned<CFStringRef>::from_create(String(name.data()));
		if (input)
			this->Input(AuxInputElement(index)).SetName(*given.string);
		else
			this->Output(1 + index).SetName(*given.string);
		return true;
	}

	/// Takes the names the unit gave its elements out of classInfo, as the base class made it with mutable dictionaries:
	/// taken back, one would stand in place of the name the plugin gives the element then. A name the host set stays.
	void LeaveOutGivenNames(CFMutableDictionaryRef classInfo)
	{
		const auto dictionary = [](CFDictionaryRef in, CFStringRef key) {
			return static_cast<CFMutableDictionaryRef>(const_cast<void*>(CFDictionaryGetValue(in, key)));
		};
		CFMutableDictionaryRef const scopes = dictionary(classInfo, CFSTR(kAUPresetElementNameKey));
		if (!scopes)
			return;
		const auto number = [](UInt32 value) {
			return ausdk::Owned<CFStringRef>::from_create(CFStringCreateWithFormat(nullptr, nullptr, CFSTR("%u"), value));
		};
		const auto leaveOut = [&](AudioUnitScope scope, AudioUnitElement element, CFStringRef given) {
			const auto scopeKey = number(scope);
			const auto elementKey = number(element);
			CFMutableDictionaryRef const elements = dictionary(scopes, *scopeKey);
			if (!elements)
				return;
			const void* const name = CFDictionaryGetValue(elements, *elementKey);
			if (name && given && CFEqual(name, given))
				CFDictionaryRemoveValue(elements, *elementKey);
			if (CFDictionaryGetCount(elements) == 0)
				CFDictionaryRemoveValue(scopes, *scopeKey);
		};
		if (mSidechain)
			leaveOut(kAudioUnitScope_Input, cPF_KeyElement, KeyName());
		for (UInt32 index = 0; index < mAuxInputNames.size(); index++)
			leaveOut(kAudioUnitScope_Input, AuxInputElement(index), *mAuxInputNames[index].string);
		for (UInt32 index = 0; index < mAuxOutputNames.size(); index++)
			leaveOut(kAudioUnitScope_Output, 1 + index, *mAuxOutputNames[index].string);
		if (CFDictionaryGetCount(scopes) == 0)
			CFDictionaryRemoveValue(classInfo, CFSTR(kAUPresetElementNameKey));
	}

	/// Whether channels are mono's or stereo's, and layout the other.
	[[nodiscard]] static bool MonoOrStereo(uint32_t layout, UInt32 channels)
	{
		return (layout == PF_LAYOUT_STEREO && channels == 1) || (layout == PF_LAYOUT_MONO && channels == 2);
	}

	/// The layouts the element takes, the main ones those of their side of the plugin's pairs, in the pairs' order; none
	/// for an element whose channels are no audio of the plugin's.
	[[nodiscard]] std::vector<uint32_t> Layouts(AudioUnitScope scope, AudioUnitElement element) const
	{
		if (const uint32_t aux = AuxLayout(scope, element); aux != PF_LAYOUT_NONE)
			return { aux };
		if (mSidechain && scope == kAudioUnitScope_Input && element == cPF_KeyElement)
			return mKeyLayouts;
		if (cPF_Effect && scope == kAudioUnitScope_Input && element == 0)
			return mInputLayouts;
		if (cPF_Audio && scope == kAudioUnitScope_Output && element == 0)
			return mOutputLayouts;
		return {};
	}

	/// The layout of the auxiliary element of scope; none for an element that is not an auxiliary one.
	[[nodiscard]] uint32_t AuxLayout(AudioUnitScope scope, AudioUnitElement element) const
	{
		if (scope == kAudioUnitScope_Input && element >= AuxInputElement(0) &&
		    element - AuxInputElement(0) < mAuxInputLayouts.size())
			return mAuxInputLayouts[element - AuxInputElement(0)];
		if (scope == kAudioUnitScope_Output && element >= 1 && element - 1 < mAuxOutputLayouts.size())
			return mAuxOutputLayouts[element - 1];
		return PF_LAYOUT_NONE;
	}

	/// Renders every output element once for a time stamp, whichever the host pulls first: those it does not pull now
	/// are prepared in buffers of their own, which keep their audio for its pulls of them at the same time stamp, and
	/// the main output, which an effect may have processed in the input's buffers, is copied into its own. An auxiliary
	/// output starts silent; one without buffers of its own is silence when pulled after another.
	OSStatus RenderBus(AudioUnitRenderActionFlags& ioActionFlags, const AudioTimeStamp& inTimeStamp,
	                   UInt32 inBusNumber, UInt32 inNumberFrames) AUSDK_RTSAFE override
	{
		if (mAuxOutputLayouts.empty())
			return Base::RenderBus(ioActionFlags, inTimeStamp, inBusNumber, inNumberFrames);
		const UInt32 elements = 1 + static_cast<UInt32>(mAuxOutputLayouts.size());
		if (!this->NeedsToRender(inTimeStamp))
		{
			if (inBusNumber < elements && !mRendered[inBusNumber])
				if (const auto buffers = this->Output(inBusNumber).GetBufferListOrError())
					Silence(*buffers);
			return noErr;
		}
		for (UInt32 element = 0; element < elements; element++)
		{
			ausdk::AUOutputElement& output = this->Output(element);
			mRendered[element] = element == inBusNumber ||
			                     (output.WillAllocateBuffer() && output.PrepareBufferOrError(inNumberFrames));
			if (element > 0 && mRendered[element])
				if (const auto buffers = output.GetBufferListOrError())
					Silence(*buffers);
		}
		const OSStatus result = this->Render(ioActionFlags, inTimeStamp, inNumberFrames);
		// A render that failed before processing wrote nothing: the other buses pulled at this time stamp get silence, not
		// the last block. One whose processor could not process the block left in every bus what is to be heard.
		if (result != noErr && !mFailed)
		{
			mRendered.fill(false);
			return result;
		}
		if (inBusNumber != 0 && mRendered[0])
		{
			ausdk::AUOutputElement& main = this->Output(0);
			const auto rendered = main.GetBufferListOrError();
			std::array<const void*, cPF_MaxChannels> from{};
			const UInt32 buffers = rendered ? std::min(rendered->mNumberBuffers, cPF_MaxChannels) : 0;
			for (UInt32 buffer = 0; buffer < buffers; buffer++)
				from[buffer] = rendered->mBuffers[buffer].mData;
			if (const auto own = main.PrepareBufferOrError(inNumberFrames))
				for (UInt32 buffer = 0; buffer < std::min(buffers, own->mNumberBuffers); buffer++)
					if (from[buffer] && from[buffer] != own->mBuffers[buffer].mData)
						std::memmove(own->mBuffers[buffer].mData, from[buffer], inNumberFrames * sizeof(float));
		}
		return result;
	}

	/// Sets a parameter as a scheduled event says, for a render of frames frames. A ramp of a continuous parameter is
	/// its values at its start, or at the render's first frame for one that began before it, at each step's frame up to
	/// its end or the render's, and there; the steps are counted from the render's first frame, so that ramps under way
	/// together split it at the same frames. Any other parameter takes the first of these, and the ramp's end where the
	/// render reaches it. A ramp that goes on past the render leaves the parameter at the value it reached: a host sends
	/// it again for each render it spans, and may stop before its end.
	void TakeEvent(const AudioUnitParameterEvent& event, UInt32 frames) AUSDK_RTSAFE
	{
		if (event.eventType == kParameterEvent_Immediate)
		{
			const auto& immediate = event.eventValues.immediate;
			SetParameter(event.parameter, event.scope, event.element, immediate.value, immediate.bufferOffset);
			return;
		}
		// A ramp that began before this render, as a host sends one again for each render it spans, starts here at
		// the value it has reached; one that ended before it is its end value.
		const auto& ramp = event.eventValues.ramp;
		const SInt64 start = ramp.startBufferOffset;
		const SInt64 end = start + static_cast<SInt64>(ramp.durationInFrames);
		if (start >= frames && end > frames)
			return;
		const auto reach = [this, &event, &ramp, start](SInt64 frame) AUSDK_RTSAFE_LAMBDA {
			const auto part = static_cast<AudioUnitParameterValue>(frame - start) /
			                  static_cast<AudioUnitParameterValue>(ramp.durationInFrames);
			SetParameter(event.parameter, event.scope, event.element,
			             ramp.startValue + (ramp.endValue - ramp.startValue) * part, static_cast<UInt32>(frame));
		};
		const SInt64 first = std::max<SInt64>(start, 0);
		if (end > first)
			reach(first);
		const bool ramps = Ramps(event.scope, event.parameter);
		if (ramps)
		{
			const UInt32 most = this->GetMaxFramesPerSlice();
			const UInt32 part = most / cPF_RampSteps + (most % cPF_RampSteps != 0 ? 1 : 0);
			const SInt64 step = std::max(cPF_RampStepFrames, part);
			const SInt64 stop = std::min<SInt64>(end, frames);
			for (SInt64 frame = (first / step + 1) * step; frame < stop; frame += step)
				reach(frame);
		}
		if (end <= frames)
			SetParameter(event.parameter, event.scope, event.element, ramp.endValue,
			             static_cast<UInt32>(std::max<SInt64>(end, 0)));
		else if (ramps)
			reach(frames);
	}

	/// Takes the events scheduled for the render, before the SDK's effect base, which would split the render at those it
	/// finds in the list. Pulls the key and the auxiliary inputs, where the host feeds their elements, and copies them,
	/// before the main input is pulled and the block processed: a host may render the main input into the buffers it gave
	/// them. Notes the render's time stamp, for the MIDI the block sends.
	void BeginRender(const AudioTimeStamp& inTimeStamp, UInt32 nFrames) AUSDK_RTSAFE
	{
		auto& held = this->GetParamEventList();
		for (const AudioUnitParameterEvent& event : held)
			TakeEvent(event, nFrames);
		held.clear();
		mTimeStamp = inTimeStamp;
		mProcessed = false;
		mFailed = false;
		mKeyChannels = 0;
		for (UInt32 index = 0; index < mAuxInputLayouts.size(); index++)
		{
			mAuxInputsGiven[index] = nullptr;
			const AudioUnitElement element = AuxInputElement(index);
			ausdk::AUInputElement& input = this->Input(element);
			AudioUnitRenderActionFlags flags = 0;
			if (!input.IsActive() || input.PullInput(flags, inTimeStamp, element, nFrames) != noErr)
				continue;
			const AudioBufferList& buffers = input.GetBufferList();
			const UInt32 channels = plugframe_layout_channels(mAuxInputLayouts[index]);
			const auto from = [&buffers](UInt32 channel) {
				return static_cast<const float*>(buffers.mBuffers[channel].mData);
			};
			if (buffers.mNumberBuffers == channels)
			{
				// Copied in the element's order; mAuxInputs has them in plugframe's.
				for (UInt32 channel = 0; channel < channels; channel++)
					std::memcpy(mAuxCopies[index][channel].data(), from(channel), nFrames * sizeof(float));
			}
			else if (buffers.mNumberBuffers == 1 && channels == 2)
			{
				for (UInt32 channel = 0; channel < channels; channel++)
					std::memcpy(mAuxCopies[index][channel].data(), from(0), nFrames * sizeof(float));
			}
			else if (buffers.mNumberBuffers == 2 && channels == 1)
			{
				for (UInt32 frame = 0; frame < nFrames; frame++)
					mAuxCopies[index][0][frame] = 0.5F * (from(0)[frame] + from(1)[frame]);
			}
			else
				continue;
			mAuxInputsGiven[index] = mAuxInputs[index].data();
		}
		if (!mSidechain)
			return;
		ausdk::AUInputElement& key = this->Input(cPF_KeyElement);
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

	/// Gives no key for the block where Logic Pro fed the key's element the main input, input, of nFrames frames yet to be
	/// processed: its callback, its flags and the element's properties are the same with None in the Side Chain menu as
	/// with a track, so only the audio tells. A block of silence on both says neither, and goes on as the last that did.
	/// A track that plays the very samples of the input is no key either; the menu leaves out the plugin's own.
	void DropInputAsKey(const AudioBufferList& input, UInt32 nFrames) AUSDK_RTSAFE
	{
		if (!mInLogic.load(std::memory_order_relaxed) || input.mNumberBuffers < mKeyChannels)
			return;
		bool same = true;
		bool silent = true;
		for (UInt32 channel = 0; same && channel < mKeyChannels; channel++)
		{
			const auto* const key = mKeyCopy[channel].data();
			same = std::memcmp(key, input.mBuffers[channel].mData, nFrames * sizeof(float)) == 0;
			silent = silent && std::all_of(key, key + nFrames, [](float sample) { return sample == 0.0F; });
		}
		if (!same || !silent)
			mInputIsKey = same;
		if (mInputIsKey)
			mKeyChannels = 0;
	}

	/// Processes a block of frames frames: the inputs, of input channels, in plugframe's order, and the outputs, of
	/// output channels, in place; then gives the host the MIDI the block sent. Notes a block the processor could not
	/// process for the render's end: the SDK's effect base leaves out the parts of a render after one that fails.
	void Process(const float* const* inputs, UInt32 inputChannels, float* const* outputs, UInt32 outputChannels,
	             UInt32 frames) AUSDK_RTSAFE
	{
		mProcessed = true;
		plugframe_set_bypass(mPlugin, mBypassed.load(std::memory_order_relaxed));
		// Each auxiliary output the render prepared, in plugframe's order.
		std::array<float* const*, cPF_MaxAux> auxOutputs{};
		for (UInt32 index = 0; index < mAuxOutputLayouts.size(); index++)
		{
			const auto buffers = this->Output(1 + index).GetBufferListOrError();
			const UInt32 channels = plugframe_layout_channels(mAuxOutputLayouts[index]);
			if (frames == 0 || !mRendered[1 + index] || !buffers || buffers->mNumberBuffers != channels)
				continue;
			for (UInt32 channel = 0; channel < channels; channel++)
				mAuxOutputs[index][channel] =
					static_cast<float*>(buffers->mBuffers[mAuxOutputOrders[index].order[channel]].mData);
			auxOutputs[index] = mAuxOutputs[index].data();
		}
		if (!plugframe_process(mPlugin, inputs, inputChannels, outputs, outputChannels, frames,
		                       mKeyChannels > 0 ? mKey.data() : nullptr, mKeyChannels, mAuxInputsGiven.data(),
		                       static_cast<uint32_t>(mAuxInputLayouts.size()), auxOutputs.data(),
		                       static_cast<uint32_t>(mAuxOutputLayouts.size()), Transport()))
			mFailed = true;
		if (mSendsMIDI)
			SendMIDI();
	}

	/// Ends a render: one that failed before processing its block, as one whose input the host does not connect, hands
	/// the plugin the events held for it in a block of no frames, rather than leave them for the next render, at this
	/// one's offsets. The render's status, of result: an error where the processor could not process a block of it, which
	/// a host may render later.
	OSStatus EndRender(OSStatus result) AUSDK_RTSAFE
	{
		if (!mProcessed)
		{
			Process(nullptr, 0, nullptr, 0, 0);
			// The render failed already, with nothing written.
			mFailed = false;
		}
		return result == noErr && mFailed ? kAudioUnitErr_CannotDoInCurrentContext : result;
	}

	/// Puts a MIDI event a block sent at the end of the list, in packets of its own of cPF_PacketBytes at most: a host
	/// may read each packet as one message, and Logic Pro reads no more of a packet. On the render thread.
	static void SendEvent(void* context, uint32_t offset, const uint8_t* data, size_t len) noexcept
	{
		auto& unit = *static_cast<PF_Unit*>(context);
		for (size_t sent = 0; sent < len; sent += cPF_PacketBytes)
			unit.AddPacket(offset, data + sent, std::min(len - sent, cPF_PacketBytes));
	}

	/// Puts a packet of len bytes at the end of the list, the list given to the host first when it is full; on the
	/// render thread. MIDIPacketListAdd would join it to the last packet of its time stamp.
	void AddPacket(uint32_t offset, const uint8_t* data, size_t len) AUSDK_RTSAFE
	{
		auto* const list = reinterpret_cast<MIDIPacketList*>(mPackets.data());
		const auto* const end = reinterpret_cast<const Byte*>(mPackets.data() + mPackets.size());
		MIDIPacket* packet = list->numPackets == 0 ? &list->packet[0] : MIDIPacketNext(mPacket);
		if (reinterpret_cast<const Byte*>(packet) + offsetof(MIDIPacket, data) + len > end)
		{
			GiveMIDI(*list);
			packet = MIDIPacketListInit(list);
		}
		packet->timeStamp = offset;
		packet->length = static_cast<UInt16>(len);
		std::memcpy(packet->data, data, len);
		list->numPackets++;
		mPacket = packet;
	}

	/// Takes a packet of the MIDI a block sent, and gives the host each message in an event list of its own: a system
	/// exclusive message's packets together, as many at once as an event packet's words hold, as AudioToolbox hands a
	/// host that set the callback a MIDI packet for each event packet. On the render thread.
	static void SendPacket(void* context, uint32_t offset, const uint32_t* words, size_t count) noexcept
	{
		static_cast<PF_Unit*>(context)->AddToEventList(offset, words, count);
	}

	/// The list's time is the render's and its packet's the frame the message comes at.
	void AddToEventList(uint32_t offset, const uint32_t* words, size_t count) AUSDK_RTSAFE
	{
		MIDIEventPacket& packet = mEventList.packet[0];
		std::memcpy(&packet.words[packet.wordCount], words, count * sizeof(*words));
		packet.wordCount += static_cast<UInt32>(count);
		// A system exclusive message's start and middle, after which its next packet comes.
		const uint32_t part = (words[0] >> 20) & 0xFU;
		const bool goesOn = words[0] >> 28 == kMIDIMessageTypeSysEx
			&& (part == kMIDISysExStatusStart || part == kMIDISysExStatusContinue);
		if (goesOn && packet.wordCount + count <= std::size(packet.words))
			return;
		mEventList.protocol = static_cast<MIDIProtocolID>(mHostProtocol);
		mEventList.numPackets = 1;
		packet.timeStamp = offset;
		const PF_MIDIListOutput* const output = mMIDIListOutput.load(std::memory_order_acquire);
		if (output && output->block)
			output->block(static_cast<AUEventSampleTime>(mTimeStamp.mSampleTime), static_cast<uint8_t>(mGivenOutput),
			              &mEventList);
		packet.wordCount = 0;
	}

	/// Gives the host the MIDI events the block sent, one output's after the other's, through the event list block it
	/// set, or else the callback, if any; on the render thread.
	void SendMIDI() AUSDK_RTSAFE
	{
		const PF_MIDIListOutput* const lists = mMIDIListOutput.load(std::memory_order_acquire);
		const PF_MIDIOutput* const output = mMIDIOutput.load(std::memory_order_acquire);
		for (mGivenOutput = 0; mGivenOutput < mMIDIOutputCount; mGivenOutput++)
		{
			if (lists && lists->block)
			{
				plugframe_output_packets(mPlugin, mGivenOutput, mHostProtocol == kMIDIProtocol_2_0,
				                         PfPacketSender{ this, &PF_Unit::SendPacket });
				continue;
			}
			if (!output || !output->callback)
				return;
			auto* const list = reinterpret_cast<MIDIPacketList*>(mPackets.data());
			mPacket = MIDIPacketListInit(list);
			plugframe_output_midi(mPlugin, mGivenOutput, PfMidiSender{ this, &PF_Unit::SendEvent });
			if (list->numPackets > 0)
				GiveMIDI(*list);
		}
	}

	/// Calls the host's MIDI output callback with list, of the output being given, the time stamp the render's, each
	/// packet's the frame it comes at.
	void GiveMIDI(const MIDIPacketList& list) AUSDK_RTSAFE
	{
		const PF_MIDIOutput* const output = mMIDIOutput.load(std::memory_order_acquire);
		if (output && output->callback)
			output->callback(output->userData, &mTimeStamp, mGivenOutput, &list);
	}

	PfPlugin* const mPlugin;
	/// The plugin takes a key input, on the key's element.
	const bool mSidechain;
	/// The plugin's pairs of main input and output layouts.
	const std::vector<PF_Pair> mPairs;
	/// The layouts of the plugin's auxiliary inputs and outputs, in its order.
	const std::vector<uint32_t> mAuxInputLayouts;
	const std::vector<uint32_t> mAuxOutputLayouts;
	/// Their names, in the same order.
	std::vector<PF_AuxName> mAuxInputNames;
	std::vector<PF_AuxName> mAuxOutputNames;
	/// The layouts the key's element takes: mono, stereo and those of the pairs.
	std::vector<uint32_t> mKeyLayouts;
	/// The channels of input element 0 and of the output with which the unit initializes.
	std::vector<AUChannelInfo> mChannelInfo;
	/// mChannelInfo, and as many channels in as out, for the effect base while it initializes the unit.
	std::vector<AUChannelInfo> mInitializeInfo;
	bool mInitializing{ false };
	/// The layouts the main input's element and the main output's take: those of their side of the pairs, in their order.
	std::vector<uint32_t> mInputLayouts;
	std::vector<uint32_t> mOutputLayouts;
	/// The layouts processing is set up in, of the input and the output, and their channels, none for none. Where each
	/// channel has a processor of its own, the layouts are none, and the channels in the elements' order.
	PF_ElementLayout mInputLayout;
	PF_ElementLayout mOutputLayout;
	UInt32 mInputChannels{ 0 };
	UInt32 mOutputChannels{ 0 };

private:
	/// Whether the plugin may process input and output, which match none of its pairs, with a processor for each
	/// channel: an effect's that allows it, of as many channels, whose tags do not say that they come in other orders.
	static bool PerChannel(const PF_Element& input, const PF_Element& output)
	{
		return cPF_Effect && plugframe_processor_per_channel() && input.channels == output.channels &&
		       input.channels >= 2 && input.channels <= cPF_MaxChannels &&
		       !(input.labelled && output.labelled && !input.named.Same(output.named));
	}

	/// Sets processing up in the first of the plugin's pairs the elements match, or where they match none and it may,
	/// with a processor for each channel, holding the work lock; whether the plugin took it.
	bool SetUp()
	{
		const std::lock_guard<std::recursive_mutex> work(mNotices->work);
		const PF_Element input = cPF_Effect ? ElementOf(kAudioUnitScope_Input, 0) : PF_Element{};
		const PF_Element output = cPF_Audio ? ElementOf(kAudioUnitScope_Output, 0) : PF_Element{};
		const PF_Pair* chosen = nullptr;
		for (const PF_Pair& pair : mPairs)
		{
			const PF_ElementLayout in = input.As(pair.input);
			const PF_ElementLayout out = output.As(pair.output);
			if (in.layout != pair.input || out.layout != pair.output)
				continue;
			// A pair of one layout is processed in place: a buffer is the same channel on both sides.
			if (pair.input != PF_LAYOUT_NONE && pair.input == pair.output && !in.Same(out))
				continue;
			mInputLayout = in;
			mOutputLayout = out;
			chosen = &pair;
			break;
		}
		mKeyLayout = PF_ElementLayout{};
		if (mSidechain)
		{
			const PF_Element key = ElementOf(kAudioUnitScope_Input, cPF_KeyElement);
			for (const uint32_t layout : mKeyLayouts)
			{
				mKeyLayout = key.As(layout);
				if (mKeyLayout.layout != PF_LAYOUT_NONE)
					break;
			}
		}
		// Each auxiliary element as its layout, which alone it takes, but for an input in mono or stereo where its layout is
		// the other, which the render makes its layout as it copies it, in plugframe's order.
		bool auxMatch = true;
		for (UInt32 index = 0; index < mAuxInputLayouts.size(); index++)
		{
			const uint32_t layout = mAuxInputLayouts[index];
			const PF_Element element = ElementOf(kAudioUnitScope_Input, AuxInputElement(index));
			mAuxInputOrders[index] = element.As(layout);
			if (mAuxInputOrders[index].layout == PF_LAYOUT_NONE && MonoOrStereo(layout, element.channels))
			{
				mAuxInputOrders[index].layout = layout;
				for (UInt32 channel = 0; channel < plugframe_layout_channels(layout); channel++)
					mAuxInputOrders[index].order[channel] = channel;
			}
			auxMatch = auxMatch && mAuxInputOrders[index].layout != PF_LAYOUT_NONE;
		}
		for (UInt32 index = 0; index < mAuxOutputLayouts.size(); index++)
		{
			mAuxOutputOrders[index] = ElementOf(kAudioUnitScope_Output, 1 + index).As(mAuxOutputLayouts[index]);
			auxMatch = auxMatch && mAuxOutputOrders[index].layout != PF_LAYOUT_NONE;
		}
		if (!(chosen || PerChannel(input, output)) || !auxMatch ||
		    (mSidechain && mKeyLayout.layout == PF_LAYOUT_NONE))
			return false;
		if (chosen)
		{
			if (!plugframe_prepare(mPlugin, SampleRate(), chosen->input, chosen->output, mKeyLayout.layout,
			                       this->GetMaxFramesPerSlice()))
				return false;
			mInputChannels = plugframe_layout_channels(chosen->input);
			mOutputChannels = plugframe_layout_channels(chosen->output);
		}
		else
		{
			if (!plugframe_prepare_per_channel(mPlugin, SampleRate(), input.channels, mKeyLayout.layout,
			                                   this->GetMaxFramesPerSlice()))
				return false;
			mInputLayout = PF_ElementLayout{};
			for (UInt32 channel = 0; channel < cPF_MaxChannels; channel++)
				mInputLayout.order[channel] = channel;
			mOutputLayout = mInputLayout;
			mInputChannels = input.channels;
			mOutputChannels = output.channels;
		}
		// An input of another layout than the output's is read apart from it, and has buffers of its own.
		mApart = chosen && chosen->input != chosen->output;
		if constexpr (cPF_Effect)
			this->SetProcessesInPlace(mInPlaceAsked && !mApart);
		const UInt32 keyChannels = plugframe_layout_channels(mKeyLayout.layout);
		mKeyLayoutChannels = keyChannels;
		for (UInt32 channel = 0; channel < keyChannels; channel++)
			mKeyCopy[channel].assign(this->GetMaxFramesPerSlice(), 0.0F);
		// The key's copies in plugframe's order.
		for (UInt32 channel = 0; channel < keyChannels; channel++)
			mKey[channel] = mKeyCopy[mKeyLayout.order[channel]].data();
		// Each auxiliary input's copies, and their pointers in plugframe's order.
		for (UInt32 index = 0; index < mAuxInputLayouts.size(); index++)
		{
			const UInt32 channels = plugframe_layout_channels(mAuxInputLayouts[index]);
			for (UInt32 channel = 0; channel < channels; channel++)
				mAuxCopies[index][channel].assign(this->GetMaxFramesPerSlice(), 0.0F);
			for (UInt32 channel = 0; channel < channels; channel++)
				mAuxInputs[index][channel] = mAuxCopies[index][mAuxInputOrders[index].order[channel]].data();
		}
		mPrepared = true;
		return true;
	}

	/// How the host set the element of scope.
	PF_Element ElementOf(AudioUnitScope scope, AudioUnitElement element)
	{
		PF_Element found;
		ausdk::AUIOElement& io = this->IOElement(scope, element);
		found.channels = io.GetStreamFormat().mChannelsPerFrame;
		if (io.ChannelLayout().IsValid())
		{
			// A channel layout of none of the element's layouts, which one that takes them by their descriptions has to
			// take, and which auval has it process in, tells no more than its channels.
			const std::vector<uint32_t> layouts = Layouts(scope, element);
			found.named = Labelled(io.ChannelLayout().Layout());
			found.labelled = std::find(layouts.begin(), layouts.end(), found.named.layout) != layouts.end();
		}
		return found;
	}

	/// Gives the element the parameters' values as plugframe holds them, after a state or a preset set them, telling the
	/// host's listeners of each when notify, and has the latency checked.
	void TakeValues(bool notify)
	{
		for (size_t index = 0; index < mParameters.size(); index++)
			TakeValue(index, notify);
		LatencyMayChange();
	}

	/// Gives the element the value of the parameter at index as plugframe holds it, where the host has it, telling the
	/// host's listeners of it when notify.
	void TakeValue(size_t index, bool notify)
	{
		if (!IsHosts(static_cast<uint32_t>(index)))
			return;
		const AudioUnitParameterID id = mParameters[index].first;
		this->Globals()->SetParameter(
			id, static_cast<AudioUnitParameterValue>(plugframe_parameter_value(mPlugin, static_cast<uint32_t>(index))));
		if (notify)
		{
			const AudioUnitParameter parameter{ this->GetComponentInstance(), id, kAudioUnitScope_Global, 0 };
			AUParameterListenerNotify(nullptr, nullptr, &parameter);
		}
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
			this->PropertyChanged(kAudioUnitProperty_Latency, kAudioUnitScope_Global, 0);
	}

	/// The latency the parameters give, made the processor's, holding the work lock; whether it changed. An AU host
	/// does not prepare the unit again for a new latency, as a VST3 host does: it reads the new latency and goes on
	/// rendering. So an initialized unit makes its processor again now, with the new latency, before the host reads it.
	bool UpdateLatency()
	{
		const std::lock_guard<std::recursive_mutex> work(mNotices->work);
		return mPrepared ? plugframe_restart_for_latency(mPlugin) : plugframe_update_latency(mPlugin);
	}

	struct Notices;
	/// On the main thread, at each tick of the timer: gives the element the values of the parameters mapped messages
	/// moved, and tells the host's listeners of each, as of an edit of the plugin's, while the unit lives.
	void TellMoved(const Notices& notices)
	{
		const uint32_t count = plugframe_au_take_moved(mPlugin, mMoved.data(), static_cast<uint32_t>(mMoved.size()));
		if (count == 0)
			return;
		// One may change the latency, which the tick then looks at.
		mLatencyChecked.store(false, std::memory_order_release);
		// A listener may dispose of the unit, and the numbers with it.
		const std::vector<uint32_t> moved(mMoved.begin(), mMoved.begin() + count);
		for (const uint32_t index : moved)
		{
			TakeValue(index, true);
			if (notices.owner != this)
				return;
		}
	}

	using PropertyListener = ausdk::AUBase::PropertyListener;
	using PropertyListeners = ausdk::AUBase::PropertyListeners;

	/// On the main thread, at each tick of the timer: tells the host the plugin's edits outside its editor, as the
	/// editor's are, without the work lock; then, unless a call that holds the work lock is under way, what the plugin
	/// told, and what changed off the main thread, the latency and the tail. The plugin's work and the copy of the
	/// listeners hold the work lock; the listeners are called without it, each only while it still listens, so that one
	/// may wait for a thread that calls the unit, but not for one that removes that listener. They are called without
	/// held either, the timer's lock, which the unit's destructor takes: a host may dispose of the unit on another thread
	/// while a listener waits for that thread. A listener may dispose of the unit, on the main thread or another, whose
	/// listener list AudioToolbox goes on reading: the calls stop there.
	void TellNotices(Notices& notices, std::unique_lock<std::recursive_mutex>& held)
	{
		plugframe_au_take_edits(mPlugin, this->GetComponentInstance(), &notices, &Notices::Alive);
		if (notices.owner != this)
			return;
		TellMoved(notices);
		if (notices.owner != this)
			return;
		plugframe_tell_deferred(mPlugin);
		struct Changed
		{
			AudioUnitPropertyID property;
			AudioUnitElement element = 0;
			AudioUnitScope scope = kAudioUnitScope_Global;
		};
		std::vector<Changed> changed;
		PropertyListeners listeners;
		{
			const std::unique_lock<std::recursive_mutex> work(notices.work, std::try_to_lock);
			if (!work.owns_lock())
				return;
			const uint32_t taken = plugframe_take_notices(mPlugin);
			const bool noted = !mLatencyChecked.exchange(true, std::memory_order_acq_rel);
			const bool setUp = notices.latencyToTell.exchange(false, std::memory_order_acq_rel);
			if ((((taken & PF_NOTICE_LATENCY) != 0 || noted) && UpdateLatency()) || setUp)
				changed.push_back({ kAudioUnitProperty_Latency });
			if (plugframe_update_tail(mPlugin))
				changed.push_back({ kAudioUnitProperty_TailTime });
			if ((taken & PF_NOTICE_STATE) != 0)
				mStateToTell = true;
			if (plugframe_au_take_learned(mPlugin))
			{
				changed.push_back({ kAudioUnitProperty_HotMapParameterMIDIMapping });
				changed.push_back({ kAudioUnitProperty_AllParameterMIDIMappings });
			}
			// A host reads the parameters' names again as either changes, which the v2 bridge takes as a new
			// parameter tree.
			if ((taken & PF_NOTICE_PARAMETER_NAMES) != 0)
			{
				changed.push_back({ kAudioUnitProperty_ParameterList });
				changed.push_back({ kAudioUnitProperty_ParameterInfo });
			}
			// The property's element is the parameter whose values' texts changed. The parameters' info does not tell
			// of them: the v2 bridge keeps its tree while the info reads the same.
			if ((taken & PF_NOTICE_PARAMETER_TEXTS) != 0)
				for (const auto& [id, flags] : mParameters)
					if ((flags & PF_PARAMETER_HIDDEN) == 0)
						changed.push_back({ kAudioUnitProperty_ParameterValueStrings, id });
			if ((taken & PF_NOTICE_AUX_NAMES) != 0)
			{
				for (UInt32 index = 0; index < mAuxInputLayouts.size(); index++)
					if (NameAux(true, index))
						changed.push_back(
							{ kAudioUnitProperty_ElementName, AuxInputElement(index), kAudioUnitScope_Input });
				for (UInt32 index = 0; index < mAuxOutputLayouts.size(); index++)
					if (NameAux(false, index))
						changed.push_back({ kAudioUnitProperty_ElementName, 1 + index, kAudioUnitScope_Output });
			}
			// Logic Pro hears of a changed state only as the present preset changing, and takes the values of a
			// gesture under way when it does as a preset's, recording none of them: the state waits for the
			// gestures to end.
			if (mStateToTell && !plugframe_au_gesture_open(mPlugin))
			{
				mStateToTell = false;
				changed.push_back({ kAudioUnitProperty_ClassInfo });
				changed.push_back({ kAudioUnitProperty_PresentPreset });
			}
			if (changed.empty())
				return;
			listeners = this->GetPropertyListeners();
		}
		const AudioComponentInstance unit = this->GetComponentInstance();
		for (const auto& [property, element, scope] : changed)
			for (const PropertyListener& listener : listeners)
			{
				if (listener.propertyID != property)
					continue;
				{
					const std::lock_guard<std::recursive_mutex> work(notices.work);
					if (!Listens(listener))
						continue;
					notices.call =
						typename Notices::Call{ true, listener.propertyID, listener.listenerProc, listener.listenerRefCon };
				}
				held.unlock();
				listener.listenerProc(listener.listenerRefCon, unit, property, scope, element);
				{
					const std::lock_guard<std::recursive_mutex> work(notices.work);
					notices.call = typename Notices::Call{};
				}
				notices.called.notify_all();
				held.lock();
				// The unit may be gone: compared, not used.
				if (notices.owner != this)
					return;
			}
	}

	/// Whether listener is still among the unit's listeners.
	bool Listens(const PropertyListener& listener)
	{
		const std::lock_guard<std::recursive_mutex> work(mNotices->work);
		const PropertyListeners& now = this->GetPropertyListeners();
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
		/// Told as the main thread found whether the plugin has an editor.
		std::condition_variable_any editorFound;
		PF_Unit* owner{ nullptr };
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

		static void FindEditor(Notices& notices)
		{
			{
				const std::lock_guard<std::recursive_mutex> held(notices.lock);
				if (notices.owner)
					notices.owner->FindEditor();
			}
			notices.editorFound.notify_all();
		}

		/// Whether the unit lives: its destructor clears the owner first. For the plugin's edits, told one by one.
		static bool Alive(void* context) noexcept { return static_cast<Notices*>(context)->owner != nullptr; }

		static void Tick(void* context) noexcept
		{
			auto& notices = *static_cast<Notices*>(context);
			// Kept through the tick, whatever the host does in its listeners.
			const std::shared_ptr<Notices> kept = notices.shared_from_this();
			std::unique_lock<std::recursive_mutex> held(notices.lock);
			if (notices.owner)
				notices.owner->TellNotices(notices, held);
			// The plugin's own call on this thread, whatever came of the notices; its host may dispose of the unit in
			// it.
			if (notices.owner)
				plugframe_au_call_main_thread(notices.owner->mPlugin, notices.owner->GetComponentInstance());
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

	/// Frees plugin on the main thread, where its editor and what the editor shares with it live: at once on it,
	/// otherwise as the main queue gets to it, after the work queued before it. The disposing thread does not wait for
	/// the free. A host whose main thread does not run the main queue keeps the instance until it does.
	static void FreeOnMain(PfPlugin* plugin)
	{
		if (pthread_main_np() != 0)
		{
			plugframe_free(plugin);
			return;
		}
		dispatch_async_f(dispatch_get_main_queue(), plugin,
		                 [](void* context) { plugframe_free(static_cast<PfPlugin*>(context)); });
	}

	/// Writes the ids of the parameters that change as the one at index does into ids, as many as capacity holds; how
	/// many there are.
	uint32_t Dependents(int index, uint32_t* ids, uint32_t capacity) const
	{
		return plugframe_parameter_dependents(mPlugin, static_cast<uint32_t>(index), ids, capacity);
	}

	/// Whether the plugin has an equalizer's curve, which the host reads as the unit's frequency response.
	bool HasFrequencyResponse() const
	{
		PfCurve curve{};
		return plugframe_curve(mPlugin, PF_CURVE_EQUALIZER, &curve);
	}

	/// Fills the magnitudes of the host's bins in outData, for the parameters as the element has them, which a block to
	/// come may take later. As with Apple's filters, no listener is told as the response changes: a view asks for it
	/// again as a parameter changes.
	OSStatus FrequencyResponse(AudioUnitElement element, void* outData)
	{
		if (!HasFrequencyResponse())
			return kAudioUnitErr_InvalidProperty;
		if (element != 0)
			return kAudioUnitErr_InvalidElement;
		for (uint32_t index = 0; index < mParameters.size(); index++)
			if (IsHosts(index))
				plugframe_set_curve_parameter(
					mPlugin, index,
					plugframe_parameter_to_normalized(mPlugin, index, this->Globals()->GetParameter(mParameters[index].first)));
		plugframe_set_curve_parameter(mPlugin, static_cast<uint32_t>(mParameters.size()),
		                              mBypassed.load(std::memory_order_relaxed) ? 1.0 : 0.0);
		PF_FrequencyResponse bins{};
		std::memcpy(bins.data(), outData, sizeof(bins));
		if (!plugframe_frequency_response(mPlugin, bins.data(), static_cast<uint32_t>(bins.size())))
			return kAudioUnitErr_InvalidProperty;
		std::memcpy(outData, bins.data(), sizeof(bins));
		return noErr;
	}

	/// The index of the host's parameter with id, in the global scope; -1 for none, as for a hidden one.
	int IndexOf(AudioUnitScope scope, AudioUnitParameterID id) const
	{
		if (scope != kAudioUnitScope_Global)
			return -1;
		for (size_t index = 0; index < mParameters.size(); index++)
			if (mParameters[index].first == id && (mParameters[index].second & PF_PARAMETER_HIDDEN) == 0)
				return static_cast<int>(index);
		return -1;
	}

	/// Whether hosts set the parameter at index, whose value the element then holds, as what the base saves and its hosts
	/// read: neither a read-only parameter nor a hidden one.
	bool IsHosts(uint32_t index) const AUSDK_RTSAFE
	{
		return (mParameters[index].second & (PF_PARAMETER_READ_ONLY | PF_PARAMETER_HIDDEN)) == 0;
	}

	/// Whether a ramp of the parameter with id passes through its values, in the global scope.
	bool Ramps(AudioUnitScope scope, AudioUnitParameterID id) const AUSDK_RTSAFE
	{
		const int index = IndexOf(scope, id);
		return index >= 0 && (mParameters[index].second & PF_PARAMETER_RAMPS) != 0;
	}

	/// Whether id is a hidden parameter's, in the global scope.
	bool IsHidden(AudioUnitScope scope, AudioUnitParameterID id) const AUSDK_RTSAFE
	{
		return scope == kAudioUnitScope_Global &&
		       std::any_of(mParameters.begin(), mParameters.end(), [id](const auto& parameter) {
				   return parameter.first == id && (parameter.second & PF_PARAMETER_HIDDEN) != 0;
			   });
	}

	/// Reads the number at key of classInfo as the base reads it, one that is no SInt32 as converted; false for none.
	static bool Number(CFDictionaryRef classInfo, CFStringRef key, SInt32& value)
	{
		const auto* const found = static_cast<CFNumberRef>(CFDictionaryGetValue(classInfo, key));
		if (!found || CFGetTypeID(found) != CFNumberGetTypeID())
			return false;
		CFNumberGetValue(found, kCFNumberSInt32Type, &value);
		return true;
	}

	/// Whether classInfo is of a unit of the subtype and manufacturer given, as the base checks it before it restores any
	/// of it: the global state, not a part's, saved in the base's version.
	static bool IsOf(CFDictionaryRef classInfo, OSType ofSubtype, OSType ofManufacturer)
	{
		SInt32 version = 0;
		SInt32 subtype = 0;
		SInt32 manufacturer = 0;
		return !CFDictionaryContainsKey(classInfo, CFSTR(kAUPresetPartKey)) &&
		       Number(classInfo, CFSTR(kAUPresetVersionKey), version) && version == cPF_ClassInfoVersion &&
		       Number(classInfo, CFSTR(kAUPresetSubtypeKey), subtype) && static_cast<UInt32>(subtype) == ofSubtype &&
		       Number(classInfo, CFSTR(kAUPresetManufacturerKey), manufacturer) &&
		       static_cast<UInt32>(manufacturer) == ofManufacturer;
	}

	/// Whether classInfo is this unit's.
	bool IsOwn(CFDictionaryRef classInfo) const
	{
		const AudioComponentDescription description = this->GetComponentDescription();
		return IsOf(classInfo, description.componentSubType, description.componentManufacturer);
	}

	/// Whether classInfo is that of an older unit whose place this one takes, of its type too where it gives one.
	static bool IsReplaced(CFDictionaryRef classInfo)
	{
		SInt32 type = 0;
		const bool typed = Number(classInfo, CFSTR(kAUPresetTypeKey), type);
		return std::any_of(std::begin(cPF_Replaced), std::end(cPF_Replaced), [&](const auto& replaced) {
			return replaced.format == kOtherPluginFormat_AU &&
			       IsOf(classInfo, replaced.plugin.mSubType, replaced.plugin.mManufacturer) &&
			       (!typed || static_cast<UInt32>(type) == replaced.plugin.mType);
		});
	}

	/// Gives classInfo this unit's type, subtype and manufacturer; whether each could be made.
	bool SetOwnIDs(CFMutableDictionaryRef classInfo) const
	{
		const AudioComponentDescription description = this->GetComponentDescription();
		const auto set = [classInfo](CFStringRef key, OSType id) {
			const auto value = static_cast<SInt32>(id);
			CFNumberRef const number = CFNumberCreate(nullptr, kCFNumberSInt32Type, &value);
			if (!number)
				return false;
			CFDictionarySetValue(classInfo, key, number);
			CFRelease(number);
			return true;
		};
		return set(CFSTR(kAUPresetTypeKey), description.componentType) &&
		       set(CFSTR(kAUPresetSubtypeKey), description.componentSubType) &&
		       set(CFSTR(kAUPresetManufacturerKey), description.componentManufacturer);
	}

	/// Offers the plugin the data of a class info without plugframe's state, one value at a time in the order of their
	/// keys, until it takes one: what that changed, PF_RESTORED_*. An older plugin's framework keeps its state under a key
	/// it chose, and a host that moves a VST2 plugin's settings to the unit does so in a class info of the unit's own.
	uint32_t Adopt(CFDictionaryRef classInfo, bool preset)
	{
		const auto count = static_cast<size_t>(CFDictionaryGetCount(classInfo));
		std::vector<const void*> keys(count);
		std::vector<const void*> values(count);
		CFDictionaryGetKeysAndValues(classInfo, keys.data(), values.data());
		std::vector<std::pair<CFStringRef, CFDataRef>> data;
		for (size_t index = 0; index < count; index++)
			if (keys[index] && CFGetTypeID(keys[index]) == CFStringGetTypeID() && values[index] &&
			    CFGetTypeID(values[index]) == CFDataGetTypeID())
				data.emplace_back(static_cast<CFStringRef>(keys[index]), static_cast<CFDataRef>(values[index]));
		std::sort(data.begin(), data.end(), [](const auto& first, const auto& second) {
			return CFStringCompare(first.first, second.first, 0) == kCFCompareLessThan;
		});
		for (const auto& [key, bytes] : data)
		{
			const uint32_t restored = plugframe_restore_known(mPlugin, CFDataGetBytePtr(bytes),
			                                                  static_cast<size_t>(CFDataGetLength(bytes)), preset);
			if (restored != PF_RESTORED_NOTHING)
				return restored;
		}
		return PF_RESTORED_NOTHING;
	}

	/// Fills in the unit's parameter and value for those translation gives of an older plugin's: an older unit's value is
	/// the parameter's plain one, a VST2 plugin's its normalized one. The bypass, which is no parameter of a unit's, is
	/// answered as an unknown parameter is.
	OSStatus Translate(AudioUnitParameterValueTranslation& translation) const
	{
		// The SDK hands a buffer shorter than the property over as zeros.
		if (translation.otherDesc.format == kOtherPluginFormat_Undefined)
			return kAudioUnitErr_InvalidPropertyValue;
		for (size_t index = 0; index < mReplacedParameters.size(); index++)
		{
			const PF_ReplacedParameter& parameter = cPF_ReplacedParameters[index];
			const AudioUnitOtherPluginDesc& plugin = cPF_Replaced[parameter.plugin];
			if (parameter.number != translation.otherParamID || plugin.format != translation.otherDesc.format ||
			    plugin.plugin.mType != translation.otherDesc.plugin.mType ||
			    plugin.plugin.mSubType != translation.otherDesc.plugin.mSubType ||
			    plugin.plugin.mManufacturer != translation.otherDesc.plugin.mManufacturer)
				continue;
			const uint32_t own = mReplacedParameters[index];
			if (own >= mParameters.size() || !IsHosts(own))
				return kAudioUnitErr_InvalidParameter;
			if (std::isnan(translation.otherValue))
				return kAudioUnitErr_InvalidParameterValue;
			const PfParameterInfo info = plugframe_parameter_info(mPlugin, own);
			double value = translation.otherValue;
			if (plugin.format == kOtherPluginFormat_kVST)
				value = plugframe_parameter_to_plain(mPlugin, own, std::clamp(value, 0.0, 1.0));
			translation.auParamID = info.id;
			translation.auValue = static_cast<AudioUnitParameterValue>(std::clamp(value, info.min, info.max));
			return noErr;
		}
		return kAudioUnitErr_InvalidParameter;
	}

	/// Whether the plugin has an editor, for the view property. The plugin is asked on the main thread alone, as its
	/// editor is made there. A host that asks first on another thread, as Logic Pro's hosting process does, waits for
	/// the main thread's answer: Logic goes on waiting for the view of a unit that says it has one and gives none. A
	/// host whose main thread waits for the asking one meanwhile is told after cPF_EditorWait that there is one, and a
	/// plugin without one leaves the view it opens empty.
	bool HasEditor()
	{
		if (pthread_main_np() != 0)
			FindEditor();
		else if (mHasEditor.load(std::memory_order_relaxed) == cPF_Unknown)
		{
			OnMain(mNotices, &Notices::FindEditor);
			std::unique_lock<std::recursive_mutex> held(mNotices->lock);
			if (!mNotices->editorFound.wait_for(held, cPF_EditorWait, [this] {
				    return mHasEditor.load(std::memory_order_relaxed) != cPF_Unknown;
			    }))
				mHasEditor.store(cPF_Yes, std::memory_order_relaxed);
		}
		return mHasEditor.load(std::memory_order_relaxed) != cPF_No;
	}

	/// Asks the plugin whether it has an editor; on the main thread.
	void FindEditor()
	{
		mHasEditor.store(plugframe_has_editor(mPlugin) ? cPF_Yes : cPF_No, std::memory_order_relaxed);
	}

	/// 2^32 and 2^63, the first floats past the range of uint32_t and int64_t, which a cast to them takes only below.
	static constexpr float kUInt32Past = 4294967296.0F;
	static constexpr Float64 kInt64Past = 9223372036854775808.0;

	/// What the host callbacks say about the block being rendered: tempo and musical position, the bar and time
	/// signature, and the transport. A host without a callback, or one whose callback fails, leaves its part unsaid: a
	/// stopped transport with no position.
	PfTransport Transport()
	{
		PfTransport transport{};
		const HostCallbackInfo& callbacks = this->GetHostCallbackInfo();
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
				// A float past an integer's range, or not finite, has no value as one: the cast would be undefined.
				if (std::isfinite(numerator) && numerator >= 1.0F && numerator < kUInt32Past && denominator > 0)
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
		transport.has_position = std::isfinite(sample) && sample >= -kInt64Past && sample < kInt64Past;
		if (transport.has_position)
			transport.position = static_cast<int64_t>(sample);
		if (cycling)
		{
			transport.has_loop_range = true;
			transport.loop_start = cycleStart;
			transport.loop_end = cycleEnd;
		}
		return transport;
	}

	/// The key's layout, and its channels.
	PF_ElementLayout mKeyLayout;
	UInt32 mKeyLayoutChannels{ 0 };
	/// The key as the host gave it in this render, in its element's order, held in buffers of the slice's most frames.
	std::array<std::vector<float>, cPF_MaxChannels> mKeyCopy;
	/// Logic Pro feeds the key's element the main input, as the last block that sounded had it; so from the start, as its
	/// Side Chain menu has None then.
	bool mInputIsKey{ true };
	/// The key the render pulled, for the block it processes: its channels in plugframe's order, none where the host
	/// feeds no key.
	std::array<const float*, cPF_MaxChannels> mKey{};
	UInt32 mKeyChannels{ 0 };
	/// Each auxiliary element as its layout, its channels' order.
	std::array<PF_ElementLayout, cPF_MaxAux> mAuxInputOrders{};
	std::array<PF_ElementLayout, cPF_MaxAux> mAuxOutputOrders{};
	/// Each auxiliary input as the host gave it in this render, in its element's order, held in buffers of the slice's
	/// most frames, and pointers to them in plugframe's order.
	std::array<std::array<std::vector<float>, cPF_MaxChannels>, cPF_MaxAux> mAuxCopies;
	std::array<std::array<const float*, cPF_MaxChannels>, cPF_MaxAux> mAuxInputs{};
	/// The auxiliary inputs the render pulled, for the block it processes: none for one the host feeds nothing.
	std::array<const float* const*, cPF_MaxAux> mAuxInputsGiven{};
	/// Each auxiliary output's channels, in plugframe's order, for the block the render processes.
	std::array<std::array<float*, cPF_MaxChannels>, cPF_MaxAux> mAuxOutputs{};
	/// Each output element the render under way prepared buffers for, the main one first.
	std::array<bool, 1 + cPF_MaxAux> mRendered{};
	/// Each parameter's id and flags (PF_PARAMETER_*), by index.
	std::vector<std::pair<AudioUnitParameterID, uint32_t>> mParameters;
	/// On the main thread: the parameters mapped messages moved, as a tick of the timer takes them.
	std::vector<uint32_t> mMoved;
	/// The plugin's parameter each of cPF_ReplacedParameters becomes, by index: the parameter count for the bypass, and
	/// UINT32_MAX for one the plugin does not have.
	std::vector<uint32_t> mReplacedParameters;
	/// The factory presets, by index, with their names.
	std::vector<AUPreset> mPresets;
	/// The host renders offline.
	bool mOffline{ false };
	/// The unit took back the class info of a document the host last set, so that one set outside a document is a
	/// preset's: Logic Pro sets a project's as a document's, and a .pst's outside one. Before that it is a project's, as
	/// Logic sets a new insert's outside a document alone where it pastes a channel strip or opens one saved as the
	/// default, a copy that is to keep everything; a preset taken as a project's only brings more than it should. Hence
	/// by instance, not by process. After a document's the unit refused it is a project's too, as the host may give the
	/// same one again so.
	bool mTookDocument{ false };
	/// The host bypasses the unit.
	std::atomic<bool> mBypassed{ false };
	/// The host is Logic Pro.
	std::atomic<bool> mInLogic{ false };
	/// How many MIDI outputs the unit has, and whether it has any: the plugin sends notes and MIDI.
	UInt32 mMIDIOutputCount{ 0 };
	bool mSendsMIDI{ false };
	/// The output whose events the render is giving the host.
	UInt32 mGivenOutput{ 0 };
	/// The unit takes notes and MIDI, which its plugin gets.
	bool mTakesMIDI{ false };
	/// How long `HasEditor` waits for the main thread: far past the answer in Logic Pro's hosting process, which takes
	/// less than a millisecond, and short enough for a host whose main thread waits meanwhile.
	static constexpr std::chrono::seconds cPF_EditorWait{ 1 };
	/// What `HasEditor` answers: cPF_Yes, cPF_No, or cPF_Unknown before the plugin was asked.
	static constexpr int cPF_Unknown = -1;
	static constexpr int cPF_No = 0;
	static constexpr int cPF_Yes = 1;
	std::atomic<int> mHasEditor{ cPF_Unknown };
	/// The callback the host takes the MIDI output by, with what it is called with, the last the host set; none until it
	/// sets one. Each it set stays until the unit ends.
	std::atomic<const PF_MIDIOutput*> mMIDIOutput{ nullptr };
	std::vector<std::unique_ptr<const PF_MIDIOutput>> mMIDIOutputs;
	/// The event list block the host takes the MIDI output by, kept as the callback is.
	std::atomic<const PF_MIDIListOutput*> mMIDIListOutput{ nullptr };
	std::vector<std::unique_ptr<const PF_MIDIListOutput>> mMIDIListOutputs;
	/// The event list the render is making for the host.
	struct MIDIEventList mEventList{};
	/// The MIDI protocol the host takes event lists in, which it sets only while the unit is not initialized.
	SInt32 mHostProtocol{ kMIDIProtocol_1_0 };
	/// Processing is set up in a pair of two layouts, and whether the host lets a pair of one be processed in place.
	bool mApart{ false };
	bool mInPlaceAsked{ true };
	/// The render under way processed its block.
	bool mProcessed{ false };
	/// Whether the processor could not process a block of the render under way.
	bool mFailed{ false };
	/// The packets the render sends the host, made before rendering, and the last packet in them.
	std::vector<UInt32> mPackets;
	MIDIPacket* mPacket{ nullptr };
	/// The time stamp of the render under way.
	AudioTimeStamp mTimeStamp{};
	/// Cleared where a parameter that changes the latency was set off the main thread, for the timer to check it.
	std::atomic<bool> mLatencyChecked{ true };
	/// The plugin told of a changed state that the host is yet to be told of; under the work lock.
	bool mStateToTell{ false };
	/// Processing is set up, from a set-up the plugin took to the cleanup; under the work lock.
	bool mPrepared{ false };
	std::shared_ptr<Notices> mNotices{ std::make_shared<Notices>() };
};

/// An effect, on the SDK's effect base or MIDI effect base, which pulls the input and processes it into the output: in
/// place for a pair of one layout, and apart for a pair of two.
template <class Base>
class PF_Effect : public PF_Unit<Base>
{
public:
	explicit PF_Effect(AudioComponentInstance unit)
		: PF_Unit<Base>(unit, true)
	{
	}

	OSStatus Render(AudioUnitRenderActionFlags& ioActionFlags, const AudioTimeStamp& inTimeStamp,
	                UInt32 nFrames) AUSDK_RTSAFE override
	{
		this->BeginRender(inTimeStamp, nFrames);
		return this->EndRender(Base::Render(ioActionFlags, inTimeStamp, nFrames));
	}

	/// The base pulls the input with the render's flags, so a silent input sets the output's silence flag, and while it
	/// is set the base zeroes an output processed apart from its input, and the host takes the output for silence.
	/// plugframe never says its output is silence: a plugin's tail and latency sound on after its input ends.
	OSStatus ProcessBufferLists(AudioUnitRenderActionFlags& ioActionFlags, const AudioBufferList& inBuffer,
	                            AudioBufferList& outBuffer, UInt32 inFramesToProcess) AUSDK_RTSAFE override
	{
		const UInt32 inputChannels = this->mInputChannels;
		const UInt32 outputChannels = this->mOutputChannels;
		if (inBuffer.mNumberBuffers != inputChannels || outBuffer.mNumberBuffers != outputChannels)
			return kAudioUnitErr_FormatNotSupported;
		ioActionFlags &= ~kAudioUnitRenderAction_OutputIsSilence;
		// In plugframe's order: the element's channel each of the layout's is.
		std::array<const float*, cPF_MaxChannels> inputs{};
		std::array<float*, cPF_MaxChannels> outputs{};
		for (UInt32 channel = 0; channel < inputChannels; channel++)
			inputs[channel] = static_cast<const float*>(inBuffer.mBuffers[this->mInputLayout.order[channel]].mData);
		for (UInt32 channel = 0; channel < outputChannels; channel++)
			outputs[channel] = static_cast<float*>(outBuffer.mBuffers[this->mOutputLayout.order[channel]].mData);
		// Before the output, which may be in the input's buffers, is written.
		this->DropInputAsKey(inBuffer, inFramesToProcess);
		this->Process(inputs.data(), inputChannels, outputs.data(), outputChannels, inFramesToProcess);
		return noErr;
	}

protected:
	/// plugframe bypasses itself, keeping the latency.
	bool ShouldBypassEffect() AUSDK_RTSAFE override { return false; }
};

/// An instrument or a MIDI effect, on the SDK's music device base, or a generator, on its plain base, which renders its
/// output without an input: an instrument's and a generator's audio, a MIDI effect's silence.
template <class Base>
class PF_Device : public PF_Unit<Base>
{
public:
	explicit PF_Device(AudioComponentInstance unit)
		: PF_Unit<Base>(unit, (plugframe_sidechain() ? 1U : 0U) + plugframe_aux_buses(true, nullptr, 0),
		                1U + plugframe_aux_buses(false, nullptr, 0))
	{
	}

	OSStatus Render(AudioUnitRenderActionFlags& ioActionFlags, const AudioTimeStamp& inTimeStamp,
	                UInt32 nFrames) AUSDK_RTSAFE override
	{
		this->BeginRender(inTimeStamp, nFrames);
		return this->EndRender(RenderOutput(ioActionFlags, nFrames));
	}

private:
	OSStatus RenderOutput(AudioUnitRenderActionFlags& ioActionFlags, UInt32 nFrames) AUSDK_RTSAFE
	{
		AudioBufferList& buffers = AUSDK_UnwrapOrReturnError(this->Output(0).GetBufferListOrError());
		if constexpr (!cPF_Audio)
		{
			Silence(buffers);
			ioActionFlags |= kAudioUnitRenderAction_OutputIsSilence;
			this->Process(nullptr, 0, nullptr, 0, nFrames);
			return noErr;
		}
		const UInt32 channels = this->mOutputChannels;
		if (buffers.mNumberBuffers != channels)
			return kAudioUnitErr_FormatNotSupported;
		std::array<float*, cPF_MaxChannels> outputs{};
		for (UInt32 channel = 0; channel < channels; channel++)
			outputs[channel] = static_cast<float*>(buffers.mBuffers[this->mOutputLayout.order[channel]].mData);
		this->Process(nullptr, 0, outputs.data(), channels, nFrames);
		return noErr;
	}
};

/// A unit that takes notes and MIDI, on a base with the SDK's MIDI dispatch: each channel message goes to the plugin at
/// its offset in the next render, and each system exclusive message at its start. Other system messages are not the
/// plugin's.
template <class Unit>
class PF_MIDIInput : public Unit
{
public:
	using Unit::Unit;

	/// A note the host starts through the music device call, on the channel of its group, which gets an id of its own; a
	/// note that was not taken leaves the host's id as it is.
	OSStatus StartNote(MusicDeviceInstrumentID /*inInstrument*/, MusicDeviceGroupID inGroupID,
	                   NoteInstanceID* outNoteInstanceID, UInt32 inOffsetSampleFrame,
	                   const MusicDeviceNoteParams& inParams) AUSDK_RTSAFE override
	{
		if (!this->IsInitialized())
			return kAudioUnitErr_Uninitialized;
		const uint32_t id =
			plugframe_start_note(this->mPlugin, inOffsetSampleFrame, inGroupID, inParams.mPitch, inParams.mVelocity);
		if (id == 0)
			return kAudioUnitErr_CannotDoInCurrentContext;
		if (outNoteInstanceID)
			*outNoteInstanceID = id;
		return noErr;
	}

	/// The note StartNote gave the id of ends, on the channel it started on, whatever group the host names.
	OSStatus StopNote(MusicDeviceGroupID /*inGroupID*/, NoteInstanceID inNoteInstanceID,
	                  UInt32 inOffsetSampleFrame) AUSDK_RTSAFE override
	{
		if (!this->IsInitialized())
			return kAudioUnitErr_Uninitialized;
		switch (plugframe_stop_note(this->mPlugin, inOffsetSampleFrame, inNoteInstanceID))
		{
			case PF_NOTE_STOPPED: return noErr;
			case PF_NOTE_UNKNOWN: return kAudioUnitErr_InvalidParameterValue;
			default: return kAudioUnitErr_CannotDoInCurrentContext;
		}
	}

	/// The host's Universal MIDI Packets, those of each packet of the list at its time stamp from the offset.
	OSStatus MIDIEventList(UInt32 inOffsetSampleFrame, const struct MIDIEventList* eventList) AUSDK_RTSAFE override
	{
		if (!this->IsInitialized())
			return kAudioUnitErr_Uninitialized;
		const MIDIEventPacket* packet = &eventList->packet[0];
		for (UInt32 index = 0; index < eventList->numPackets; index++)
		{
			const UInt64 offset = std::min<UInt64>(inOffsetSampleFrame + packet->timeStamp, UINT32_MAX);
			plugframe_push_packets(this->mPlugin, static_cast<uint32_t>(offset), packet->words, packet->wordCount);
			packet = MIDIEventPacketNext(packet);
		}
		return noErr;
	}

protected:
	OSStatus HandleMIDIEvent(UInt8 inStatus, UInt8 inChannel, UInt8 inData1, UInt8 inData2,
	                         UInt32 inStartFrame) AUSDK_RTSAFE override
	{
		if (!this->IsInitialized())
			return kAudioUnitErr_Uninitialized;
		if (inStatus < 0x80U || inStatus >= 0xF0U)
			return noErr;
		const std::array<uint8_t, 3> bytes{ static_cast<uint8_t>(inStatus | (inChannel & 0x0FU)),
			                                static_cast<uint8_t>(inData1 & 0x7FU), static_cast<uint8_t>(inData2 & 0x7FU) };
		// A program change and a channel pressure have one data byte.
		const size_t length = inStatus == 0xC0U || inStatus == 0xD0U ? 2 : 3;
		plugframe_push_midi(this->mPlugin, inStartFrame, bytes.data(), length);
		return noErr;
	}

	OSStatus HandleSysEx(const UInt8* inData, UInt32 inLength) AUSDK_RTSAFE override
	{
		if (inData && inLength > 0)
			plugframe_push_midi(this->mPlugin, 0, inData, inLength);
		return noErr;
	}
};

/// The unit of the kind the bundle is built as.
using PF_Kind = std::conditional_t<
	cPF_UnitKind == PF_KIND_EFFECT, PF_Effect<ausdk::AUEffectBase>,
	std::conditional_t<
		cPF_UnitKind == PF_KIND_GENERATOR, PF_Device<ausdk::AUBase>,
		std::conditional_t<cPF_UnitKind == PF_KIND_MIDI_CONTROLLED_EFFECT, PF_MIDIInput<PF_Effect<ausdk::AUMIDIEffectBase>>,
	                       PF_MIDIInput<PF_Device<ausdk::MusicDeviceBase>>>>>;

/// The class the factory the registry names makes.
class PF_AU final : public PF_Kind
{
public:
	using PF_Kind::PF_Kind;
};

/// The factory for the kind's calls: an instrument's take the music device calls, and the other kinds that take MIDI
/// the MIDI calls.
template <class Implementor>
using PF_Factory = ausdk::APFactory<
	std::conditional_t<
		!cPF_UnitTakesMIDI, ausdk::AUBaseLookup,
		std::conditional_t<cPF_UnitKind == PF_KIND_INSTRUMENT, ausdk::AUMusicLookup, ausdk::AUMIDILookup>>,
	Implementor>;

AUSDK_END_NO_RT_WARNINGS

AUSDK_COMPONENT_ENTRY(PF_Factory, PF_AU)
