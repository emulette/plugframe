// Exercise the adapter's own parameter factory without exporting it from the bundle.
#include "PF_AAX_Parameters.cpp"

#include <cstdio>
#include <memory>

int main()
{
	std::unique_ptr<PfPlugin, decltype(&plugframe_free)> plugin(plugframe_new("AAX", cPF_Kind), plugframe_free);
	if (!plugin)
		return 1;
	uint32_t tested = 0;
	for (uint32_t index = 0; index < plugframe_parameter_count(plugin.get()); ++index)
	{
		if (!PF_AAX_HasParameter(plugin.get(), index) || !plugframe_parameter_info(plugin.get(), index).toggle)
			continue;
		std::array<char, cPF_TextBytes> id{};
		plugframe_parameter_label(plugin.get(), index, PF_LABEL_ID, id.data(), id.size());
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
