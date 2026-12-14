// Writes the plugin's control surface page table, which Pro Tools reads from the bundle, for each of the plugin's ids,
// the analysis plugin's among them: one control a page, every parameter in the plugin's order, then the master bypass;
// and where the manifest asks, pages of the sizes a control surface shows, each parameter's group from a page of its
// own. Every parameter needs a page, automatable or not. CMake runs it as it builds the bundle, linked with the plugin's
// Rust library, which knows the parameters; it fails the build when the manifest's layouts are not the plugin's, which
// Pro Tools would not load, and when the plugin is another kind than the manifest says. A MIDI effect has no layouts:
// the manifest's are any.

#include <algorithm>
#include <array>
#include <cstdio>
#include <iterator>
#include <fstream>
#include <initializer_list>
#include <string>
#include <utility>
#include <vector>

#include "PF_AAX_Layouts.h"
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

/// text as XML character data, so that an id holding markup characters names the parameter still.
std::string Escaped(const std::string& text)
{
	std::string escaped;
	for (const char each : text)
	{
		switch (each)
		{
		case '&': escaped += "&amp;"; break;
		case '<': escaped += "&lt;"; break;
		case '>': escaped += "&gt;"; break;
		case '\'': escaped += "&apos;"; break;
		case '"': escaped += "&quot;"; break;
		default: escaped += each;
		}
	}
	return escaped;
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
	const std::vector<uint32_t> layouts = PF_AAX_Layouts();
	const bool named = std::all_of(layouts.begin(), layouts.end(),
	                               [](uint32_t layout) { return PF_AAX_IDsOf(layout) != nullptr; });
	if (cPF_Kind != PF_KIND_MIDI_EFFECT && (!named || layouts.size() != std::size(cPF_LayoutIDs)))
	{
		std::fputs("PF_AAX_PageTable: [package.metadata.plugframe.aax.layouts] does not name the plugin's LAYOUTS, each "
		           "once: give the ids of each of them, and of no other layout\n",
		           stderr);
		plugframe_free(plugin);
		return 1;
	}
	for (const PF_AAX_PairIDs& pair : PF_AAX_Pairs())
	{
		if (cPF_Effect && PF_AAX_HasPair(pair.input, pair.output))
			continue;
		std::fputs("PF_AAX_PageTable: [package.metadata.plugframe.aax.layouts] names a pair of input and output "
		           "layouts that is none of the plugin's BUSES: give the ids of only the pairs it has\n",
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
	for (const PF_AAX_PairIDs& pair : PF_AAX_Pairs())
		ids.push_back(pair.insert);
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
		out << "\t\t\t\t<Page num='" << index + 1 << "'>\n\t\t\t\t\t<ID>" << Escaped(name) << "</ID>\n\t\t\t\t</Page>\n";
	}
	out << "\t\t\t</PageTable>\n";
#if PF_AAX_GROUP_PAGES
	std::vector<std::string> names;
	for (uint32_t index = 0; index < count; index++)
	{
		std::array<char, 256> id{};
		plugframe_parameter_label(plugin, index, PF_LABEL_ID, id.data(), id.size());
		names.emplace_back(id.data());
	}
	names.emplace_back(cPF_MasterBypassID);
	std::vector<uint32_t> slots(names.size());
	// The page sizes Avid asks every plugin's page table to lay out itself; a surface of another fills pages in order.
	for (const uint32_t size : { 5u, 6u, 8u, 16u })
	{
		plugframe_aax_pages(plugin, size, slots.data(), static_cast<uint32_t>(slots.size()));
		std::vector<std::pair<uint32_t, const std::string*>> bySlot;
		for (size_t index = 0; index < names.size(); index++)
			bySlot.emplace_back(slots[index], &names[index]);
		std::sort(bySlot.begin(), bySlot.end());
		// Every page has a control: each group starts one, and the bypass the last.
		out << "\t\t\t<PageTable type='PgTL' pgsz='" << size << "'>\n";
		for (size_t at = 0; at < bySlot.size();)
		{
			const uint32_t page = bySlot[at].first / size;
			out << "\t\t\t\t<Page num='" << page + 1 << "'>\n";
			for (; at < bySlot.size() && bySlot[at].first / size == page; at++)
				out << "\t\t\t\t\t<ID>" << Escaped(*bySlot[at].second) << "</ID>\n";
			out << "\t\t\t\t</Page>\n";
		}
		out << "\t\t\t</PageTable>\n";
	}
#endif
	out << "\t\t</PTLayout>\n\t</PageTableLayouts>\n</PageTables>\n";
	plugframe_free(plugin);
	return out.good() ? 0 : 1;
}
