// Exercise the adapter's own parameter factory without exporting it from the bundle.
#include "PF_AAX_Parameters.cpp"

#include <cstdio>
#include <memory>

namespace
{

/// The data model with its parameters, as EffectInit adds them, without the host EffectInit asks.
class HostlessParameters : public PF_AAX_Parameters
{
public:
	void Add(AAX_IParameter* parameter) { mParameterManager.AddParameter(parameter); }
};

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

/// Whether a new instance that a host gives the state it took from an earlier new one, as Pro Tools gives its factory
/// default, starts where the plugin does, and one given it later takes it.
bool StartsPastFactoryDefault(const PfPlugin* plugin, uint32_t index, AAX_CParamID id)
{
	const double start = plugframe_parameter_normalized(plugin, index);
	const auto value = [id](const HostlessParameters& data)
	{
		double normalized = -1;
		data.GetParameterNormalizedValue(id, &normalized);
		return normalized;
	};
	HostlessParameters first;
	first.Add(MakeParameter(plugin, index, id));
	first.UpdateParameterNormalizedValue(id, 1.0 - start, AAX_eUpdateSource_Unspecified);
	uint32_t size = 0;
	first.GetChunkSize(cPF_StateChunkID, &size);
	std::vector<uint8_t> bytes(sizeof(AAX_SPlugInChunk) + size);
	auto* const chunk = reinterpret_cast<AAX_SPlugInChunk*>(bytes.data());
	chunk->fSize = static_cast<int32_t>(size);
	if (first.GetChunk(cPF_StateChunkID, chunk) != AAX_SUCCESS)
		return false;
	HostlessParameters second;
	second.Add(MakeParameter(plugin, index, id));
	second.SetChunk(cPF_StateChunkID, chunk);
	const double made = value(second);
	second.SetChunk(cPF_StateChunkID, chunk);
	const double set = value(second);
	if (made == start && set == 1.0 - start)
		return true;
	std::fprintf(stderr, "%s: a new instance starts at %g, and is then set to %g\n", id, made, set);
	return false;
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
	for (uint32_t index = 0; index < plugframe_parameter_count(plugin.get()); ++index)
	{
		if (!PF_AAX_HasParameter(plugin.get(), index) || !plugframe_parameter_info(plugin.get(), index).toggle)
			continue;
		std::array<char, cPF_TextBytes> id{};
		plugframe_parameter_label(plugin.get(), index, PF_LABEL_ID, id.data(), id.size());
		if (tested == 0 && !StartsPastFactoryDefault(plugin.get(), index, id.data()))
			return 1;
		std::unique_ptr<AAX_IParameter> parameter(MakeParameter(plugin.get(), index, id.data()));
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
	return tested == 0 ? 1 : 0;
}
