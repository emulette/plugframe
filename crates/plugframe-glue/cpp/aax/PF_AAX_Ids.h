// The ids the glue gives Pro Tools beside the plugin's own.

#pragma once

#include "AAX.h"

/// plugframe's state, beside the SDK's chunk of the parameters.
const AAX_CTypeID cPF_StateChunkID = 'PFst';
const int32_t cPF_ChunkVersion = 1;

/// The custom data block through which the GUI gets the Rust instance from the data model.
const AAX_CTypeID cPF_PluginDataID = 'PFpl';

/// The gain reduction meter, for a plugin that shows it.
const AAX_CTypeID cPF_GainReductionMeterID = 'PFgr';
