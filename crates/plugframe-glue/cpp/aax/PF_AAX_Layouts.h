// The plugin's layouts and the ids the manifest gives each, as the descriptions, the host processor and the page table
// read them.

#pragma once

#include <algorithm>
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

/// The ids the manifest gives layout; null for a layout it gives none.
inline const PF_AAX_LayoutIDs* PF_AAX_IDsOf(uint32_t layout)
{
	const auto ids = std::find_if(std::begin(cPF_LayoutIDs), std::end(cPF_LayoutIDs),
	                              [layout](const PF_AAX_LayoutIDs& each) { return each.layout == layout; });
	return ids == std::end(cPF_LayoutIDs) ? nullptr : ids;
}
