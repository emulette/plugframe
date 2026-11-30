// The analysis AudioSuite plugin's offline processing: Pro Tools hands each clip it analyses, clip by clip, to the
// analysis callbacks, which give it to the plugin's analysis; a render leaves the audio as it is.

#pragma once

#include "AAX_CHostProcessor.h"
#include "plugframe.h"

class PF_AAX_HostProcessor : public AAX_CHostProcessor
{
public:
	static AAX_CHostProcessor* AAX_CALLBACK Create();

	AAX_Result PreAnalyze(int32_t inAudioInCount, int32_t iWindowSize) AAX_OVERRIDE;
	AAX_Result AnalyzeAudio(const float* const inAudioIns[], int32_t inAudioInCount,
	                        int32_t* ioWindowSize) AAX_OVERRIDE;
	AAX_Result PostAnalyze() AAX_OVERRIDE;
	AAX_Result RenderAudio(const float* const inAudioIns[], int32_t inAudioInCount, float* const iAudioOuts[],
	                       int32_t iAudioOutCount, int32_t* ioWindowSize) AAX_OVERRIDE;

private:
	/// The Rust instance the data model holds, or null before it has one.
	const PfPlugin* Plugin() const;

	/// The clip under way is analysed: it began in the plugin.
	bool mAnalysing = false;
	/// The frames of the clip not yet analysed: Pro Tools fills the last window past the clip's end with silence,
	/// which is not part of it.
	int64_t mLeft = 0;
};
