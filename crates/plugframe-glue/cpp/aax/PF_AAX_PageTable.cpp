// Writes the plugin's control surface page table, which Pro Tools reads from the bundle: one control a page, every
// parameter in the plugin's order, then the master bypass, for each of the plugin's ids, the analysis plugin's among them. Every parameter needs a page,
// automatable or not. CMake runs it as it builds the bundle, linked with the plugin's Rust library, which knows the
// parameters; it fails the build when the manifest's layouts are not the plugin's, which Pro Tools would not load, and
// when the plugin is another kind than the manifest says. A MIDI effect has no layouts: the manifest's are any.

#include <algorithm>
#include <array>
#include <cstdio>
#include <iterator>
#include <fstream>
#include <string>
#include <vector>

#include "PF_AAX_Config.h"
#include "plugframe.h"

namespace
{

/// The master bypass's id, the SDK's cDefaultMasterBypassID, which lives in its library this tool does not link.
const char* const cPF_MasterBypassID = "MasterBypassID";

/// id, a four-character code, as text.
std::string Code(AAX_CTypeID id)
{
	return std::string{ static_cast<char>(id >> 24), static_cast<char>(id >> 16), static_cast<char>(id >> 8),
		                static_cast<char>(id) };
}

} // namespace

int main(int argc, char** argv)
{
	if (argc != 2)
	{
		std::fputs("usage: PF_AAX_PageTable <output file>\n", stderr);
		return 2;
	}
	PfPlugin* const plugin = plugframe_new("AAX page table", cPF_Kind);
	if (!plugin)
	{
		std::fputs("PF_AAX_PageTable: the plugin panicked as it was made, or is another kind of plugin than "
		           "[package.metadata.plugframe] kind says, as its log says\n",
		           stderr);
		return 1;
	}
	std::vector<uint32_t> layouts(plugframe_layouts(nullptr, 0));
	plugframe_layouts(layouts.data(), static_cast<uint32_t>(layouts.size()));
	const bool named = std::all_of(layouts.begin(), layouts.end(), [](uint32_t layout) {
		return std::any_of(std::begin(cPF_LayoutIDs), std::end(cPF_LayoutIDs),
		                   [layout](const PF_AAX_LayoutIDs& ids) { return ids.layout == layout; });
	});
	if (cPF_Kind != PF_KIND_MIDI_EFFECT && (!named || layouts.size() != std::size(cPF_LayoutIDs)))
	{
		std::fputs("PF_AAX_PageTable: [package.metadata.plugframe.aax.layouts] does not name the plugin's LAYOUTS, each "
		           "once: give the ids of each of them, and of no other layout\n",
		           stderr);
		plugframe_free(plugin);
		return 1;
	}
	std::ofstream out(argv[1]);
	out << "<?xml version='1.0' encoding='US-ASCII' standalone='yes'?>\n<PageTables vers='6.4.0.89'>\n";
	out << "\t<PageTableLayouts>\n";
	std::vector<AAX_CTypeID> ids;
	for (const PF_AAX_LayoutIDs& layout : cPF_LayoutIDs)
	{
		ids.push_back(layout.insert);
#if PF_AAX_HAS_AUDIOSUITE
		ids.push_back(layout.audioSuite);
#endif
	}
#if PF_AAX_HAS_ANALYSIS
	ids.push_back(cPF_PlugInID_Analysis);
#endif
	for (const AAX_CTypeID id : ids)
		out << "\t\t<Plugin manID='" << Code(cPF_ManufacturerID) << "' prodID='" << Code(cPF_ProductID)
		    << "' plugID='" << Code(id) << "'>\n\t\t\t<Layout>PlugframeLayout</Layout>\n\t\t</Plugin>\n";
	out << "\t\t<PTLayout name='PlugframeLayout'>\n\t\t\t<PageTable type='Av18' pgsz='24'/>\n";
	out << "\t\t\t<PageTable type='PgTL' pgsz='1'>\n";
	const uint32_t count = plugframe_parameter_count(plugin);
	for (uint32_t index = 0; index <= count; index++)
	{
		std::array<char, 256> id{};
		if (index < count)
			plugframe_parameter_label(plugin, index, PF_LABEL_ID, id.data(), id.size());
		const std::string name = index < count ? std::string(id.data()) : std::string(cPF_MasterBypassID);
		out << "\t\t\t\t<Page num='" << index + 1 << "'>\n\t\t\t\t\t<ID>" << name << "</ID>\n\t\t\t\t</Page>\n";
	}
	out << "\t\t\t</PageTable>\n\t\t</PTLayout>\n\t</PageTableLayouts>\n</PageTables>\n";
	plugframe_free(plugin);
	return out.good() ? 0 : 1;
}
