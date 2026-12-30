// Exercise the adapter's own parameter factory without exporting it from the bundle.
#include "plugframe.h"

namespace
{

/// Whether the plugin's save fails, as one that panics.
bool gSaveFails = false;

PfBytes SaveOrFail(const PfPlugin* plugin, bool preset)
{
	return gSaveFails ? PfBytes{ nullptr, 0 } : plugframe_save(plugin, preset);
}

} // namespace

#define plugframe_save SaveOrFail
#include "PF_AAX_Parameters.cpp"
#undef plugframe_save

#include <cmath>
#include <cstdio>
#include <limits>
#include <memory>

namespace
{

/// The data model with its parameters, as EffectInit adds them, without the host EffectInit asks.
class HostlessParameters : public PF_AAX_Parameters
{
public:
	void Add(AAX_IParameter* parameter) { mParameterManager.AddParameter(parameter); }
	using PF_AAX_Parameters::Synchronize;
};

/// A new instance as Pro Tools makes one, with the parameter at index, which it calls id, and the bypass: each set to
/// the default the instance gives, and the parameter's changes kept for the audio, as an insert's are, unless told.
class NewInsert : public HostlessParameters
{
public:
	NewInsert(const PfPlugin* plugin, uint32_t index, AAX_CParamID id, bool withAudio = true)
		: mIndex(index)
		, mId(id)
	{
		AAX_IParameter* const parameter = MakeParameter(plugin, index, id);
		Add(parameter);
		Add(MakeBypass(true));
		if (withAudio)
			Synchronize(index, *parameter);
		double start = 0;
		GetParameterDefaultNormalizedValue(id, &start);
		Set(start);
		Bypass(false);
	}

	/// The host sets the parameter, or its bypass.
	void Set(double normalized) { UpdateParameterNormalizedValue(mId, normalized, AAX_eUpdateSource_Unspecified); }
	void Bypass(bool bypassed)
	{
		UpdateParameterNormalizedValue(cDefaultMasterBypassID, bypassed ? 1.0 : 0.0, AAX_eUpdateSource_Unspecified);
	}

	/// The parameter, as the host shows it and as the processing has it.
	double Shown() const { return Normalized(mId); }
	double Processed() const { return plugframe_parameter_normalized(PF_AAX_PluginOf(this), mIndex); }
	/// Whether the host shows the bypass on, and whether the processing is bypassed.
	bool ShowsBypass() const { return Normalized(cDefaultMasterBypassID) != 0.0; }
	bool ProcessesBypass() const
	{
		const PfPlugin* const plugin = PF_AAX_PluginOf(this);
		return plugframe_parameter_value(plugin, plugframe_parameter_count(plugin)) != 0.0;
	}

	/// The chunk called chunkID, plugframe's unless told, as the host takes it, header and all; empty where it is given
	/// none.
	std::vector<uint8_t> Take(AAX_CTypeID chunkID = cPF_StateChunkID) const
	{
		uint32_t size = 0;
		if (GetChunkSize(chunkID, &size) != AAX_SUCCESS)
			return {};
		std::vector<uint8_t> bytes(offsetof(AAX_SPlugInChunk, fData) + size);
		auto* const chunk = reinterpret_cast<AAX_SPlugInChunk*>(bytes.data());
		chunk->fSize = static_cast<int32_t>(size);
		chunk->fChunkID = chunkID;
		return GetChunk(chunkID, chunk) == AAX_SUCCESS ? bytes : std::vector<uint8_t>{};
	}

	void Give(const std::vector<uint8_t>& chunk)
	{
		const auto* const given = reinterpret_cast<const AAX_SPlugInChunk*>(chunk.data());
		SetChunk(given->fChunkID, given);
	}

	bool Equals(const std::vector<uint8_t>& chunk) const
	{
		AAX_CBoolean equal = false;
		CompareActiveChunk(reinterpret_cast<const AAX_SPlugInChunk*>(chunk.data()), &equal);
		return equal != 0;
	}

	void Tell(AAX_CTypeID notification) { NotificationReceived(notification, nullptr, 0); }

private:
	double Normalized(AAX_CParamID id) const
	{
		double normalized = -1;
		GetParameterNormalizedValue(id, &normalized);
		return normalized;
	}

	uint32_t mIndex;
	AAX_CParamID mId;
};

/// Whether holds, naming on stderr what does not.
bool Check(bool holds, const char* what)
{
	if (!holds)
		std::fprintf(stderr, "%s\n", what);
	return holds;
}

/// The chunk an earlier new instance gave under another saved default: chunk, whose values are not the plugin's now,
/// marked as a first one.
std::vector<uint8_t> AsFactoryDefault(std::vector<uint8_t> chunk)
{
	chunk.insert(chunk.end(), cPF_StartMark.begin(), cPF_StartMark.end());
	reinterpret_cast<AAX_SPlugInChunk*>(chunk.data())->fSize += static_cast<int32_t>(cPF_StartMark.size());
	return chunk;
}

/// Whether a host that sets each parameter to its default, as Pro Tools does after EffectInit, leaves it where the
/// plugin starts, and then learns the default the parameter has.
bool StartsAtPluginValues(const PfPlugin* plugin)
{
	HostlessParameters data;
	for (uint32_t index = 0; index < plugframe_parameter_count(plugin); ++index)
	{
		if (!PF_AAX_HasParameter(plugin, index))
			continue;
		std::array<char, cPF_TextBytes> id{};
		plugframe_parameter_label(plugin, index, PF_LABEL_ID, id.data(), id.size());
		AAX_IParameter* const parameter = MakeParameter(plugin, index, id.data());
		data.Add(parameter);
		double start = 0;
		double fallback = 0;
		data.GetParameterDefaultNormalizedValue(id.data(), &start);
		data.UpdateParameterNormalizedValue(id.data(), start, AAX_eUpdateSource_Unspecified);
		data.GetParameterDefaultNormalizedValue(id.data(), &fallback);
		if (start != plugframe_parameter_normalized(plugin, index) || fallback != parameter->GetNormalizedDefaultValue())
		{
			std::fprintf(stderr, "%s: the host starts at %g, then takes %g for the default\n", id.data(), start, fallback);
			return false;
		}
	}
	return true;
}

/// Whether an instance given the chunk the host took from an earlier new one, as Pro Tools gives its factory default,
/// starts where the plugin does, and one given any other chunk takes it.
bool StartsPastFactoryDefault(const PfPlugin* plugin, uint32_t index, AAX_CParamID id)
{
	const double start = plugframe_parameter_normalized(plugin, index);
	const double other = 1.0 - start;
	NewInsert changed(plugin, index, id);
	changed.Set(other);
	const std::vector<uint8_t> own = changed.Take();
	const std::vector<uint8_t> old = AsFactoryDefault(own);

	NewInsert first(plugin, index, id);
	const std::vector<uint8_t> given = first.Take();
	const std::vector<uint8_t> later = first.Take();
	NewInsert opened(plugin, index, id);
	opened.Tell(AAX_eNotificationEvent_SessionBeingOpened);
	const auto marked = [](const std::vector<uint8_t>& chunk) { return HasStartMark(chunk.data(), chunk.size()); };
	bool right = Check(marked(given), "a new instance's first chunk stands for no start");
	right = Check(marked(opened.Take()), "a session's word before it takes the first chunk's mark") && right;
	right = Check(!marked(later), "a later chunk, as a copied insert's, stands for the start") && right;
	right = Check(!marked(own), "a first chunk of values the user changed stands for the start") && right;

	NewInsert second(plugin, index, id);
	// Once for the instance and again, as a host may.
	for (int time = 0; time < 2; ++time)
	{
		second.Give(old);
		right = Check(second.Shown() == start && second.Processed() == start,
		              "an instance given the factory default starts at an older default") && right;
	}
	right = Check(second.Equals(old), "the factory default just set compares as changed") && right;
	second.Give(own);
	right = Check(second.Shown() == other && second.Processed() == other, "a chunk's own values are not taken") && right;
	return right;
}

/// Whether an instance given both chunks the host took from an earlier new one, the SDK's and then plugframe's, compares
/// equal to each, also once it is given a copied insert's after them, and not to both once a parameter is moved.
bool ComparesWithBothFactoryDefaults(const PfPlugin* plugin, uint32_t index, AAX_CParamID id)
{
	const double start = plugframe_parameter_normalized(plugin, index);
	NewInsert changed(plugin, index, id);
	AAX_CTypeID controls = 0;
	bool right = changed.GetChunkIDFromIndex(0, &controls) == AAX_SUCCESS;
	const std::vector<uint8_t> startValues = changed.Take(controls);
	changed.Take();
	const std::vector<uint8_t> startState = changed.Take();
	changed.Set(1.0 - start);
	const std::vector<uint8_t> values = changed.Take(controls);
	const std::vector<uint8_t> own = changed.Take();
	const std::vector<uint8_t> state = AsFactoryDefault(own);

	NewInsert insert(plugin, index, id);
	insert.Give(values);
	right = Check(insert.Equals(values), "values given alone compare as changed") && right;
	insert.Give(state);
	const auto equal = [&] { return insert.Equals(values) && insert.Equals(state); };
	right = Check(equal(), "a new insert compares as changed from the factory default") && right;
	insert.Give(startValues);
	insert.Give(startState);
	right = Check(equal(), "a copied insert's chunks have the factory default forgotten") && right;
	insert.Set(1.0 - start);
	right = Check(!equal(), "an insert moved to an older default compares as the factory default") && right;

	// An insert made at the older default, whose values are the factory default's to the byte.
	insert.Give(values);
	insert.Give(own);
	right = Check(insert.Equals(values) && insert.Equals(own), "a copy of an older insert compares as changed") && right;
	insert.Set(start);
	right = Check(!insert.Equals(own), "a copy of an older insert compares as itself once moved") && right;

	// The values before a chunk of its own are a session's or a copy's.
	NewInsert opened(plugin, index, id);
	opened.Give(values);
	opened.Give(own);
	opened.Set(start);
	right = Check(!opened.Equals(values), "a session's values stand for the start") && right;
	return right;
}

/// Whether what the host set while it did not run the insert is in the chunk it takes and compares, and is left for the
/// audio.
bool SavesWhatTheAudioHasYetToTake(const PfPlugin* plugin, uint32_t index, AAX_CParamID id)
{
	NewInsert insert(plugin, index, id);
	const double start = insert.Processed();
	const std::vector<uint8_t> before = insert.Take();
	insert.Set(1.0 - start);
	const std::vector<uint8_t> after = insert.Take();
	NewInsert restored(plugin, index, id);
	restored.Give(after);
	bool right = Check(restored.Processed() == 1.0 - start, "a change the audio has yet to take is not saved");
	right = Check(insert.Equals(after) && !insert.Equals(before), "the comparison misses such a change") && right;
	right = Check(insert.Processed() == start, "saving gave the processing the change ahead of its audio") && right;
	return right;
}

/// Whether the bypass of the host and of the processing are one after a chunk: the host's where settings are pasted,
/// and the saved one where a session opens, whether the host sets its own before the chunk or after it.
bool KeepsTheHostsBypass(const PfPlugin* plugin, uint32_t index, AAX_CParamID id)
{
	NewInsert from(plugin, index, id);
	from.Take();
	const std::vector<uint8_t> off = from.Take();
	from.Bypass(true);
	const std::vector<uint8_t> on = from.Take();
	const auto is = [](const NewInsert& insert, bool bypassed)
	{ return insert.ShowsBypass() == bypassed && insert.ProcessesBypass() == bypassed; };
	bool right = true;
	// An insert, and an AudioSuite instance whose host processor renders.
	for (const bool clips : { false, true })
	{
		NewInsert plain(plugin, index, id);
		NewInsert bypassed(plugin, index, id);
		bypassed.Bypass(true);
		if (clips)
		{
			plain.SetCustomData(cPF_HostRendersDataID, 0, nullptr);
			bypassed.SetCustomData(cPF_HostRendersDataID, 0, nullptr);
			right = Check(is(bypassed, true), "a bypass set before the first render does not reach it") && right;
			bypassed.Bypass(false);
			right = Check(is(bypassed, false), "a bypass set between renders does not reach the next") && right;
			bypassed.Bypass(true);
		}
		plain.Give(on);
		right = Check(is(plain, false), "a bypassed insert's settings bypass the one they are pasted to") && right;
		bypassed.Give(off);
		right = Check(is(bypassed, true), "pasted settings take the bypass off") && right;
	}
	NewInsert before(plugin, index, id);
	before.Bypass(true);
	before.Tell(AAX_eNotificationEvent_SessionBeingOpened);
	before.Give(on);
	right = Check(is(before, true), "a session's bypass set before its chunk is lost") && right;
	NewInsert alone(plugin, index, id);
	alone.Tell(AAX_eNotificationEvent_SessionBeingOpened);
	// The factory default may come between the word and the session's chunk.
	alone.Give(AsFactoryDefault(off));
	alone.Give(on);
	right = Check(is(alone, true), "a session's bypass in its chunk alone is lost") && right;
	alone.Give(off);
	alone.Bypass(false);
	alone.Give(on);
	right = Check(!alone.ShowsBypass(), "the session's word outlasts its chunk") && right;
	return right;
}

/// Whether neither chunk of an insert whose continuous parameter at index the host gives back as the float beside its
/// own, as Pro Tools does with a value about halfway between two, compares as changed, and both do once it is moved.
bool ComparesPastWhatAFloatLoses(const PfPlugin* plugin, uint32_t index, AAX_CParamID id)
{
	AAX_CTypeID controls = 0;
	NewInsert insert(plugin, index, id, false);
	bool right = insert.GetChunkIDFromIndex(0, &controls) == AAX_SUCCESS;
	for (const double value : { 0.3, 0.45, 0.7 })
	{
		insert.Set(value);
		const std::vector<uint8_t> state = insert.Take();
		const std::vector<uint8_t> values = insert.Take(controls);
		const auto own = static_cast<float>(plugframe_parameter_to_plain(plugin, index, value));
		const float beside = std::nextafter(own, std::numeric_limits<float>::infinity());
		insert.Set(plugframe_parameter_to_normalized(plugin, index, beside));
		right = Check(insert.Equals(state), "a state compares as changed by what a float loses") && right;
		right = Check(insert.Equals(values), "the values compare as changed by what a float loses") && right;
		insert.Set(value - 0.25);
		right = Check(!insert.Equals(state), "a state misses a parameter moved") && right;
		right = Check(!insert.Equals(values), "the values miss a parameter moved") && right;
	}
	if (!right)
		std::fprintf(stderr, "%s\n", id);
	return right;
}

/// Whether a save that fails is an error to the host, which then keeps no empty chunk.
bool TellsOfAFailedSave(const PfPlugin* plugin, uint32_t index, AAX_CParamID id)
{
	NewInsert insert(plugin, index, id);
	insert.Take();
	gSaveFails = true;
	uint32_t size = 0;
	const AAX_Result sized = insert.GetChunkSize(cPF_StateChunkID, &size);
	AAX_SPlugInChunk chunk{};
	const AAX_Result taken = insert.GetChunk(cPF_StateChunkID, &chunk);
	gSaveFails = false;
	return Check(sized != AAX_SUCCESS && taken != AAX_SUCCESS, "a failed save gives the host a chunk");
}

} // namespace

int main()
{
	std::unique_ptr<PfPlugin, decltype(&plugframe_free)> plugin(plugframe_new("AAX", cPF_Kind), plugframe_free);
	if (!plugin)
		return 1;
	if (!StartsAtPluginValues(plugin.get()))
		return 1;
	uint32_t tested = 0;
	bool insertsTested = false;
	for (uint32_t index = 0; index < plugframe_parameter_count(plugin.get()); ++index)
	{
		if (!PF_AAX_HasParameter(plugin.get(), index))
			continue;
		std::array<char, cPF_TextBytes> id{};
		plugframe_parameter_label(plugin.get(), index, PF_LABEL_ID, id.data(), id.size());
		const PfParameterInfo info = plugframe_parameter_info(plugin.get(), index);
		if (info.steps == 0 && !info.toggle && info.in_presets && (info.flags & PF_PARAMETER_READ_ONLY) == 0 &&
		    !ComparesPastWhatAFloatLoses(plugin.get(), index, id.data()))
			return 1;
		if (!info.toggle)
			continue;
		std::unique_ptr<AAX_IParameter> parameter(MakeParameter(plugin.get(), index, id.data()));
		// An insert's processing takes an automatable parameter's changes with the audio.
		if (!insertsTested && parameter->Automatable())
		{
			insertsTested = true;
			bool right = StartsPastFactoryDefault(plugin.get(), index, id.data());
			right = ComparesWithBothFactoryDefaults(plugin.get(), index, id.data()) && right;
			right = SavesWhatTheAudioHasYetToTake(plugin.get(), index, id.data()) && right;
			right = KeepsTheHostsBypass(plugin.get(), index, id.data()) && right;
			right = TellsOfAFailedSave(plugin.get(), index, id.data()) && right;
			if (!right)
				return 1;
		}
		for (double value : { 0.0, 0.25, 0.5, 0.75, 1.0, 0.25 })
		{
			parameter->UpdateNormalizedValue(value);
			plugframe_set_normalized(plugin.get(), index, value, false);
			if (parameter->GetNormalizedValue() != plugframe_parameter_normalized(plugin.get(), index))
			{
				std::fprintf(stderr, "%s: the AAX switch and the processor disagree at %g\n", id.data(), value);
				return 1;
			}
		}
		++tested;
	}
	std::printf("AAX switches checked: %u\n", tested);
	return insertsTested ? 0 : 1;
}
