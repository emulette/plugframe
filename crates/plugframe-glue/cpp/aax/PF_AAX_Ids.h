// The ids the glue gives Pro Tools beside the plugin's own, and the plugin's instance the data model holds by one.

#pragma once

#include "AAX.h"
#include "AAX_IEffectParameters.h"
#include "plugframe.h"

/// plugframe's state, beside the SDK's chunk of the parameters.
const AAX_CTypeID cPF_StateChunkID = 'PFst';
const int32_t cPF_ChunkVersion = 1;

/// The custom data block through which the GUI gets the Rust instance from the data model.
const AAX_CTypeID cPF_PluginDataID = 'PFpl';
// What the host processor sets, without data, as it renders clips, for the instance to leave the processing to it.
const AAX_CTypeID cPF_HostRendersDataID = 'PFhr';
// What the AudioSuite plugin's host processor sets to its delegate as it is initialized, and without data as it is torn
// down, through which the data model asks the host to analyse and to render.
const AAX_CTypeID cPF_DelegateDataID = 'PFdg';

/// The gain reduction meter, for a plugin that shows it.
const AAX_CTypeID cPF_GainReductionMeterID = 'PFgr';
/// The plugin's other meters, each the first's id plus its index.
const AAX_CTypeID cPF_FirstMeterID = 'PFm0';

/// The longest text a parameter's value, name or id takes.
constexpr size_t cPF_TextBytes = 256;

/// Whether the host has plugin's parameter at index: not a hidden one, nor a read-only one, as Pro Tools has no
/// parameter it only reads, and would automate and save one.
inline bool PF_AAX_HasParameter(const PfPlugin* plugin, uint32_t index)
{
	return (plugframe_parameter_info(plugin, index).flags & (PF_PARAMETER_READ_ONLY | PF_PARAMETER_HIDDEN)) == 0;
}

/// The Rust instance of the data model parameters; null without the data model or its instance.
inline const PfPlugin* PF_AAX_PluginOf(const AAX_IEffectParameters* parameters)
{
	if (!parameters)
		return nullptr;
	PfPlugin* plugin = nullptr;
	uint32_t written = 0;
	if (parameters->GetCustomData(cPF_PluginDataID, sizeof(plugin), &plugin, &written) != AAX_SUCCESS ||
	    written != sizeof(plugin))
		return nullptr;
	return plugin;
}
