// The plugin's layouts and the ids the manifest gives each, as the descriptions, the host processor and the page table
// read them, and its auxiliary outputs as the descriptions and the processing read them.

#pragma once

#include <algorithm>
#include <atomic>
#include <iterator>
#include <vector>

#include "PF_AAX_Config.h"

/// The plugin's layouts, by number.
inline std::vector<uint32_t> PF_AAX_Layouts()
{
	std::vector<uint32_t> layouts(plugframe_layouts(nullptr, 0));
	plugframe_layouts(layouts.data(), static_cast<uint32_t>(layouts.size()));
	return layouts;
}

/// The layouts of the plugin's auxiliary outputs, by number, in its order.
inline std::vector<uint32_t> PF_AAX_AuxOutputs()
{
	std::vector<uint32_t> layouts(plugframe_aux_buses(false, nullptr, 0));
	plugframe_aux_buses(false, layouts.data(), static_cast<uint32_t>(layouts.size()));
	return layouts;
}

/// Whether an auxiliary output of layout is an auxiliary output stem: Pro Tools takes only mono and stereo ones.
inline bool PF_AAX_IsAuxOutputStem(uint32_t layout)
{
	return layout == PF_LAYOUT_MONO || layout == PF_LAYOUT_STEREO;
}

/// Whether the host took every auxiliary output stem the descriptions gave it, and so gives the algorithm their
/// buffers after the main output's; false where it took none, or never asked for the descriptions in this process.
extern std::atomic<bool> gPF_AuxOutputStems;

/// The ids the manifest gives layout; null for a layout it gives none. Static, as each file has its own copy of the ids.
static inline const PF_AAX_LayoutIDs* PF_AAX_IDsOf(uint32_t layout)
{
	const auto ids = std::find_if(std::begin(cPF_LayoutIDs), std::end(cPF_LayoutIDs),
	                              [layout](const PF_AAX_LayoutIDs& each) { return each.layout == layout; });
	return ids == std::end(cPF_LayoutIDs) ? nullptr : ids;
}
