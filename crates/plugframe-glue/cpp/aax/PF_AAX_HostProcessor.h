// The analysis AudioSuite plugin's offline processing: Pro Tools hands each clip it analyses, clip by clip, to the
// analysis callbacks, which give it to the plugin's analysis. A render leaves the audio as it is, or, for an analysis
// AudioSuite plugin that renders through the processing too, processes each clip from a fresh start, aligned with it.

#pragma once

#include "AAX_CHostProcessor.h"
#include "PF_AAX_Config.h"
#include "plugframe.h"

class PF_AAX_HostProcessor : public AAX_CHostProcessor
{
public:
	static AAX_CHostProcessor* AAX_CALLBACK Create();

	AAX_Result PreAnalyze(int32_t inAudioInCount, int32_t iWindowSize) AAX_OVERRIDE;
	AAX_Result AnalyzeAudio(const float* const inAudioIns[], int32_t inAudioInCount,
	                        int32_t* ioWindowSize) AAX_OVERRIDE;
	AAX_Result PostAnalyze() AAX_OVERRIDE;
#if PF_AAX_ANALYSIS_RENDERS
	AAX_Result PreRender(int32_t inAudioInCount, int32_t iAudioOutCount, int32_t iWindowSize) AAX_OVERRIDE;
#endif
	AAX_Result RenderAudio(const float* const inAudioIns[], int32_t inAudioInCount, float* const iAudioOuts[],
	                       int32_t iAudioOutCount, int32_t* ioWindowSize) AAX_OVERRIDE;

private:
	/// The Rust instance the data model holds, or null before it has one.
	const PfPlugin* Plugin() const;
#if PF_AAX_ANALYSIS_RENDERS
	/// The clip as the Rust side reads it: the host's audio from the timeline, through the render's input buffers.
	static uint32_t Read(void* context, int64_t location, uint32_t frames, float* const* channels);
#endif

	/// The clip under way is analysed: it began in the plugin.
	bool mAnalysing = false;
	/// The frames of the clip not yet analysed: Pro Tools fills the last window past the clip's end with silence,
	/// which is not part of it.
	int64_t mLeft = 0;
#if PF_AAX_ANALYSIS_RENDERS
	/// The window being rendered: its input buffers, which the host reads the clip into, and its channels.
	const float* const* mInputs = nullptr;
	int32_t mInputCount = 0;
	int32_t mChannels = 0;
#endif
};
