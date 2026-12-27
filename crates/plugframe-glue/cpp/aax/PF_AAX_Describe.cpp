// The plugin as Pro Tools discovers it: a version for each of its layouts, of that layout's stem in and out, with the
// ids the manifest gives the layout; an instrument's input stem is its output's, as Pro Tools lists no instrument
// without one, its input given to the plugin as none, and a MIDI effect, which passes its audio through, has a version
// for each layout the manifest names. An effect has a version too for each pair the manifest names, of one layout's
// stem in and another's out, as a mono track's insert that makes it stereo: an insert only, in no multi-mono, whose
// stems Pro Tools gives a track of the input's layout. Each version processes in the data model (the SDK's monolithic
// parameters) with the transport, and is left to Pro Tools' Dynamic Plug-In Processing as any effect is. A plugin that
// takes notes and MIDI takes them on a MIDI input of its own, and one that sends them sends them on a MIDI output, or
// on one for each it names, listed as the plugin's name and the output's; neither runs in multi-mono, whose instances
// Pro Tools need not connect to one port, except an effect that takes them, sends none and has `multi-mono = true` in
// its manifest, and nor does a plugin whose manifest has `multi-mono = false`. For a plugin with a processing
// AudioSuite plugin, each version runs offline as AudioSuite too, with the same processing, through the host processor,
// which renders each clip aligned and on for its tail. A plugin with an analysis has an analysis AudioSuite plugin in
// its place, an effect of its own, which hands the clips selected to it through the host processor and renders them
// through the processing. Each window is the plugin's editor; a plugin without one has none, and asks Pro Tools for its
// own view of the parameters. A plugin that shows its gain reduction has Pro Tools' gain reduction meter, in its mixer
// and inserts. A plugin with a key input has Pro Tools' side-chain input, a mono key, on the track and in AudioSuite.
// Each mono or stereo auxiliary output of the plugin is an auxiliary output stem of each version, which the user routes
// to a track; a plugin with one does not run in multi-mono, whose instances would each have it. Pro Tools has no
// auxiliary inputs.

#include <algorithm>
#include <array>
#include <iterator>
#include <memory>
#include <string>
#include <vector>

#include "AAX_Exception.h"
#include "AAX_ICollection.h"
#include "AAX_IComponentDescriptor.h"
#include "AAX_IEffectDescriptor.h"
#include "AAX_IPropertyMap.h"
#include "PF_AAX_Config.h"
#include "PF_AAX_GUI.h"
#include "PF_AAX_HostProcessor.h"
#include "PF_AAX_Ids.h"
#include "PF_AAX_Layouts.h"
#include "PF_AAX_Parameters.h"

std::atomic<bool> gPF_AuxOutputStems{ false };

namespace
{

/// How many meters the plugin shows besides the gain reduction's.
uint32_t MeterCount()
{
	return std::min(plugframe_meter_count(), PF_MAX_METERS);
}

/// The ids of the meters the plugin shows, in the order the algorithm's meter taps take them: the gain reduction's
/// first, for a plugin that shows it, then each of its others'.
std::vector<AAX_CTypeID> MeterIDs()
{
	std::vector<AAX_CTypeID> ids;
	if (plugframe_gain_reduction_meter())
		ids.push_back(cPF_GainReductionMeterID);
	for (uint32_t index = 0; index < MeterCount(); index++)
		ids.push_back(cPF_FirstMeterID + index);
	return ids;
}

struct FreePlugin
{
	void operator()(PfPlugin* plugin) const { plugframe_free(plugin); }
};

/// What only an instance says of the plugin, for its descriptions: one made for the asking, and nothing where none can
/// be made.
class Asked
{
public:
	/// Whether the plugin has an editor.
	bool HasEditor() const { return mPlugin && plugframe_has_editor(mPlugin.get()); }

	/// The latency an instance starts with at cPF_DeclaredSampleRate, with its input's stem in layout input and its
	/// output's in output. A MIDI effect delays no audio.
	uint32_t Latency(uint32_t input, uint32_t output) const
	{
		if (!mPlugin || cPF_Kind == PF_KIND_MIDI_EFFECT)
			return 0;
		return plugframe_latency_at(mPlugin.get(), cPF_DeclaredSampleRate, cPF_Effect ? input : PF_LAYOUT_NONE, output);
	}

	/// Has control surfaces bypass the plugin's equalizer and its dynamics by the switches it has for them, which lists it
	/// in their categories too. A host that takes no such switch is no fault of the description's.
	void AddCategoryBypasses(AAX_IEffectDescriptor& effect) const
	{
		const uint32_t count = mPlugin ? plugframe_parameter_count(mPlugin.get()) : 0;
		for (uint32_t index = 0; index < count; index++)
		{
			const uint32_t flags = plugframe_parameter_info(mPlugin.get(), index).flags;
			std::array<char, 256> id{};
			if ((flags & (PF_PARAMETER_EQUALIZER_BYPASS | PF_PARAMETER_DYNAMICS_BYPASS)) == 0 ||
			    !plugframe_parameter_label(mPlugin.get(), index, PF_LABEL_ID, id.data(), id.size()))
				continue;
			effect.AddCategoryBypassParameter(
				(flags & PF_PARAMETER_EQUALIZER_BYPASS) != 0 ? AAX_ePlugInCategory_EQ : AAX_ePlugInCategory_Dynamics,
				id.data());
		}
	}

private:
	/// The one rate a description declares a latency at, a session's most common.
	static constexpr double cPF_DeclaredSampleRate = 48000.0;

	std::unique_ptr<PfPlugin, FreePlugin> mPlugin{ plugframe_new("AAX", cPF_Kind) };
};

/// One component, for the stem of layout input in and that of output out, with the AudioSuite plugin audioSuiteID, 0 for
/// none; asked says what an instance does. It registers the render context as the SDK's monolithic parameters lay it
/// out, with the transport node, and the MIDI nodes of a plugin that takes or sends notes and MIDI.
AAX_Result DescribeComponent(AAX_IEffectDescriptor* ioDescriptor, const Asked& asked, uint32_t input, uint32_t output,
                             AAX_CTypeID plugInID, AAX_CTypeID audioSuiteID)
{
	const uint32_t shape = plugframe_shape();
	const bool takesMIDI = (shape & PF_SHAPE_MIDI_INPUT) != 0;
	const uint32_t midiOutputs = std::min(plugframe_midi_outputs(), PF_MAX_MIDI_OUTPUTS);
	const bool sendsMIDI = midiOutputs > 0;
	AAX_CheckedResult err;
	AAX_IComponentDescriptor* const component = ioDescriptor->NewComponentDescriptor();
	if (!component)
		return AAX_ERROR_NULL_OBJECT;

	// The context fields the monolithic render call expects; the ones plugframe does not use hold placeholders.
	err = component->AddPrivateData(AAX_FIELD_INDEX(AAX_SInstrumentRenderInfo, mGlobalNode), sizeof(float),
	                                AAX_ePrivateDataOptions_DefaultOptions);
	if (takesMIDI)
		err = component->AddMIDINode(AAX_FIELD_INDEX(AAX_SInstrumentRenderInfo, mInputNode),
		                             AAX_eMIDINodeType_LocalInput, cPF_Name, 0xffff);
	else
		err = component->AddPrivateData(AAX_FIELD_INDEX(AAX_SInstrumentRenderInfo, mInputNode), sizeof(float),
		                                AAX_ePrivateDataOptions_DefaultOptions);
	err = component->AddMIDINode(AAX_FIELD_INDEX(AAX_SInstrumentRenderInfo, mTransportNode),
	                             AAX_eMIDINodeType_Transport, "Transport", 0xffff);
	for (int32_t index = 0; index < kMaxAdditionalMIDINodes; index++)
	{
		const AAX_CFieldIndex field =
			index + static_cast<AAX_CFieldIndex>(offsetof(AAX_SInstrumentRenderInfo, mAdditionalInputMIDINodes) /
			                                      sizeof(void*));
		err = component->AddPrivateData(field, sizeof(float), AAX_ePrivateDataOptions_DefaultOptions);
	}
	err = component->AddAudioIn(AAX_FIELD_INDEX(AAX_SInstrumentRenderInfo, mAudioInputs));
	err = component->AddAudioOut(AAX_FIELD_INDEX(AAX_SInstrumentRenderInfo, mAudioOutputs));
	err = component->AddAudioBufferLength(AAX_FIELD_INDEX(AAX_SInstrumentRenderInfo, mNumSamples));
	// A host without auxiliary output stems refuses each, and gives no buffers for them: not an error of the
	// description.
	const std::vector<uint32_t> auxOutputs = PF_AAX_AuxOutputs();
	bool stems = !auxOutputs.empty();
	for (uint32_t index = 0; index < auxOutputs.size(); index++)
	{
		if (!PF_AAX_IsAuxOutputStem(auxOutputs[index]))
			continue;
		std::array<char, 256> name{};
		plugframe_aux_name(false, index, name.data(), name.size());
		const AAX_Result added = component->AddAuxOutputStem(
			0, static_cast<int32_t>(plugframe_aax_stem(auxOutputs[index])), name.data());
		stems = stems && added == AAX_SUCCESS;
	}
	gPF_AuxOutputStems.store(stems, std::memory_order_release);
	err = component->AddClock(AAX_FIELD_INDEX(AAX_SInstrumentRenderInfo, mClock));
	// The meters' taps, for a plugin that shows any; otherwise a placeholder.
	const std::vector<AAX_CTypeID> meters = MeterIDs();
	if (!meters.empty())
		err = component->AddMeters(AAX_FIELD_INDEX(AAX_SInstrumentRenderInfo, mMeters), meters.data(),
		                           static_cast<uint32_t>(meters.size()));
	else
		err = component->AddPrivateData(AAX_FIELD_INDEX(AAX_SInstrumentRenderInfo, mMeters), sizeof(float),
		                                AAX_ePrivateDataOptions_DefaultOptions);
	err = component->AddPrivateData(AAX_FIELD_INDEX(AAX_SInstrumentRenderInfo, mPrivateData),
	                                sizeof(AAX_SInstrumentPrivateData), AAX_ePrivateDataOptions_DefaultOptions);
	err = component->AddDataInPort(AAX_FIELD_INDEX(AAX_SInstrumentRenderInfo, mCurrentStateNum), sizeof(uint64_t));
	// The fields after the SDK's context, each registered up to the last the plugin uses.
	if (plugframe_sidechain())
		err = component->AddSideChainIn(AAX_FIELD_INDEX(PF_SRenderInfo, mSideChainP));
	else if (sendsMIDI)
		err = component->AddPrivateData(AAX_FIELD_INDEX(PF_SRenderInfo, mSideChainP), sizeof(float),
		                                AAX_ePrivateDataOptions_DefaultOptions);
	// Pro Tools hands the next plugin on the track the output added last alone, so the first, the main one, comes last.
	for (uint32_t index = midiOutputs; index-- > 0;)
	{
		// Pro Tools lists every plugin's outputs together: each is named after the plugin.
		std::string node = cPF_Name;
		std::array<char, 256> name{};
		if (plugframe_midi_output_name(index, name.data(), name.size()))
			node.append(" ").append(name.data());
		const AAX_CFieldIndex field =
			index + static_cast<AAX_CFieldIndex>(offsetof(PF_SRenderInfo, mMIDIOutputs) / sizeof(void*));
		err = component->AddMIDINode(field, AAX_eMIDINodeType_LocalOutput, node.c_str(), 0xffff);
	}

	AAX_IPropertyMap* const properties = component->NewPropertyMap();
	if (!properties)
		return AAX_ERROR_NULL_OBJECT;
	err = properties->AddProperty(AAX_eProperty_InputStemFormat, static_cast<int32_t>(plugframe_aax_stem(input)));
	err = properties->AddProperty(AAX_eProperty_OutputStemFormat, static_cast<int32_t>(plugframe_aax_stem(output)));
	err = properties->AddProperty(AAX_eProperty_CanBypass, PF_AAX_CanBypass(input, output));
	err = properties->AddProperty(AAX_eProperty_Constraint_Location, AAX_eConstraintLocationMask_DataModel);
	err = properties->AddProperty(AAX_eProperty_UsesTransport, true);
	// The first latency; an instance whose latency is another, as at another sample rate, tells it as it is made.
	const uint32_t latency = asked.Latency(input, output);
	if (latency != 0)
		err = properties->AddProperty(AAX_eProperty_LatencyContribution, static_cast<int32_t>(latency));
	// The host may route the audio past a plugin whose output is its input, a MIDI effect's in any case. One that delays
	// it does not have it so, whatever its manifest says.
	if (cPF_PassesAudio || cPF_Kind == PF_KIND_MIDI_EFFECT)
	{
		if (latency != 0)
			return AAX_ERROR_INVALID_INTERNAL_DATA;
		err = properties->AddProperty(AAX_eProperty_AlwaysBypass, true);
	}
	// Pro Tools makes a view of the parameters only when asked: a plugin without a GUI otherwise shows an empty window.
	if (!asked.HasEditor())
		err = properties->AddProperty(AAX_eProperty_UsesClientGUI, true);
	// Avid advises against multi-mono for a plugin with a MIDI input: each channel's instance has an input of its own,
	// which the user connects one by one or together, and the channels part where only some are. An effect that takes
	// notes and MIDI runs so only where its manifest asks for it in so many words.
	const bool offersWithMIDI =
		cPF_Kind == PF_KIND_MIDI_CONTROLLED_EFFECT && cPF_MultiMono == PF_AAX_MultiMono::key_true;
	if ((takesMIDI && !offersWithMIDI) || sendsMIDI || !auxOutputs.empty() ||
	    cPF_MultiMono == PF_AAX_MultiMono::key_false || input != output)
		err = properties->AddProperty(AAX_eProperty_Constraint_MultiMonoSupport, false);
	// No AAX_eProperty_Constraint_AlwaysProcess: Pro Tools stops a chain once its output has been silent a while, and
	// Track Commit splits its render into clips there; one plugin that always processes keeps its whole chain going,
	// and the render in one clip. The chain's output, a delay or a tail still sounding included, keeps it processing
	// until then; in playback, the block after the stop, whose position has jumped, starts over (`Block::starts_over`).
	err = properties->AddProperty(AAX_eProperty_ManufacturerID, static_cast<int32_t>(cPF_ManufacturerID));
	err = properties->AddProperty(AAX_eProperty_ProductID, static_cast<int32_t>(cPF_ProductID));
	err = properties->AddProperty(AAX_eProperty_PlugInID_Native, static_cast<int32_t>(plugInID));
#if PF_AAX_HAS_AUDIOSUITE
	if (audioSuiteID != 0)
		err = properties->AddProperty(AAX_eProperty_PlugInID_AudioSuite, static_cast<int32_t>(audioSuiteID));
#else
	static_cast<void>(audioSuiteID);
#endif
	// The older plugins' inserts whose instances become this version's, listed in static storage. A host that does not
	// take the list has the plugin all the same.
	for (const PF_AAX_ReplacedInserts& replaced : cPF_ReplacedInserts)
		if (replaced.count != 0 && replaced.insert == plugInID)
			static_cast<void>(properties->AddPropertyWithIDArray(AAX_eProperty_Deprecated_Native_Plugin_List,
			                                                     cPF_ReplacedIDs + replaced.first, replaced.count));
	err = component->AddProcessProc_Native(AAX_CMonolithicParameters::StaticRenderAudio, properties);
	err = ioDescriptor->AddComponent(component);
	return err;
}

#if PF_AAX_HAS_AUDIOSUITE || PF_AAX_HAS_ANALYSIS
/// Adds the properties the manifest gives the plugin's AudioSuite plugin to its effect's.
AAX_Result AddAudioSuiteProperties(AAX_IPropertyMap& properties)
{
	AAX_CheckedResult err;
	for (const AAX_EProperty* property = cPF_AudioSuiteProperties; *property != AAX_eProperty_NoID; property++)
		err = properties.AddProperty(*property, true);
	return err;
}
#endif

#if PF_AAX_HAS_ANALYSIS
/// The analysis AudioSuite plugin, the plugin's one AudioSuite plugin: clips of as many channels as one of the plugin's
/// layouts, analysed by its Analyze button (the host enables the button only for an optional analysis; Pro Tools'
/// Render does not analyse first), without handles, so that only the clip itself is analysed, and rendered through the
/// processing; its data model and window are the plugin's. Pro Tools shows any AudioSuite plugin's Render button, so the
/// analysis plugin renders as a processing one does.
AAX_Result DescribeAnalysis(AAX_ICollection* outCollection, const Asked& asked)
{
	AAX_CheckedResult err;
	AAX_IEffectDescriptor* const effect = outCollection->NewDescriptor();
	if (!effect)
		return AAX_ERROR_NULL_OBJECT;
	AAX_IPropertyMap* const properties = effect->NewPropertyMap();
	if (!properties)
		return AAX_ERROR_NULL_OBJECT;
	err = properties->AddProperty(AAX_eProperty_ManufacturerID, static_cast<int32_t>(cPF_ManufacturerID));
	err = properties->AddProperty(AAX_eProperty_ProductID, static_cast<int32_t>(cPF_ProductID));
	err = properties->AddProperty(AAX_eProperty_PlugInID_AudioSuite, static_cast<int32_t>(cPF_PlugInID_Analysis));
	// The analysis effect has its own descriptor but the same editor and transport requests as the insert.
	if (plugframe_requests_transport())
		err = properties->AddProperty(AAX_eProperty_UsesTransportControl, true);
	// As many channels as the widest layout: Pro Tools gives a clip as many as it has, up to these, and no stem.
	uint32_t channels = 0;
	for (const uint32_t layout : PF_AAX_Layouts())
		channels = std::max(channels, plugframe_layout_channels(layout));
	err = properties->AddProperty(AAX_eProperty_NumberOfInputs, static_cast<int32_t>(channels));
	err = properties->AddProperty(AAX_eProperty_NumberOfOutputs, static_cast<int32_t>(channels));
#if PF_AAX_ANALYSIS_REQUIRED
	err = properties->AddProperty(AAX_eProperty_RequiresAnalysis, true);
#else
	err = properties->AddProperty(AAX_eProperty_OptionalAnalysis, true);
#endif
	err = properties->AddProperty(AAX_eProperty_DisableHandles, true);
	if (cPF_HiddenInMenus)
		err = properties->AddProperty(AAX_eProperty_ShowInMenus, false);
	// Named and listed as the plugin is, with a preview; its render reads each window's input ahead by the processing's
	// latency.
	err = properties->AddProperty(AAX_eProperty_UsesRandomAccess, true);
	err = AddAudioSuiteProperties(*properties);
	err = effect->AddName(cPF_Name);
	for (const char* const* name = cPF_ShortNames; *name; name++)
		err = effect->AddName(*name);
	err = effect->AddCategory(cPF_Category);
	asked.AddCategoryBypasses(*effect);
	err = effect->AddResourceInfo(AAX_eResourceType_PageTable, "PF_Pages.xml");
	err = effect->AddProcPtr(reinterpret_cast<void*>(PF_AAX_Parameters::Create), kAAX_ProcPtrID_Create_EffectParameters);
	err = effect->AddProcPtr(reinterpret_cast<void*>(PF_AAX_HostProcessor::Create), kAAX_ProcPtrID_Create_HostProcessor);
	if (asked.HasEditor())
		err = effect->AddProcPtr(reinterpret_cast<void*>(PF_AAX_GUI::Create), kAAX_ProcPtrID_Create_EffectGUI);
	err = effect->SetProperties(properties);
	err = outCollection->AddEffect(cPF_AnalysisEffectID, effect);
	return err;
}
#endif

} // namespace

AAX_Result GetEffectDescriptions(AAX_ICollection* outCollection)
{
	AAX_CheckedResult err;
	AAX_IEffectDescriptor* const effect = outCollection->NewDescriptor();
	if (!effect)
		return AAX_ERROR_NULL_OBJECT;

	const Asked asked;
	err = effect->AddName(cPF_Name);
	for (const char* const* name = cPF_ShortNames; *name; name++)
		err = effect->AddName(*name);
	err = effect->AddCategory(cPF_Category);
	asked.AddCategoryBypasses(*effect);
	err = effect->AddResourceInfo(AAX_eResourceType_PageTable, "PF_Pages.xml");
	// The manifest names the layouts too, as the build cannot know the plugin's: a plugin whose layouts are not the
	// manifest's is not described. A MIDI effect has none of its own: its audio passes through in the manifest's.
	std::vector<uint32_t> layouts;
	if (cPF_Kind == PF_KIND_MIDI_EFFECT)
		for (const PF_AAX_LayoutIDs& ids : cPF_LayoutIDs)
			layouts.push_back(ids.layout);
	else
		layouts = PF_AAX_Layouts();
	if (layouts.size() != std::size(cPF_LayoutIDs))
		return AAX_ERROR_INVALID_INTERNAL_DATA;
	for (const uint32_t layout : layouts)
	{
		const PF_AAX_LayoutIDs* const ids = PF_AAX_IDsOf(layout);
		if (!ids)
			return AAX_ERROR_INVALID_INTERNAL_DATA;
		err = DescribeComponent(effect, asked, layout, layout, ids->insert, ids->audioSuite);
	}
	// A pair is an effect's, and one of the plugin's: a manifest's pair the plugin does not have is not described.
	for (const PF_AAX_PairIDs& pair : PF_AAX_Pairs())
	{
		if (!cPF_Effect || !PF_AAX_HasPair(pair.input, pair.output))
			return AAX_ERROR_INVALID_INTERNAL_DATA;
		err = DescribeComponent(effect, asked, pair.input, pair.output, pair.insert, 0);
	}
	err = effect->AddProcPtr(reinterpret_cast<void*>(PF_AAX_Parameters::Create), kAAX_ProcPtrID_Create_EffectParameters);
	if (asked.HasEditor())
		err = effect->AddProcPtr(reinterpret_cast<void*>(PF_AAX_GUI::Create), kAAX_ProcPtrID_Create_EffectGUI);
	// The transport state notifications, which alone say whether Pro Tools records or is ready to.
	AAX_IPropertyMap* const properties = effect->NewPropertyMap();
	if (!properties)
		return AAX_ERROR_NULL_OBJECT;
	err = properties->AddProperty(AAX_eProperty_ObservesTransportState, true);
	if (plugframe_requests_transport())
		err = properties->AddProperty(AAX_eProperty_UsesTransportControl, true);
	if (cPF_HiddenInMenus)
		err = properties->AddProperty(AAX_eProperty_ShowInMenus, false);
#if PF_AAX_HAS_AUDIOSUITE
	// AudioSuite renders through the host processor, which reads ahead by the latency: Pro Tools compensates no host
	// processor's latency. Without handles it lengthens the clip by the tail, as Pro Tools renders past the selection
	// by itself only into the handle after it. With handles, as Pro Tools has them by default, it keeps the clip's
	// length: Pro Tools takes an output longer than the input, the handles' range included, as that range stretched,
	// and moves the rendered clip ahead and shortens what shows of it in proportion, cutting its start. The algorithm,
	// which the versions' AudioSuite ids name too, processes as an insert's until the host processor renders a clip,
	// and lets the audio pass from then on, so that the clip is processed once however the host combines the two. An
	// AudioSuite instance tells the host a latency of 0, as another would have it shift the aligned render again.
	err = effect->AddProcPtr(reinterpret_cast<void*>(PF_AAX_HostProcessor::Create), kAAX_ProcPtrID_Create_HostProcessor);
	err = properties->AddProperty(AAX_eProperty_UsesRandomAccess, true);
#if PF_AAX_DISABLE_HANDLES
	err = properties->AddProperty(AAX_eProperty_DisableHandles, true);
#endif
	err = AddAudioSuiteProperties(*properties);
#endif
	if (plugframe_sidechain())
		err = properties->AddProperty(AAX_eProperty_SupportsSideChainInput, true);
	err = effect->SetProperties(properties);
	if (plugframe_gain_reduction_meter())
	{
		AAX_IPropertyMap* const meter = effect->NewPropertyMap();
		if (!meter)
			return AAX_ERROR_NULL_OBJECT;
		err = meter->AddProperty(AAX_eProperty_Meter_Type, AAX_eMeterType_CLGain);
		err = meter->AddProperty(AAX_eProperty_Meter_Orientation, AAX_eMeterOrientation_TopRight);
		err = effect->AddMeterDescription(cPF_GainReductionMeterID, "Gain Reduction", meter);
	}
	for (uint32_t index = 0; index < MeterCount(); index++)
	{
		PfMeter shown{ AAX_eMeterType_Other, AAX_eMeterOrientation_Default, AAX_eMeterBallisticType_Host };
		std::array<char, 256> name{};
		plugframe_meter(index, &shown, name.data(), name.size());
		AAX_IPropertyMap* const meter = effect->NewPropertyMap();
		if (!meter)
			return AAX_ERROR_NULL_OBJECT;
		err = meter->AddProperty(AAX_eProperty_Meter_Type, static_cast<AAX_CPropertyValue>(shown.kind));
		err = meter->AddProperty(AAX_eProperty_Meter_Orientation, static_cast<AAX_CPropertyValue>(shown.orientation));
		err = meter->AddProperty(AAX_eProperty_Meter_Ballistics, static_cast<AAX_CPropertyValue>(shown.ballistics));
		err = effect->AddMeterDescription(cPF_FirstMeterID + index, name.data(), meter);
	}
	err = outCollection->AddEffect(cPF_EffectID, effect);
#if PF_AAX_HAS_ANALYSIS
	err = DescribeAnalysis(outCollection, asked);
#endif

	err = outCollection->SetManufacturerName(cPF_Vendor);
	err = outCollection->AddPackageName(cPF_Name);
	err = outCollection->SetPackageVersion(cPF_PackageVersion);
	return err;
}
