#include "PF_AAX_HostProcessor.h"

#include <cstring>

#include "AAX_IController.h"
#include "AAX_IEffectParameters.h"
#include "PF_AAX_Ids.h"

AAX_CHostProcessor* AAX_CALLBACK PF_AAX_HostProcessor::Create()
{
	return new PF_AAX_HostProcessor();
}

const PfPlugin* PF_AAX_HostProcessor::Plugin() const
{
	const AAX_IEffectParameters* const parameters = GetEffectParameters();
	if (!parameters)
		return nullptr;
	PfPlugin* plugin = nullptr;
	uint32_t written = 0;
	if (parameters->GetCustomData(cPF_PluginDataID, sizeof(plugin), &plugin, &written) != AAX_SUCCESS ||
	    written != sizeof(plugin))
		return nullptr;
	return plugin;
}

AAX_Result PF_AAX_HostProcessor::PreAnalyze(int32_t inAudioInCount, int32_t /*iWindowSize*/)
{
	mAnalysing = false;
	const PfPlugin* const plugin = Plugin();
	if (!plugin)
		return AAX_ERROR_NULL_OBJECT;
	AAX_CSampleRate sampleRate = 0;
	const AAX_Result result = Controller()->GetSampleRate(&sampleRate);
	if (result != AAX_SUCCESS)
		return result;
	// A clip the plugin does not analyse is left so rather than failed: the run goes on.
	mAnalysing = plugframe_analysis_begin(plugin, sampleRate, static_cast<uint32_t>(inAudioInCount));
	mLeft = GetInputRange();
	return AAX_SUCCESS;
}

AAX_Result PF_AAX_HostProcessor::AnalyzeAudio(const float* const inAudioIns[], int32_t inAudioInCount,
                                              int32_t* ioWindowSize)
{
	if (!mAnalysing)
		return AAX_SUCCESS;
	// The window is always full: past the clip's end, Pro Tools fills it with silence.
	const int64_t frames = *ioWindowSize < mLeft ? *ioWindowSize : mLeft;
	mLeft -= frames;
	if (frames > 0)
		plugframe_analysis_add(Plugin(), inAudioIns, static_cast<uint32_t>(inAudioInCount),
		                       static_cast<uint32_t>(frames));
	return AAX_SUCCESS;
}

AAX_Result PF_AAX_HostProcessor::PostAnalyze()
{
	if (mAnalysing)
		plugframe_analysis_end(Plugin());
	mAnalysing = false;
	return AAX_SUCCESS;
}

AAX_Result PF_AAX_HostProcessor::RenderAudio(const float* const inAudioIns[], int32_t inAudioInCount,
                                             float* const iAudioOuts[], int32_t iAudioOutCount, int32_t* ioWindowSize)
{
	// The analysis changes nothing: what is rendered is what was there.
	const int32_t channels = inAudioInCount < iAudioOutCount ? inAudioInCount : iAudioOutCount;
	for (int32_t channel = 0; channel < channels; channel++)
	{
		if (inAudioIns[channel] != iAudioOuts[channel])
			std::memcpy(iAudioOuts[channel], inAudioIns[channel], sizeof(float) * static_cast<size_t>(*ioWindowSize));
	}
	return AAX_SUCCESS;
}
