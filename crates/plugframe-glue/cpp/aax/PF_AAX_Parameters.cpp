#include "PF_AAX_Parameters.h"

#include <algorithm>
#include <array>
#include <cassert>
#include <cmath>
#include <cstring>
#include <optional>
#include <thread>
#include <utility>

#include "AAX_CBinaryDisplayDelegate.h"
#include "AAX_CBinaryTaperDelegate.h"
#include "AAX_CLinearTaperDelegate.h"
#include "AAX_CParameter.h"
#include "AAX_IDisplayDelegate.h"
#include "AAX_ITaperDelegate.h"
#include "AAX_ITransport.h"
#include "AAX_TransportTypes.h"
#include "AAX_UtilsNative.h"
#include "AAX_CString.h"
#include "AAX_IMIDINode.h"
#include "PF_AAX_Layouts.h"
#include "PF_AAX_Config.h"
#include "PF_AAX_Ids.h"

namespace
{

/// The most frames a block is taken to have; longer ones are processed in parts.
constexpr uint32_t cPF_MaxFrames = 4096;
/// The maximum number of positions AAX accepts for a parameter on a control surface.
constexpr uint64_t cPF_MostSurfaceSteps = 2048;
/// The longest system exclusive message the host's MIDI gives the plugin, as a block holds at most.
constexpr size_t cPF_MaxSysEx = 65536;
/// The bytes of a MIDI packet.
constexpr size_t cPF_PacketBytes = 4;
/// The ticks Pro Tools counts a quarter note in, for positions and for the ticks within a beat alike; the 960 it
/// displays are a thousand of them each.
constexpr double cPF_TicksPerQuarter = 960000.0;

/// AAX divides by the number of positions minus one. The surface reports the intervals between them.
constexpr uint32_t SurfacePositions(uint32_t intervals)
{
	return static_cast<uint32_t>(std::min<uint64_t>(uint64_t{ intervals } + 1, cPF_MostSurfaceSteps));
}

static_assert(SurfacePositions(1) == 2);
static_assert(SurfacePositions(180) == 181);
static_assert(SurfacePositions(2048) == 2048);

/// Writes the timecode Pro Tools gives as frameRate and start, the session start in frames from 00:00:00:00, into
/// transport; leaves it without timecode for an undeclared rate or one this does not know.
void SetTimecode(PfTransport& transport, AAX_EFrameRate frameRate, int64_t start)
{
	uint32_t frames = 0;
	bool pulledDown = false;
	bool drop = false;
	switch (frameRate)
	{
		case AAX_eFrameRate_24Frame: frames = 24; break;
		case AAX_eFrameRate_25Frame: frames = 25; break;
		case AAX_eFrameRate_2997NonDrop: frames = 30; pulledDown = true; break;
		case AAX_eFrameRate_2997DropFrame: frames = 30; pulledDown = true; drop = true; break;
		case AAX_eFrameRate_30NonDrop: frames = 30; break;
		case AAX_eFrameRate_30DropFrame: frames = 30; drop = true; break;
		case AAX_eFrameRate_23976: frames = 24; pulledDown = true; break;
		case AAX_eFrameRate_47952: frames = 48; pulledDown = true; break;
		case AAX_eFrameRate_48Frame: frames = 48; break;
		case AAX_eFrameRate_50Frame: frames = 50; break;
		case AAX_eFrameRate_5994NonDrop: frames = 60; pulledDown = true; break;
		case AAX_eFrameRate_5994DropFrame: frames = 60; pulledDown = true; drop = true; break;
		case AAX_eFrameRate_60NonDrop: frames = 60; break;
		case AAX_eFrameRate_60DropFrame: frames = 60; drop = true; break;
		case AAX_eFrameRate_100Frame: frames = 100; break;
		case AAX_eFrameRate_11988NonDrop: frames = 120; pulledDown = true; break;
		case AAX_eFrameRate_11988DropFrame: frames = 120; pulledDown = true; drop = true; break;
		case AAX_eFrameRate_120NonDrop: frames = 120; break;
		case AAX_eFrameRate_120DropFrame: frames = 120; drop = true; break;
		default: return;
	}
	transport.timecode_frames = frames;
	transport.timecode_start = start;
	transport.timecode_pulled_down = pulledDown;
	transport.timecode_drop = drop;
}

/// Writes the film count Pro Tools gives as rate and start, the count at timeline position 0 in frames, into transport;
/// leaves it without one for a rate this does not know.
void SetFeetFrames(PfTransport& transport, AAX_EFeetFramesRate rate, int64_t start)
{
	switch (rate)
	{
		case AAX_eFeetFramesRate_23976:
			transport.feet_frames = 24;
			transport.feet_frames_pulled_down = true;
			break;
		case AAX_eFeetFramesRate_24: transport.feet_frames = 24; break;
		case AAX_eFeetFramesRate_25: transport.feet_frames = 25; break;
		default: return;
	}
	transport.feet_frames_start = start;
}

/// The byte of PfTransport for an answer the host gives.
constexpr uint8_t Said(bool yes)
{
	return yes ? 2 : 1;
}

/// Writes the meter and, during playback, the musical position, the bar's start and its number into transport: like the
/// sample position, Pro Tools answers 0 for the tick position while stopped.
void SetMusicalTime(PfTransport& transport, const AAX_ITransport& host)
{
	int64_t ticks = 0;
	if (transport.has_position && host.GetCurrentTickPosition(&ticks) == AAX_SUCCESS)
	{
		transport.has_beats = true;
		transport.beats = static_cast<double>(ticks) / cPF_TicksPerQuarter;
	}
	int32_t numerator = 0;
	int32_t denominator = 0;
	if (host.GetCurrentMeter(&numerator, &denominator) != AAX_SUCCESS || numerator <= 0 || denominator <= 0)
		return;
	transport.time_signature_numerator = static_cast<uint32_t>(numerator);
	transport.time_signature_denominator = static_cast<uint32_t>(denominator);
	// The bar from the bar and beat at the block's first sample: its beats are the meter's note value, its ticks count
	// within the beat, at the tick position's resolution, not the 960 a quarter note Pro Tools displays.
	int32_t bar = 0;
	int32_t beat = 0;
	int64_t beatTicks = 0;
	if (transport.has_beats &&
	    host.GetBarBeatPosition(&bar, &beat, &beatTicks, transport.position) == AAX_SUCCESS && beat >= 1)
	{
		const double intoBar = (beat - 1) * 4.0 / denominator + static_cast<double>(beatTicks) / cPF_TicksPerQuarter;
		transport.has_bar_start = true;
		transport.bar_start = transport.beats - intoBar;
		transport.has_bar_number = true;
		transport.bar_number = bar;
	}
}

/// A parameter's value as the Rust side writes and reads it, as a T of the host's.
template <typename T>
class PF_DisplayDelegate : public AAX_IDisplayDelegate<T>
{
public:
	PF_DisplayDelegate(const PfPlugin* plugin, uint32_t index)
		: mPlugin(plugin)
		, mIndex(index)
	{
	}

	AAX_IDisplayDelegate<T>* Clone() const AAX_OVERRIDE { return new PF_DisplayDelegate(*this); }

	bool ValueToString(T value, AAX_CString* valueString) const AAX_OVERRIDE
	{
		std::array<char, cPF_TextBytes> text{};
		if (!plugframe_parameter_text_with_unit(mPlugin, mIndex, static_cast<double>(value), text.data(), text.size()))
			return false;
		*valueString = AAX_CString(text.data());
		return true;
	}

	bool ValueToString(T value, int32_t maxNumChars, AAX_CString* valueString) const AAX_OVERRIDE
	{
		if (!ValueToString(value, valueString))
			return false;
		if (maxNumChars > 0 && valueString->Length() > static_cast<uint32_t>(maxNumChars))
			valueString->Erase(static_cast<uint32_t>(maxNumChars), valueString->Length() - maxNumChars);
		return true;
	}

	bool StringToValue(const AAX_CString& valueString, T* value) const AAX_OVERRIDE
	{
		double plain = 0;
		if (!plugframe_parameter_parse(mPlugin, mIndex, valueString.CString(), &plain))
			return false;
		*value = static_cast<T>(plain);
		return true;
	}

private:
	const PfPlugin* mPlugin;
	uint32_t mIndex;
};

/// A parameter's taper as the Rust side maps it, as a T of the host's: linear, logarithmic or skewed, and reversed,
/// alike.
template <typename T>
class PF_TaperDelegate : public AAX_ITaperDelegate<T>
{
public:
	PF_TaperDelegate(const PfPlugin* plugin, uint32_t index, T min, T max)
		: mPlugin(plugin)
		, mIndex(index)
		, mMin(min)
		, mMax(max)
	{
	}

	AAX_ITaperDelegate<T>* Clone() const AAX_OVERRIDE { return new PF_TaperDelegate(*this); }
	T GetMinimumValue() const AAX_OVERRIDE { return mMin; }
	T GetMaximumValue() const AAX_OVERRIDE { return mMax; }

	T ConstrainRealValue(T value) const AAX_OVERRIDE { return NormalizedToReal(RealToNormalized(value)); }

	T NormalizedToReal(double normalized) const AAX_OVERRIDE
	{
		return static_cast<T>(plugframe_parameter_to_plain(mPlugin, mIndex, normalized));
	}

	double RealToNormalized(T value) const AAX_OVERRIDE
	{
		return plugframe_parameter_to_normalized(mPlugin, mIndex, static_cast<double>(value));
	}

private:
	const PfPlugin* mPlugin;
	uint32_t mIndex;
	T mMin;
	T mMax;
};

/// How the lights around a control surface's knob show a parameter whose ring is one of PF_RING_*.
AAX_EParameterOrientation Orientation(uint32_t ring)
{
	switch (ring)
	{
		case PF_RING_BOOST_CUT:
			return AAX_eParameterOrientation_RotaryBoostCutMode;
		case PF_RING_WRAP:
			return AAX_eParameterOrientation_RotaryWrapMode;
		case PF_RING_SPREAD:
			return AAX_eParameterOrientation_RotarySpreadMode;
		default:
			return AAX_eParameterOrientation_Default;
	}
}

/// The host's parameter for the plugin's parameter at index, which the host calls id.
AAX_IParameter* MakeParameter(const PfPlugin* plugin, uint32_t index, AAX_CParamID id)
{
	const PfParameterInfo info = plugframe_parameter_info(plugin, index);
	std::array<char, cPF_TextBytes> name{};
	plugframe_parameter_label(plugin, index, PF_LABEL_NAME, name.data(), name.size());
	AAX_IParameter* parameter = nullptr;
	if (info.toggle)
	{
		// The SDK's binary taper switches on for any positive value. Use the processor's
		// threshold for host values between the two steps, just as for continuous controls.
		parameter = new AAX_CParameter<bool>(id, AAX_CString(name.data()), info.default_value >= 0.5,
		                                     PF_TaperDelegate<bool>(plugin, index, false, true),
		                                     PF_DisplayDelegate<bool>(plugin, index), info.automatable);
		parameter->SetNumberOfSteps(2);
		parameter->SetType(AAX_eParameterType_Discrete);
	}
	else if (info.steps > 0)
	{
		const auto min = static_cast<int32_t>(info.min);
		const auto max = static_cast<int32_t>(info.max);
		const auto make = [&](const auto& taper) {
			return new AAX_CParameter<int32_t>(id, AAX_CString(name.data()), static_cast<int32_t>(info.default_value),
			                                   taper, PF_DisplayDelegate<int32_t>(plugin, index), info.automatable);
		};
		// The SDK's own taper of whole steps has no direction but up.
		parameter = (info.flags & PF_PARAMETER_REVERSED) != 0 ? make(PF_TaperDelegate<int32_t>(plugin, index, min, max))
		                                                      : make(AAX_CLinearTaperDelegate<int32_t, 1>(min, max));
		// A stepped parameter of more steps keeps its whole values; a control surface's step moves over more than one.
		parameter->SetNumberOfSteps(SurfacePositions(info.surface_steps));
		parameter->SetType(AAX_eParameterType_Discrete);
	}
	else
	{
		parameter = new AAX_CParameter<float>(
			id, AAX_CString(name.data()), static_cast<float>(info.default_value),
			PF_TaperDelegate<float>(plugin, index, static_cast<float>(info.min), static_cast<float>(info.max)),
			PF_DisplayDelegate<float>(plugin, index), info.automatable);
		parameter->SetNumberOfSteps(SurfacePositions(info.surface_steps));
		parameter->SetType(AAX_eParameterType_Continuous);
	}
	parameter->SetOrientation(Orientation(info.ring));
	// Control surfaces show the short name where the name does not fit.
	std::array<char, cPF_TextBytes> shortName{};
	if (plugframe_parameter_label(plugin, index, PF_LABEL_SHORT_NAME, shortName.data(), shortName.size()) &&
	    std::strcmp(shortName.data(), name.data()) != 0)
		parameter->AddShortenedName(AAX_CString(shortName.data()));
	return parameter;
}

/// The plugin's parameter at index's name and short name as its host's parameter has them: the short name empty where
/// it is the name, or does not fit.
PF_AAX_Parameters::Names NamesOf(const PfPlugin* plugin, uint32_t index)
{
	std::array<char, cPF_TextBytes> name{};
	std::array<char, cPF_TextBytes> shortName{};
	plugframe_parameter_label(plugin, index, PF_LABEL_NAME, name.data(), name.size());
	const bool shortened =
		plugframe_parameter_label(plugin, index, PF_LABEL_SHORT_NAME, shortName.data(), shortName.size()) &&
		std::strcmp(shortName.data(), name.data()) != 0;
	return { name.data(), shortened ? shortName.data() : "" };
}

/// The plain value of a host's parameter, or of a change of one: MakeParameter uses plain floats for continuous
/// controls, integers for steps and bools for switches.
template <typename Value>
std::optional<double> PlainOf(const Value& value)
{
	float continuous = 0;
	int32_t step = 0;
	bool toggle = false;
	if (value.GetValueAsFloat(&continuous))
		return continuous;
	if (value.GetValueAsInt32(&step))
		return step;
	if (value.GetValueAsBool(&toggle))
		return toggle ? 1.0 : 0.0;
	return std::nullopt;
}

/// Names the host's parameter names: its short name first, so that Pro Tools, which the new name is told through the
/// parameter's automation delegate, reads both.
void Rename(AAX_IParameter& parameter, const PF_AAX_Parameters::Names& names)
{
	parameter.ClearShortenedNames();
	if (!names.second.empty())
		parameter.AddShortenedName(AAX_CString(names.second.c_str()));
	parameter.SetName(AAX_CString(names.first.c_str()));
}

/// Whether this is the thread the first data model's timer was made on, taken for the host's main thread, where the
/// timers fire: the SDK does not say which thread makes and destroys a data model, which Pro Tools does on its main
/// thread.
bool OnTimerThread()
{
	static const std::thread::id timerThread = std::this_thread::get_id();
	return std::this_thread::get_id() == timerThread;
}

/// The host's master bypass, which it automates where automatable.
AAX_IParameter* MakeBypass(bool automatable)
{
	AAX_IParameter* const bypass = new AAX_CParameter<bool>(
		cDefaultMasterBypassID, AAX_CString("Master Bypass"), false, AAX_CBinaryTaperDelegate<bool>(),
		AAX_CBinaryDisplayDelegate<bool>("Off", "On"), automatable);
	// A switch, which Pro Tools automates in steps: left continuous, its automation ramps between breakpoints and
	// bypasses from the first value above off.
	bypass->SetNumberOfSteps(2);
	bypass->SetType(AAX_eParameterType_Discrete);
	return bypass;
}

/// The state of plugin, as a project's; empty, which no state is, where the plugin could not save it.
std::vector<uint8_t> StateOf(const PfPlugin* plugin)
{
	const PfBytes bytes = plugframe_save(plugin, false);
	if (!bytes.data)
		return {};
	std::vector<uint8_t> state(bytes.data, bytes.data + bytes.len);
	plugframe_bytes_free(bytes);
	return state;
}

/// What follows the state in the first chunk of a new instance at the values the plugin starts at. Pro Tools keeps that
/// chunk as its "factory default" and sets it on every instance it makes until it quits: marked, it stands for the
/// values the plugin starts at then, whatever it holds. Reading a state leaves out what follows it, so a plugframe that
/// does not know the mark takes the chunk for the state alone. The bytes are random ones, which no state ends in.
constexpr std::array<uint8_t, 16> cPF_StartMark{ 0x9e, 0x1c, 0xd3, 0x47, 0xf8, 0x60, 0xab, 0x25,
	                                             0x72, 0xe9, 0x0b, 0xc4, 0x5d, 0x96, 0x3f, 0x81 };

/// How far a continuous parameter's normalized value may be from the one the plugin starts at and be it, given back by
/// the host: past what a float loses in any usual range, and less than a hand moves a control.
constexpr double cPF_SameValue = 1e-4;

/// How far apart two normalized values of a continuous parameter may be and be one value the host gave back in a float,
/// as plugframe's own state is compared.
constexpr double cPF_SameInAFloat = 1e-5;

/// Whether the size bytes of plugframe's chunk at data end in cPF_StartMark.
bool HasStartMark(const uint8_t* data, size_t size)
{
	return size >= cPF_StartMark.size() &&
	       std::memcmp(data + (size - cPF_StartMark.size()), cPF_StartMark.data(), cPF_StartMark.size()) == 0;
}

/// The data of chunk; empty for a size below 0.
std::vector<uint8_t> DataOf(const AAX_SPlugInChunk& chunk)
{
	const auto* const data = reinterpret_cast<const uint8_t*>(chunk.fData);
	return { data, data + std::max(chunk.fSize, 0) };
}

/// The group of instances the host runs as one that controller's is in, as a multi-mono insert's are; 0 for none, or in
/// a host that does not tell.
uint64_t InstanceGroup(const AAX_IController& controller)
{
	AAX_CInstanceGroupID group = kAAX_InstanceGroupID_Undefined;
	static_assert(kAAX_InstanceGroupID_Undefined == 0, "plugframe_set_track takes no group as 0");
	return controller.GetInstanceGroupID(&group) == AAX_SUCCESS ? group : 0;
}

/// The kinds of curve plugframe numbers, each with AAX's.
constexpr std::array<std::pair<AAX_CTypeID, uint32_t>, 3> cCurveKinds{ {
	{ AAX_eCurveType_EQ, PF_CURVE_EQUALIZER },
	{ AAX_eCurveType_Dynamics, PF_CURVE_DYNAMICS },
	{ AAX_eCurveType_Reduction, PF_CURVE_REDUCTION },
} };

/// plugframe's number of AAX's kind of curve, and for another kind one of none.
uint32_t CurveKind(AAX_CTypeID type)
{
	for (const auto& [aax, kind] : cCurveKinds)
		if (aax == type)
			return kind;
	return UINT32_MAX;
}

} // namespace

AAX_CEffectParameters* AAX_CALLBACK PF_AAX_Parameters::Create()
{
	return new PF_AAX_Parameters();
}

PF_AAX_Parameters::PF_AAX_Parameters()
	: mPlugin(plugframe_new("AAX", cPF_Kind))
	, mInputChannels(1)
	, mOutputChannels(1)
	, mGainReductionMeter(plugframe_gain_reduction_meter())
	, mMeters(std::min(plugframe_meter_count(), PF_MAX_METERS))
	, mSidechain(plugframe_sidechain())
	, mTakesMIDI((plugframe_shape() & PF_SHAPE_MIDI_INPUT) != 0)
	, mMIDIOutputs(std::min(plugframe_midi_outputs(), PF_MAX_MIDI_OUTPUTS))
{
	plugframe_glue_abi_21();
	// A plugin that panicked as it was made, or that is another kind than the bundle, fails in EffectInit, which the
	// host stops at.
	if (!mPlugin)
		return;
	if (mTakesMIDI)
		mSysEx.resize(cPF_MaxSysEx);
	plugframe_set_edits(mPlugin, PfEdits{ this, &PF_AAX_Parameters::Begin, &PF_AAX_Parameters::Perform,
	                                      &PF_AAX_Parameters::End, &PF_AAX_Parameters::RequestAnalysis,
	                                      &PF_AAX_Parameters::RequestTransport, &PF_AAX_Parameters::RequestRender });
	const uint32_t count = plugframe_parameter_count(mPlugin);
	for (uint32_t index = 0; index < count; index++)
	{
		std::array<char, cPF_TextBytes> id{};
		if (PF_AAX_HasParameter(mPlugin, index))
			plugframe_parameter_label(mPlugin, index, PF_LABEL_ID, id.data(), id.size());
		mIds.emplace_back(id.data());
	}
	mHostSet = std::vector<std::atomic<bool>>(mIds.size());
	mStart = StateOf(mPlugin);
	for (uint32_t index = 0; index < count; index++)
		mStartValues.push_back(plugframe_parameter_normalized(mPlugin, index));
	PfCurve curve{};
	for (const auto& [aax, kind] : cCurveKinds)
		mCurves = mCurves || plugframe_curve(mPlugin, kind, &curve);
}

PF_AAX_Parameters::~PF_AAX_Parameters()
{
	// Pro Tools makes and destroys the data model on its main thread, the timer's: stopped elsewhere, the timer may
	// still be telling the notices of the instance freed below.
	assert(!mNotices || OnTimerThread());
	plugframe_timer_stop(mNotices);
	plugframe_free(mPlugin);
}

void PF_AAX_Parameters::Tick(void* context) noexcept
{
	static_cast<PF_AAX_Parameters*>(context)->TellNotices();
}

void PF_AAX_Parameters::TellNotices()
{
	mNew = false;
	if (mLatencyWait.Tick())
		plugframe_restart(mPlugin);
	// The plugin's edits outside its editor, as touch, value and release, as the editor's are.
	plugframe_take_edits(mPlugin);
	plugframe_tell_deferred(mPlugin);
	const uint32_t notices = plugframe_take_notices(mPlugin);
	if ((notices & PF_NOTICE_STATE) != 0)
		mStateChanges.fetch_add(1, std::memory_order_relaxed);
	if ((notices & PF_NOTICE_LATENCY) != 0 && mTellsLatency && plugframe_update_latency(mPlugin))
		RequestLatency();
	if ((notices & PF_NOTICE_NOISE_FLOOR) != 0 && mTellsLatency)
		TellNoiseFloor();
	// Only the parameters whose names changed, each of which Pro Tools is told of.
	if ((notices & PF_NOTICE_PARAMETER_NAMES) != 0)
		for (size_t index = 0; index < mNames.size(); index++)
		{
			Names names = NamesOf(mPlugin, static_cast<uint32_t>(index));
			if (mIds[index].empty() || names == mNames[index])
				continue;
			AAX_IParameter* parameter = mParameterManager.GetParameterByID(mIds[index].c_str());
			if (!parameter)
				continue;
			const std::lock_guard<std::recursive_mutex> naming(mNamesLock);
			Rename(*parameter, names);
			mNames[index] = std::move(names);
		}
	// Pro Tools has no call for a value's text alone: it reads the text as it is given the value, which stays.
	if ((notices & PF_NOTICE_PARAMETER_TEXTS) != 0 && AutomationDelegate())
		for (const std::string& id : mIds)
			if (const AAX_IParameter* parameter = id.empty() ? nullptr : mParameterManager.GetParameterByID(id.c_str()))
				AutomationDelegate()->PostCurrentValue(id.c_str(), parameter->GetNormalizedValue());
	// Last: the host may free this within the plugin's call.
	plugframe_call_main_thread(mPlugin);
}

AAX_Result PF_AAX_Parameters::GetParameterName(AAX_CParamID iParameterID, AAX_IString* oName) const
{
	const std::lock_guard<std::recursive_mutex> naming(mNamesLock);
	return AAX_CMonolithicParameters::GetParameterName(iParameterID, oName);
}

AAX_Result PF_AAX_Parameters::GetParameterNameOfLength(AAX_CParamID iParameterID, AAX_IString* oName,
                                                       int32_t iNameLength) const
{
	const std::lock_guard<std::recursive_mutex> naming(mNamesLock);
	return AAX_CMonolithicParameters::GetParameterNameOfLength(iParameterID, oName, iNameLength);
}

AAX_Result PF_AAX_Parameters::GetParameterValueInfo(AAX_CParamID iParameterID, int32_t iSelector,
                                                    int32_t* oValue) const
{
	const int index = IndexOf(iParameterID);
	uint32_t kind = 0;
	uint32_t state = 0;
	if ((iSelector == AAX_ePageTable_EQ_Band_Type || iSelector == AAX_ePageTable_EQ_InCircuitPolarity) && oValue &&
	    index >= 0 && plugframe_equalizer_band(mPlugin, static_cast<uint32_t>(index), &kind, &state))
	{
		static_assert(PF_BAND_HIGH_PASS == AAX_eEQBandType_HighPass && PF_BAND_LOW_SHELF == AAX_eEQBandType_LowShelf &&
		              PF_BAND_BELL == AAX_eEQBandType_Parametric && PF_BAND_HIGH_SHELF == AAX_eEQBandType_HighShelf &&
		              PF_BAND_LOW_PASS == AAX_eEQBandType_LowPass && PF_BAND_NOTCH == AAX_eEQBandType_Notch);
		static_assert(PF_BAND_ON == AAX_eEQInCircuitPolarity_Enabled &&
		              PF_BAND_BYPASSED == AAX_eEQInCircuitPolarity_Bypassed &&
		              PF_BAND_REMOVED == AAX_eEQInCircuitPolarity_Disabled);
		*oValue = static_cast<int32_t>(iSelector == AAX_ePageTable_EQ_Band_Type ? kind : state);
		return AAX_SUCCESS;
	}
	if (iSelector != AAX_ePageTable_WraparoundMode || !oValue || index < 0)
		return AAX_CMonolithicParameters::GetParameterValueInfo(iParameterID, iSelector, oValue);
	const PfParameterInfo info = plugframe_parameter_info(mPlugin, static_cast<uint32_t>(index));
	*oValue = (info.flags & PF_PARAMETER_WRAPPING) != 0 ? AAX_eWraparoundMode_LeftRight : AAX_eWraparoundMode_None;
	return AAX_SUCCESS;
}

AAX_Result PF_AAX_Parameters::GetNumberOfChanges(int32_t* oNumChanges) const
{
	const AAX_Result result = AAX_CMonolithicParameters::GetNumberOfChanges(oNumChanges);
	if (result == AAX_SUCCESS && oNumChanges)
		*oNumChanges += mStateChanges.load(std::memory_order_relaxed) + mCurveChanges.load(std::memory_order_acquire);
	return result;
}

AAX_Result PF_AAX_Parameters::GetCurveData(AAX_CTypeID iCurveType, const float* iValues, uint32_t iNumValues,
                                           float* oValues) const
{
	const bool has = plugframe_curve_values(mPlugin, CurveKind(iCurveType), iValues, oValues, iNumValues);
	return has ? AAX_SUCCESS : AAX_ERROR_UNIMPLEMENTED;
}

AAX_Result PF_AAX_Parameters::GetCurveDataMeterIds(AAX_CTypeID iCurveType, uint32_t* oXMeterId,
                                                   uint32_t* oYMeterId) const
{
	PfCurve curve{};
	if (!oXMeterId || !oYMeterId || !plugframe_curve(mPlugin, CurveKind(iCurveType), &curve) ||
	    curve.across_meter >= mMeters || curve.up_meter >= mMeters)
		return AAX_ERROR_UNIMPLEMENTED;
	*oXMeterId = cPF_FirstMeterID + curve.across_meter;
	*oYMeterId = cPF_FirstMeterID + curve.up_meter;
	return AAX_SUCCESS;
}

AAX_Result PF_AAX_Parameters::GetCurveDataDisplayRange(AAX_CTypeID iCurveType, float* oXMin, float* oXMax,
                                                       float* oYMin, float* oYMax) const
{
	PfCurve curve{};
	if (!oXMin || !oXMax || !oYMin || !oYMax || !plugframe_curve(mPlugin, CurveKind(iCurveType), &curve))
		return AAX_ERROR_UNIMPLEMENTED;
	*oXMin = curve.across_min;
	*oXMax = curve.across_max;
	*oYMin = curve.up_min;
	*oYMax = curve.up_max;
	return AAX_SUCCESS;
}

int PF_AAX_Parameters::IndexOf(AAX_CParamID id) const
{
	for (size_t index = 0; index < mIds.size(); index++)
	{
		if (!mIds[index].empty() && AAX::IsParameterIDEqual(id, mIds[index].c_str()))
			return static_cast<int>(index);
	}
	return -1;
}

AAX_CParamID PF_AAX_Parameters::IdOf(uint32_t index) const
{
	return index < mIds.size() ? mIds[index].c_str() : cDefaultMasterBypassID;
}

AAX_Result PF_AAX_Parameters::EffectInit()
{
	if (!mPlugin)
		return AAX_ERROR_NULL_OBJECT;
	// The stems' layouts, one of the plugin's or a pair of them as it is described; none for the analysis AudioSuite
	// plugin, which has no stems.
	AAX_EStemFormat inputStem = AAX_eStemFormat_None;
	AAX_EStemFormat outputStem = AAX_eStemFormat_None;
	AAX_Result stemsRead = Controller()->GetInputStemFormat(&inputStem);
	if (stemsRead == AAX_SUCCESS)
		stemsRead = Controller()->GetOutputStemFormat(&outputStem);
	const uint32_t inputLayout = plugframe_aax_layout(static_cast<uint32_t>(inputStem), mInputOrder.data());
	const uint32_t outputLayout = plugframe_aax_layout(static_cast<uint32_t>(outputStem), mOutputOrder.data());
	mCanBypass = PF_AAX_CanBypass(inputLayout, outputLayout);
	if (!mCanBypass)
		plugframe_refuse_bypass(mPlugin);
	for (size_t index = 0; index < mIds.size(); index++)
	{
		mNames.push_back(NamesOf(mPlugin, static_cast<uint32_t>(index)));
		if (mIds[index].empty())
			continue;
		mParameterManager.AddParameter(MakeParameter(mPlugin, static_cast<uint32_t>(index), mIds[index].c_str()));
		// The SDK's chunk, which a .tfx preset sets as a session does, leaves out what presets leave out; plugframe's
		// chunk keeps it for the session.
		if (!plugframe_parameter_info(mPlugin, static_cast<uint32_t>(index)).in_presets)
			FilterParameterIDOnSave(mIds[index].c_str());
	}
	// Where the host bypasses none of the version's layouts, the parameter does nothing: it is there for the sessions
	// whose chunks and automation name it.
	mParameterManager.AddParameter(MakeBypass(mCanBypass));
	// The bypass reaches the processing with the audio it applies to, through RenderAudio.
	AddSynchronizedParameter(*mParameterManager.GetParameterByID(cDefaultMasterBypassID));

	// The host calls the data model on its main thread, where the timer that takes the plugin's notices runs: the
	// latency's, which TimerWakeup's thread is not for, and the state's, which the count of changes gives. A timer made
	// on another thread may never fire. The first call, made here where asserts are off too, takes this thread for the
	// main one.
	[[maybe_unused]] const bool onTimerThread = OnTimerThread();
	assert(onTimerThread);
	mNotices = plugframe_timer_start(this, &PF_AAX_Parameters::Tick);
	// The host's name, its version within it, as Pro Tools gives it: "Pro Tools Ultimate 26.4.0.175".
	AAX_CString hostName;
	if (Controller()->GetHostName(&hostName) == AAX_SUCCESS)
		plugframe_set_host(mPlugin, hostName.Get(), nullptr, true);
	// The track's name comes later, by a notification, which not every host sends: the group, which stays the
	// instance's for its life, is told without it.
	if (const uint64_t group = InstanceGroup(*Controller()); group != 0)
		plugframe_set_track(mPlugin, nullptr, nullptr, group, true);
	// The analysis AudioSuite plugin hands the clips it analyses to the plugin, and processes those it renders, through
	// the host processor, which sets the processing up for each clip.
	// The plugin's edits outside its editor reach the parameters just added, as the editor's do; it gets their context
	// once it knows its role.
	AAX_CString effect;
	if (Controller()->GetEffectID(&effect) == AAX_SUCCESS && effect == AAX_CString(cPF_AnalysisEffectID))
	{
		plugframe_set_role(mPlugin, PF_ROLE_AUDIOSUITE);
		mAnalysis = true;
		mRendersClips = true;
		mTellsLatency = false;
		plugframe_host_connected(mPlugin);
		PushValues();
		return AAX_SUCCESS;
	}
	AAX_CBoolean audioSuite = false;
	if (Controller()->GetIsAudioSuite(&audioSuite) == AAX_SUCCESS && audioSuite)
	{
		plugframe_set_role(mPlugin, PF_ROLE_AUDIOSUITE);
		mTellsLatency = false;
		// The insert's version, whose latency the descriptions declare, is this one's too: left with it, the host would
		// shift the render the host processor aligned.
		if (!HostHas(0))
			Controller()->SetSignalLatency(0);
	}
	// The data model may run ahead of the audio by a whole host buffer. Register only inserts
	// whose control set fits alongside bypass in the SDK queue. AudioSuite reads its controls directly.
	if (mTellsLatency && mIds.size() <= mSynchronized.size())
	{
		for (size_t index = 0; index < mIds.size(); ++index)
		{
			const AAX_IParameter* const parameter =
				mIds[index].empty() ? nullptr : mParameterManager.GetParameterByID(mIds[index].c_str());
			if (parameter && parameter->Automatable())
				Synchronize(index, *parameter);
		}
	}
	plugframe_host_connected(mPlugin);
	if (stemsRead != AAX_SUCCESS)
		return stemsRead;
	AAX_CSampleRate sampleRate = 0;
	const AAX_Result result = Controller()->GetSampleRate(&sampleRate);
	if (result != AAX_SUCCESS)
		return result;
	// The input stem's layout is an effect's input, where an instrument has none, its input stem the output's; a MIDI
	// effect's audio passes through in the one layout of both. Pro Tools gives a key in mono.
	mInputChannels = plugframe_layout_channels(inputLayout);
	mOutputChannels = plugframe_layout_channels(outputLayout);
	const uint32_t input = cPF_Effect ? inputLayout : PF_LAYOUT_NONE;
	const uint32_t output = cPF_Kind == PF_KIND_MIDI_EFFECT ? PF_LAYOUT_NONE : outputLayout;
	if (inputLayout == PF_LAYOUT_NONE || outputLayout == PF_LAYOUT_NONE ||
	    !plugframe_prepare(mPlugin, sampleRate, input, output, mSidechain ? PF_LAYOUT_MONO : PF_LAYOUT_NONE,
	                       cPF_MaxFrames))
		return AAX_ERROR_INVALID_ARGUMENT;
	// The auxiliary output stems' buffers follow the main output's, each stem's after those before it.
	const std::vector<uint32_t> auxOutputs = PF_AAX_AuxOutputs();
	mAuxOutputs = static_cast<uint32_t>(std::min<size_t>(auxOutputs.size(), PF_MAX_AUX));
	if (!audioSuite && gPF_AuxOutputStems.load(std::memory_order_acquire))
	{
		uint32_t first = mOutputChannels;
		for (uint32_t index = 0; index < mAuxOutputs; index++)
		{
			if (!PF_AAX_IsAuxOutputStem(auxOutputs[index]))
				continue;
			mAuxFirst[index] = first;
			mAuxChannels[index] = plugframe_layout_channels(auxOutputs[index]);
			first += mAuxChannels[index];
		}
	}
	PushValues();
	if (mTellsLatency)
	{
		TellLatency();
		TellNoiseFloor();
	}
	return AAX_SUCCESS;
}

void PF_AAX_Parameters::Synchronize(size_t index, const AAX_IParameter& parameter)
{
	AddSynchronizedParameter(parameter);
	mSynchronized[index] = true;
}

void PF_AAX_Parameters::PushValues()
{
	for (size_t index = 0; index < mIds.size(); index++)
		if (!mIds[index].empty())
			SetParameterNormalizedValue(mIds[index].c_str(),
			                            plugframe_parameter_normalized(mPlugin, static_cast<uint32_t>(index)));
}

bool PF_AAX_Parameters::HostHas(int32_t latency) const
{
	int32_t current = -1;
	return Controller()->GetSignalLatency(&current) == AAX_SUCCESS && current == latency;
}

void PF_AAX_Parameters::RequestLatency()
{
	const auto latency = static_cast<int32_t>(plugframe_latency(mPlugin));
	if (HostHas(latency))
	{
		// As one set back to what it was while the host compensates none, whose latency then never changed.
		mLatencyWait.Take();
		return;
	}
	mLatencyWait.Ask();
	Controller()->SetSignalLatency(latency);
}

void PF_AAX_Parameters::TellLatency()
{
	mLatencyWait.Settle();
	const auto latency = static_cast<int32_t>(plugframe_latency(mPlugin));
	if (!HostHas(latency))
		Controller()->SetSignalLatency(latency);
}

void PF_AAX_Parameters::TellNoiseFloor()
{
	const double floor = plugframe_noise_floor(mPlugin);
	if (floor == mNoiseFloor)
		return;
	mNoiseFloor = floor;
	// A host without the notice keeps the plugin running, as it does without one.
	Controller()->SendNotification(AAX_eNotificationEvent_NoiseFloorChanged, &floor, sizeof(floor));
}

AAX_Result PF_AAX_Parameters::UpdateParameterNormalizedValue(AAX_CParamID iParameterID, double iValue,
                                                             AAX_EUpdateSource iSource)
{
	const AAX_Result result =
		AAX_CMonolithicParameters::UpdateParameterNormalizedValue(iParameterID, iValue, iSource);
	if (result != AAX_SUCCESS)
		return result;
	const bool bypass = AAX::IsParameterIDEqual(iParameterID, cDefaultMasterBypassID);
	const int index = bypass ? static_cast<int>(mIds.size()) : IndexOf(iParameterID);
	if (index >= 0 && !bypass)
		mHostSet[static_cast<size_t>(index)].store(true, std::memory_order_relaxed);
	if (index >= 0)
		plugframe_set_curve_parameter(mPlugin, static_cast<uint32_t>(index), iValue);
	// The host's count of changes, which it draws the curves again by, went up before the curves had the value.
	if (mCurves && index >= 0)
		mCurveChanges.fetch_add(1, std::memory_order_release);
	// The host processor reads the values as they are, not with a buffer; a bypass refused stays off.
	if (bypass && (mRendersClips || !mCanBypass))
	{
		plugframe_set_bypass(mPlugin, HostBypasses());
		return result;
	}
	// Publishing here would change the preceding audio before RenderAudio receives the switch.
	if (bypass || (index >= 0 && static_cast<size_t>(index) < mSynchronized.size() && mSynchronized[index] &&
	               !mRendersClips))
	{
		const AAX_IParameter* const parameter = mParameterManager.GetParameterByID(iParameterID);
		if (const std::optional<double> value = parameter ? PlainOf(*parameter) : std::nullopt)
			plugframe_keep_change(mPlugin, static_cast<uint32_t>(index), *value, mNextState);
		return result;
	}
	// A change of the latency reaches the processing once the host has taken it, or does not answer (RequestLatency). An
	// AudioSuite plugin tells the host no latency: it aligns each clip it renders by itself, at the latency it has as
	// the clip starts.
	if (index >= 0 && plugframe_set_normalized(mPlugin, static_cast<uint32_t>(index), iValue, mTellsLatency))
		RequestLatency();
	return result;
}

AAX_Result PF_AAX_Parameters::GetParameterDefaultNormalizedValue(AAX_CParamID iParameterID, double* oValue) const
{
	const int index = IndexOf(iParameterID);
	if (!oValue || index < 0 || mHostSet[static_cast<size_t>(index)].load(std::memory_order_relaxed))
		return AAX_CMonolithicParameters::GetParameterDefaultNormalizedValue(iParameterID, oValue);
	*oValue = plugframe_parameter_normalized(mPlugin, static_cast<uint32_t>(index));
	return AAX_SUCCESS;
}

AAX_Result PF_AAX_Parameters::GenerateCoefficients()
{
	mNextState++;
	return AAX_CMonolithicParameters::GenerateCoefficients();
}

void PF_AAX_Parameters::TakeChange(size_t index, int64_t state)
{
	double value = 0;
	if (plugframe_take_change(mPlugin, static_cast<uint32_t>(index), state, &value))
		SetWithAudio(index, value);
}

void PF_AAX_Parameters::TakeChanges(int64_t state)
{
	for (size_t index = 0; index < mSynchronized.size(); index++)
	{
		if (mSynchronized[index])
			TakeChange(index, state);
	}
	TakeChange(mIds.size(), state);
}

bool PF_AAX_Parameters::HostBypasses() const
{
	const AAX_IParameter* const parameter = mParameterManager.GetParameterByID(cDefaultMasterBypassID);
	bool bypassed = false;
	return parameter && parameter->GetValueAsBool(&bypassed) && bypassed;
}

void PF_AAX_Parameters::SettleBypass(bool session)
{
	const auto index = static_cast<uint32_t>(mIds.size());
	const bool hosts = HostBypasses();
	const bool bypassed = hosts || (session && plugframe_parameter_value(mPlugin, index) != 0.0);
	plugframe_set_bypass(mPlugin, bypassed);
	plugframe_set_curve_parameter(mPlugin, index, bypassed ? 1.0 : 0.0);
	if (bypassed && !hosts)
		SetParameterNormalizedValue(cDefaultMasterBypassID, 1.0);
}

bool PF_AAX_Parameters::AtStart() const
{
	if (mStart.empty() || HostBypasses())
		return false;
	for (size_t index = 0; index < mIds.size(); index++)
	{
		// What the host has yet to set is where the plugin starts, whatever its parameter was made at.
		if (!mHostSet[index].load(std::memory_order_relaxed))
			continue;
		const AAX_IParameter* const parameter = mParameterManager.GetParameterByID(mIds[index].c_str());
		if (!parameter)
			continue;
		const auto number = static_cast<uint32_t>(index);
		const double start = mStartValues[index];
		const bool same = plugframe_parameter_info(mPlugin, number).steps > 0
		                      ? PlainOf(*parameter) == plugframe_parameter_to_plain(mPlugin, number, start)
		                      : std::abs(parameter->GetNormalizedValue() - start) <= cPF_SameValue;
		if (!same)
			return false;
	}
	return true;
}

void PF_AAX_Parameters::SetWithAudio(size_t index, double value)
{
	// The host processor's clips have the last values already, which one that comes with a buffer may be older than.
	if (mRendersClips)
		return;
	if (index == mIds.size())
	{
		plugframe_set_bypass(mPlugin, value != 0.0);
		return;
	}
	const auto parameter = static_cast<uint32_t>(index);
	// Keep the editor's exact value when the host echoes it at its own precision, a continuous parameter's float. A step
	// comes whole, and a float would take it for its neighbour past 2^24.
	if (value != static_cast<double>(static_cast<float>(plugframe_parameter_value(mPlugin, parameter))) ||
	    plugframe_parameter_info(mPlugin, parameter).steps > 0)
		plugframe_set_parameter_at(mPlugin, parameter, value, 0);
}

AAX_Result PF_AAX_Parameters::NotificationReceived(AAX_CTypeID inNotificationType, const void* inNotificationData,
                                                   uint32_t inNotificationDataSize)
{
	std::optional<int32_t> processingState;
	if (inNotificationType == AAX_eNotificationEvent_ASProcessingState && inNotificationData &&
	    inNotificationDataSize == sizeof(int32_t))
		processingState = *static_cast<const int32_t*>(inNotificationData);
	// AudioSuite has no transport to start a pass: each clip it processes starts the processing over.
	const bool passStarts = processingState == AAX_eProcessingState_StartPass;
	const bool latencyTaken = inNotificationType == AAX_eNotificationEvent_SignalLatencyChanged;
	if (latencyTaken)
		mLatencyWait.Answer();
	// Pro Tools 12.6 and later tell that the delay compensation was turned on or off, but not how it is at the start.
	if (inNotificationType == AAX_eNotificationEvent_DelayCompensationState && inNotificationData &&
	    inNotificationDataSize == sizeof(int32_t))
		mLatencyWait.SetCompensates(*static_cast<const int32_t*>(inNotificationData) != 0);
	// An AudioSuite plugin's instance sets its processing up afresh as each clip's render starts.
	if (!mRendersClips && (latencyTaken || passStarts))
		plugframe_restart(mPlugin);
	// The host tells an AudioSuite plugin's instance of a preview before the first pass it makes for it.
	if (inNotificationType == AAX_eNotificationEvent_ASPreviewState && inNotificationData &&
	    inNotificationDataSize == sizeof(int32_t))
		plugframe_set_preview(mPlugin, *static_cast<const int32_t*>(inNotificationData) == AAX_ePreviewState_Start,
		                      mAnalysis);
	// A run of an analysis AudioSuite plugin is a pass group: every analysis and render pass of one Analyze, Render or
	// preview, the group ending after the last of them. A processing AudioSuite plugin's pass groups are no runs.
	if (mAnalysis && processingState == AAX_eProcessingState_BeginPassGroup)
		plugframe_analysis_run(mPlugin);
	if (mAnalysis && processingState == AAX_eProcessingState_EndPassGroup)
		plugframe_analysis_end_run(mPlugin);
	// Pro Tools 2021.10 and later tell a plugin that observes the transport state whether it records, whether it is
	// ready to and whether it scrubs or shuttles; the render call's transport does not.
	if (inNotificationType == AAX_eNotificationEvent_TransportStateChanged && inNotificationData &&
	    inNotificationDataSize >= sizeof(AAX_TransportStateInfo_V1))
	{
		const auto* const state = static_cast<const AAX_TransportStateInfo_V1*>(inNotificationData);
		mRecording.store(state->mIsRecording != 0, std::memory_order_relaxed);
		mRecordEnabled.store(Said(state->mIsRecordEnabled != 0), std::memory_order_relaxed);
		// As a scrub stops, the host still says for a block or two that it plays at 0: they are the scrub's.
		if (state->mTransportState != AAX_eTransportState_Stopping)
			mScrubbing.store(state->mTransportState == AAX_eTransportState_Scrub ||
			                     state->mTransportState == AAX_eTransportState_Shuttle,
			                 std::memory_order_relaxed);
	}
	// Pro Tools 11.2 and later tell the track's name, before the chunk as they open a session or duplicate the track:
	// told at once, it reaches the plugin before its restore.
	if (inNotificationType == AAX_eNotificationEvent_TrackNameChanged && inNotificationData)
		plugframe_set_track(mPlugin, static_cast<const AAX_IString*>(inNotificationData)->Get(), nullptr,
		                    InstanceGroup(*Controller()), OnTimerThread());
	// Pro Tools 2024.3 and later tell the language, which may come before EffectInit gives the name or after it.
	if (inNotificationType == AAX_eNotificationEvent_HostLocale && inNotificationData)
		plugframe_set_host_language(mPlugin, static_cast<const AAX_IString*>(inNotificationData)->Get(),
		                            OnTimerThread());
	// Pro Tools 11.1 and later tell the session's path.
	if (inNotificationType == AAX_eNotificationEvent_SessionPathChanged && inNotificationData)
		plugframe_set_project_path(mPlugin, static_cast<const AAX_IString*>(inNotificationData)->Get(),
		                           OnTimerThread());
	// Commit, an offline bounce and Freeze process with the insert's instance, which the host does not set up again: the
	// glue sets its processing up in the mode, whose latency the host takes before the first block. Pro Tools tells of
	// each on its main thread, where processing is set up.
	if (inNotificationType == AAX_eNotificationEvent_EnteringOfflineMode ||
	    inNotificationType == AAX_eNotificationEvent_ExitingOfflineMode)
	{
		assert(OnTimerThread());
		const bool offline = inNotificationType == AAX_eNotificationEvent_EnteringOfflineMode;
		if (plugframe_switch_offline(mPlugin, offline) && mTellsLatency)
			TellLatency();
	}
	// The chunks a .tfx preset or a session gives come next. Pasted settings, a duplicated track and an undo come without
	// a word: the word is for the next chunk of plugframe's alone.
	// A .tfx preset without plugframe's chunk, as one saved before the plugin was plugframe's, leaves the word unused: a
	// session opening afterwards is no preset, nor is a preset opened after such a session the session's.
	if (inNotificationType == AAX_eNotificationEvent_PresetOpened)
		mNextChunk = ChunkFrom::Preset;
	else if (inNotificationType == AAX_eNotificationEvent_SessionBeingOpened)
		mNextChunk = ChunkFrom::Session;
	return AAX_CMonolithicParameters::NotificationReceived(inNotificationType, inNotificationData,
	                                                       inNotificationDataSize);
}

void PF_AAX_Parameters::RenderAudio(AAX_SInstrumentRenderInfo* ioRenderInfo,
                                    const TParamValPair* inSynchronizedParamValues[],
                                    int32_t inNumSynchronizedParamValues)
{
	// Parameter snapshots since the last buffer, in order. The model can already hold a later value.
	for (int32_t change = 0; change < inNumSynchronizedParamValues; change++)
	{
		const auto& [id, value] = *inSynchronizedParamValues[change];
		const int index = AAX::IsParameterIDEqual(id, cDefaultMasterBypassID) ? static_cast<int>(mIds.size())
		                                                                      : IndexOf(id);
		if (const std::optional<double> plain = PlainOf(*value); plain && index >= 0)
			SetWithAudio(static_cast<size_t>(index), *plain);
	}
	// The SDK drops the newest of the changes that gather past its queues' lengths while the host does not render, which
	// would leave a parameter at an older one. The last of each, kept apart, is this buffer's once its state is.
	TakeChanges(*ioRenderInfo->mCurrentStateNum);
	PfTransport transport{};
	// The node's transport tells the block's position, but has no version: only the methods of the first version of the
	// transport's interface, those up to GetCurrentTicksPerBeat, may be asked of it, as a call of a later one is
	// undefined on a host older than it. The later ones are asked of the instance's transport, which has versions and
	// answers AAX_ERROR_UNIMPLEMENTED for a method the host lacks.
	const AAX_ITransport* const host = ioRenderInfo->mTransportNode->GetTransport();
	if (host)
	{
		bool playing = false;
		if (host->IsTransportPlaying(&playing) == AAX_SUCCESS)
			transport.playing = playing;
		// Pro Tools gives the position only during playback: stopped, it answers 0. In AudioSuite it says it plays from
		// a position that does not move, which the Rust side leaves out. Scrubbing, it says it plays and gives 0 for
		// every block, which would start each block over: the blocks have no position then, and follow on.
		transport.scrubbing = transport.playing && mScrubbing.load(std::memory_order_relaxed);
		int64_t position = 0;
		if (transport.playing && !transport.scrubbing &&
		    host->GetCurrentNativeSampleLocation(&position) == AAX_SUCCESS)
		{
			transport.has_position = true;
			transport.position = position;
		}
		double tempo = 0.0;
		if (host->GetCurrentTempo(&tempo) == AAX_SUCCESS)
			transport.tempo = tempo;
		transport.recording = mRecording.load(std::memory_order_relaxed);
		transport.record_enabled = mRecordEnabled.load(std::memory_order_relaxed);
		bool looping = false;
		int64_t loopStart = 0;
		int64_t loopEnd = 0;
		if (host->GetCurrentLoopPosition(&looping, &loopStart, &loopEnd) == AAX_SUCCESS)
		{
			transport.looping = looping;
			if (looping)
			{
				transport.has_loop_range = true;
				transport.loop_start = static_cast<double>(loopStart) / cPF_TicksPerQuarter;
				transport.loop_end = static_cast<double>(loopEnd) / cPF_TicksPerQuarter;
			}
		}
		SetMusicalTime(transport, *host);
	}
	if (const AAX_ITransport* const instance = Transport())
	{
		// The session's timecode. The HD call (Pro Tools 2023.3 on) takes any start; before it, the start is 32-bit.
		AAX_EFrameRate frameRate = AAX_eFrameRate_Undeclared;
		int64_t start = 0;
		if (instance->GetHDTimeCodeInfo(&frameRate, &start) != AAX_SUCCESS)
		{
			int32_t shortStart = 0;
			if (instance->GetTimeCodeInfo(&frameRate, &shortStart) == AAX_SUCCESS)
				start = shortStart;
			else
				frameRate = AAX_eFrameRate_Undeclared;
		}
		SetTimecode(transport, frameRate, start);
		AAX_EFeetFramesRate filmRate = AAX_eFeetFramesRate_24;
		int64_t filmStart = 0;
		if (instance->GetFeetFramesInfo(&filmRate, &filmStart) == AAX_SUCCESS)
			SetFeetFrames(transport, filmRate, filmStart);
		int64_t selectionStart = 0;
		int64_t selectionEnd = 0;
		if (instance->GetTimelineSelectionStartPosition(&selectionStart) == AAX_SUCCESS &&
		    instance->GetTimelineSelectionEndPosition(&selectionEnd) == AAX_SUCCESS)
		{
			transport.has_selection = true;
			transport.selection_start = selectionStart;
			transport.selection_end = selectionEnd;
		}
		int32_t metronome = 0;
		if (instance->IsMetronomeEnabled(&metronome) == AAX_SUCCESS)
			transport.metronome = Said(metronome != 0);
		uint32_t keySignature = 0;
		if (transport.has_position &&
		    instance->GetKeySignature(transport.position, &keySignature) == AAX_SUCCESS)
			transport.key_signature = keySignature;
	}
	// The key, a mono channel among the inputs, where the user routes one. The main input comes first, an instrument's
	// too, so the key's index is past it, and 0 while none is routed.
	const float* const* key = nullptr;
	if (mSidechain)
	{
		const int32_t* const index = reinterpret_cast<PF_SRenderInfo*>(ioRenderInfo)->mSideChainP;
		const bool routed = index && *index > 0;
		if (routed && ioRenderInfo->mAudioInputs && ioRenderInfo->mAudioInputs[*index])
			key = &ioRenderInfo->mAudioInputs[*index];
	}
	const auto frames = static_cast<uint32_t>(*ioRenderInfo->mNumSamples);
	// The host processor renders the clips, the processing its own: what reaches the algorithm too passes as it is. A
	// MIDI effect's audio passes as it is too.
	const bool renders = mRendersClips.load(std::memory_order_acquire);
	if (renders || cPF_Kind == PF_KIND_MIDI_EFFECT)
	{
		for (uint32_t channel = 0; channel < mOutputChannels; channel++)
		{
			// An output wider than the input takes the input's last channel on.
			const uint32_t from = std::min(channel, mInputChannels - 1);
			const float* const input = ioRenderInfo->mAudioInputs[mInputOrder[from]];
			float* const output = ioRenderInfo->mAudioOutputs[mOutputOrder[channel]];
			if (input != output)
				std::memmove(output, input, sizeof(float) * static_cast<size_t>(frames));
		}
	}
	if (renders)
		return;
	// The MIDI reaches the plugin only for a buffer it processes: left for a later one, it would come at this one's
	// offsets there.
	if (mTakesMIDI && ioRenderInfo->mInputNode)
		ReceiveMIDI(*ioRenderInfo->mInputNode);
	// The stems' channels in plugframe's order: an instrument's input stem is not the plugin's, nor is a MIDI effect's
	// audio.
	const uint32_t inputChannels = cPF_Effect ? mInputChannels : 0;
	const uint32_t outputChannels = cPF_Kind == PF_KIND_MIDI_EFFECT ? 0 : mOutputChannels;
	std::array<const float*, PF_MAX_CHANNELS> inputs{};
	std::array<float*, PF_MAX_CHANNELS> outputs{};
	for (uint32_t channel = 0; channel < inputChannels; channel++)
		inputs[channel] = ioRenderInfo->mAudioInputs[mInputOrder[channel]];
	for (uint32_t channel = 0; channel < outputChannels; channel++)
		outputs[channel] = ioRenderInfo->mAudioOutputs[mOutputOrder[channel]];
	// Each auxiliary output stem's channels, a mono or stereo stem's in plugframe's order; none for an auxiliary output
	// that is no stem.
	std::array<float* const*, PF_MAX_AUX> auxOutputs{};
	for (uint32_t index = 0; index < mAuxOutputs; index++)
		if (mAuxChannels[index] > 0)
			auxOutputs[index] = &ioRenderInfo->mAudioOutputs[mAuxFirst[index]];
	plugframe_process(mPlugin, inputChannels > 0 ? inputs.data() : nullptr, inputChannels,
	                  outputChannels > 0 ? outputs.data() : nullptr, outputChannels, frames, key, key ? 1 : 0,
	                  nullptr, 0, auxOutputs.data(), mAuxOutputs, transport);
	for (uint32_t index = 0; index < mMIDIOutputs; index++)
	{
		AAX_IMIDINode* const node = reinterpret_cast<PF_SRenderInfo*>(ioRenderInfo)->mMIDIOutputs[index];
		if (node)
			plugframe_output_midi(mPlugin, index, PfMidiSender{ node, &PF_AAX_Parameters::PostMIDI });
	}
	// The gain reduction meter takes one value a buffer. The taps are one array, which the field points to.
	if (mGainReductionMeter)
		(*ioRenderInfo->mMeters)[0] = plugframe_gain_reduction_level(mPlugin);
	// The plugin's other meters after it, as plugframe gives them, from 0 for none toward 1.
	if (mMeters > 0)
	{
		std::array<float, PF_MAX_METERS> levels{};
		plugframe_meter_levels(mPlugin, levels.data(), mMeters);
		const uint32_t first = mGainReductionMeter ? 1 : 0;
		for (uint32_t index = 0; index < mMeters; index++)
			(*ioRenderInfo->mMeters)[first + index] = levels[index];
	}
}

void PF_AAX_Parameters::ReceiveMIDI(AAX_IMIDINode& input)
{
	const AAX_CMidiStream* const stream = input.GetNodeBuffer();
	if (!stream || !stream->mBuffer)
		return;
	for (uint32_t index = 0; index < stream->mBufferSize; index++)
	{
		const AAX_CMidiPacket& packet = stream->mBuffer[index];
		const size_t length = std::min<size_t>(packet.mLength, cPF_PacketBytes);
		if (length == 0)
			continue;
		const uint8_t status = packet.mData[0];
		// A system exclusive message comes in packets of four bytes from 0xF0 to 0xF7, which real-time messages may
		// come between; it reaches the plugin whole, at its last packet's time. Another message ends one that never
		// ended.
		if (status == 0xF0)
		{
			mInSysEx = true;
			mSysExLength = 0;
		}
		else if (status >= 0xF8)
			continue;
		else if (!mInSysEx || (status >= 0x80 && status != 0xF7))
		{
			mInSysEx = false;
			plugframe_push_midi(mPlugin, packet.mTimestamp, packet.mData, length);
			continue;
		}
		for (size_t byte = 0; byte < length && mInSysEx; byte++)
		{
			if (mSysExLength == mSysEx.size())
			{
				// Longer than a block holds: dropped whole.
				mInSysEx = false;
				break;
			}
			mSysEx[mSysExLength++] = packet.mData[byte];
			if (packet.mData[byte] == 0xF7)
			{
				mInSysEx = false;
				plugframe_push_midi(mPlugin, packet.mTimestamp, mSysEx.data(), mSysExLength);
			}
		}
	}
}

void PF_AAX_Parameters::PostMIDI(void* context, uint32_t offset, const uint8_t* data, size_t len)
{
	auto* const node = static_cast<AAX_IMIDINode*>(context);
	for (size_t start = 0; start < len; start += cPF_PacketBytes)
	{
		AAX_CMidiPacket packet{};
		packet.mTimestamp = offset;
		packet.mLength = static_cast<uint32_t>(std::min(cPF_PacketBytes, len - start));
		std::memcpy(packet.mData, data + start, packet.mLength);
		packet.mIsImmediate = false;
		node->PostMIDIPacket(&packet);
	}
}

void PF_AAX_Parameters::Begin(void* context, uint32_t index)
{
	auto* const self = static_cast<PF_AAX_Parameters*>(context);
	self->TouchParameter(self->IdOf(index));
}

void PF_AAX_Parameters::Perform(void* context, uint32_t index, double normalized)
{
	auto* const self = static_cast<PF_AAX_Parameters*>(context);
	self->SetParameterNormalizedValue(self->IdOf(index), normalized);
}

void PF_AAX_Parameters::End(void* context, uint32_t index)
{
	auto* const self = static_cast<PF_AAX_Parameters*>(context);
	self->ReleaseParameter(self->IdOf(index));
}

AAX_Result PF_AAX_Parameters::GetNumberOfChunks(int32_t* oNumChunks) const
{
	*oNumChunks = 2;
	return AAX_SUCCESS;
}

AAX_Result PF_AAX_Parameters::GetChunkIDFromIndex(int32_t iIndex, AAX_CTypeID* oChunkID) const
{
	if (iIndex == 1)
	{
		*oChunkID = cPF_StateChunkID;
		return AAX_SUCCESS;
	}
	return AAX_CMonolithicParameters::GetChunkIDFromIndex(iIndex, oChunkID);
}

AAX_Result PF_AAX_Parameters::GetChunkSize(AAX_CTypeID iChunkID, uint32_t* oSize) const
{
	if (iChunkID != cPF_StateChunkID)
		return AAX_CMonolithicParameters::GetChunkSize(iChunkID, oSize);
	if (oSize == nullptr)
		return AAX_ERROR_NULL_ARGUMENT;
	std::vector<uint8_t> state = StateOf(mPlugin);
	if (!state.empty() && mNew && AtStart())
		state.insert(state.end(), cPF_StartMark.begin(), cPF_StartMark.end());
	const std::lock_guard<std::mutex> held(mStateChunkLock);
	mStateChunk = std::move(state);
	*oSize = static_cast<uint32_t>(mStateChunk.size());
	// Told of the failure, the host saves no empty chunk, which would come back as every parameter at its default.
	return mStateChunk.empty() ? AAX_ERROR_INCORRECT_CHUNK_SIZE : AAX_SUCCESS;
}

AAX_Result PF_AAX_Parameters::GetChunk(AAX_CTypeID iChunkID, AAX_SPlugInChunk* oChunk) const
{
	if (iChunkID != cPF_StateChunkID)
		return AAX_CMonolithicParameters::GetChunk(iChunkID, oChunk);
	if (oChunk == nullptr)
		return AAX_ERROR_NULL_ARGUMENT;
	const std::lock_guard<std::mutex> held(mStateChunkLock);
	// A host that gives the size it made the chunk, as Pro Tools gives the last GetChunkSize's, gives another
	// GetChunkSize's chunk where it differs: this one may not fit in it. The plugin sets the size where the host gives
	// none.
	const int32_t size = static_cast<int32_t>(mStateChunk.size());
	if (mStateChunk.empty() || (oChunk->fSize != 0 && oChunk->fSize != size))
		return AAX_ERROR_INCORRECT_CHUNK_SIZE;
	oChunk->fSize = size;
	oChunk->fVersion = cPF_ChunkVersion;
	oChunk->fChunkID = iChunkID;
	std::memcpy(oChunk->fData, mStateChunk.data(), mStateChunk.size());
	// The next one may be a session's or a copy's, whose values are its own.
	mNew = false;
	return AAX_SUCCESS;
}

AAX_Result PF_AAX_Parameters::SetChunk(AAX_CTypeID iChunkID, const AAX_SPlugInChunk* iChunk)
{
	if (!iChunk)
		return AAX_ERROR_NULL_ARGUMENT;
	AAX_CTypeID controls = 0;
	if (AAX_CMonolithicParameters::GetChunkIDFromIndex(0, &controls) == AAX_SUCCESS && iChunkID == controls)
	{
		mLastControls = DataOf(*iChunk);
		return AAX_CMonolithicParameters::SetChunk(iChunkID, iChunk);
	}
	std::vector<uint8_t> controlsBefore = std::exchange(mLastControls, {});
	// A chunk of another id is an older plugin's, whose place this one takes, for the plugin to adopt.
	const bool own = iChunkID == cPF_StateChunkID;
	const auto refused = [&] {
		return own ? AAX_ERROR_INCORRECT_CHUNK_SIZE : AAX_CMonolithicParameters::SetChunk(iChunkID, iChunk);
	};
	const auto* data = reinterpret_cast<const uint8_t*>(iChunk->fData);
	const bool start =
		own && iChunk->fSize >= 0 && !mStart.empty() && HasStartMark(data, static_cast<size_t>(iChunk->fSize));
	// The factory default comes before the settings a session holds, which the session's word stays for.
	const bool word = !start || mNextChunk != ChunkFrom::Session;
	const ChunkFrom from = word ? mNextChunk : ChunkFrom::Unsaid;
	if (own && word)
		mNextChunk = ChunkFrom::Unsaid;
	// Saved as a project's, it is taken as a preset's from a .tfx preset: the bypass and what presets leave out stay.
	const bool preset = from == ChunkFrom::Preset;
	if (iChunk->fSize < 0)
		return refused();
	auto size = static_cast<size_t>(iChunk->fSize);
	if (own)
		mNew = false;
	// An instance given the factory default starts where the plugin does now, as the user may have saved another default
	// since the host took it. The host then has a state to take that is not the one it gave.
	if (start)
	{
		data = mStart.data();
		size = mStart.size();
		mStateChanges.fetch_add(1, std::memory_order_relaxed);
		if (!controlsBefore.empty())
			mFactoryControls = std::move(controlsBefore);
	}
	// What the host changed before comes before the chunk, whose values take its place; what a preset leaves out stays.
	TakeChanges(mNextState);
	const uint32_t restored = plugframe_restore(mPlugin, data, size, preset);
	if (restored == PF_RESTORED_NOTHING)
		return refused();
	if (!own)
		mNextChunk = ChunkFrom::Unsaid;
	// The state's values, as plugframe took them, are the host's too, though the plugin did not take back its own part.
	PushValues();
	if (!preset)
		SettleBypass(from == ChunkFrom::Session);
	if (mTellsLatency && plugframe_update_latency(mPlugin))
		RequestLatency();
	return restored == PF_RESTORED_ALL ? AAX_SUCCESS : AAX_ERROR_INCORRECT_CHUNK_SIZE;
}

bool PF_AAX_Parameters::HasValuesOf(const AAX_SPlugInChunk& controls) const
{
	mChunkParser.LoadChunk(&controls);
	for (size_t index = 0; index < mIds.size(); index++)
	{
		const AAX_CParamID id = mIds[index].c_str();
		const AAX_IParameter* const parameter = mParameterManager.GetParameterByID(id);
		if (!parameter || mFilteredParameters.count(id) != 0)
			continue;
		const std::optional<double> now = PlainOf(*parameter);
		const auto number = static_cast<uint32_t>(index);
		float continuous = 0;
		if (parameter->GetValueAsFloat(&continuous))
		{
			double saved = 0;
			if (!mChunkParser.FindDouble(id, &saved) ||
			    std::abs(plugframe_parameter_to_normalized(mPlugin, number, saved) -
			             plugframe_parameter_to_normalized(mPlugin, number, continuous)) > cPF_SameInAFloat)
				return false;
			continue;
		}
		int32_t step = 0;
		if (!mChunkParser.FindInt32(id, &step) || now != static_cast<double>(step))
			return false;
	}
	return true;
}

AAX_Result PF_AAX_Parameters::CompareActiveChunk(const AAX_SPlugInChunk* iChunkP, AAX_CBoolean* oIsEqual) const
{
	// The SDK's chunk compares the parameters presets hold; plugframe's, a project's state, those as a preset's and the
	// plugin's settings, so that a .tfx preset just opened, which leaves the bypass and what presets leave out as they
	// were, compares equal. What else its state holds (as a meter's measurements) the plugin leaves out.
	if (!iChunkP || !oIsEqual)
		return AAX_ERROR_NULL_ARGUMENT;
	if (iChunkP->fChunkID != cPF_StateChunkID)
	{
		// The SDK compares floats bit by bit, and takes a chunk it does not know for equal.
		const AAX_Result compared = AAX_CMonolithicParameters::CompareActiveChunk(iChunkP, oIsEqual);
		if (compared == AAX_SUCCESS && !*oIsEqual)
			*oIsEqual = HasValuesOf(*iChunkP);
		// The factory default's is also what setting it gives, as its state below. An insert made at that older default
		// has a chunk of the same bytes, so its own values stay equal too: the state's chunk tells the two apart, which
		// Pro Tools compares after this one, where this one is equal.
		if (compared == AAX_SUCCESS && !*oIsEqual && !mFactoryControls.empty() && DataOf(*iChunkP) == mFactoryControls)
			*oIsEqual = plugframe_matches_as_preset(mPlugin, mStart.data(), mStart.size());
		return compared;
	}
	if (iChunkP->fSize < 0)
	{
		*oIsEqual = false;
		return AAX_SUCCESS;
	}
	const auto* data = reinterpret_cast<const uint8_t*>(iChunkP->fData);
	auto size = static_cast<size_t>(iChunkP->fSize);
	// The factory default is what setting it gives.
	if (HasStartMark(data, size) && !mStart.empty())
	{
		data = mStart.data();
		size = mStart.size();
	}
	*oIsEqual = plugframe_matches_as_preset(mPlugin, data, size);
	return AAX_SUCCESS;
}

void PF_AAX_Parameters::RequestAnalysis(void* context)
{
	auto* const self = static_cast<PF_AAX_Parameters*>(context);
	AAX_IHostProcessorDelegate* const delegate = self->mDelegate.load(std::memory_order_acquire);
	if (delegate && self->mAnalysis)
		delegate->ForceAnalyze();
}

void PF_AAX_Parameters::RequestRender(void* context)
{
	auto* const self = static_cast<PF_AAX_Parameters*>(context);
	if (AAX_IHostProcessorDelegate* const delegate = self->mDelegate.load(std::memory_order_acquire))
		delegate->ForceProcess();
}

bool PF_AAX_Parameters::RequestTransport(void* context, bool start)
{
	AAX_ITransport* const transport = static_cast<PF_AAX_Parameters*>(context)->Transport();
	if (!transport)
		return false;
	return (start ? transport->RequestTransportStart() : transport->RequestTransportStop()) == AAX_SUCCESS;
}

AAX_Result PF_AAX_Parameters::SetCustomData(AAX_CTypeID iDataBlockID, uint32_t inDataSize, const void* iData)
{
	if (iDataBlockID == cPF_DelegateDataID)
	{
		AAX_IHostProcessorDelegate* delegate = nullptr;
		if (iData && inDataSize == sizeof(delegate))
			std::memcpy(&delegate, iData, sizeof(delegate));
		mDelegate.store(delegate, std::memory_order_release);
		return AAX_SUCCESS;
	}
	if (iDataBlockID != cPF_HostRendersDataID)
		return AAX_CMonolithicParameters::SetCustomData(iDataBlockID, inDataSize, iData);
	// The algorithm, which would take what the host changed with its next buffer, may never run.
	TakeChanges(mNextState);
	mRendersClips.store(true, std::memory_order_release);
	return AAX_SUCCESS;
}

AAX_Result PF_AAX_Parameters::GetCustomData(AAX_CTypeID iDataBlockID, uint32_t inDataSize, void* oData,
                                            uint32_t* oDataWritten) const
{
	if (iDataBlockID != cPF_PluginDataID)
		return AAX_CMonolithicParameters::GetCustomData(iDataBlockID, inDataSize, oData, oDataWritten);
	if (inDataSize != sizeof(mPlugin))
		return AAX_ERROR_INVALID_ARGUMENT;
	std::memcpy(oData, &mPlugin, sizeof(mPlugin));
	*oDataWritten = sizeof(mPlugin);
	return AAX_SUCCESS;
}
