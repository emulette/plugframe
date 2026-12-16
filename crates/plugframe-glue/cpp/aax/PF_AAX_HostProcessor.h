// An AudioSuite plugin's offline processing, the processing one's and the analysis one's: Pro Tools hands each clip the
// analysis plugin analyses, clip by clip, to the analysis callbacks, which give it to the plugin's analysis. A
// processing AudioSuite plugin's clips are in its stem's layout. The analysis plugin takes clips of any of the plugin's
// layouts, and Pro Tools tells a clip's channels and not its stem: the clip is in the plugin's first layout of as many
// channels. The channels come in the layout's stem's order. A render processes each clip from a fresh start, aligned
// with it, and goes on past its end for the plugin's tail, over silence.

#pragma once

#include <array>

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
	AAX_Result PreRender(int32_t inAudioInCount, int32_t iAudioOutCount, int32_t iWindowSize) AAX_OVERRIDE;
	AAX_Result RenderAudio(const float* const inAudioIns[], int32_t inAudioInCount, float* const iAudioOuts[],
	                       int32_t iAudioOutCount, int32_t* ioWindowSize) AAX_OVERRIDE;

protected:
	/// The rendered clip ends the plugin's tail after the selection's end: the render reads ahead by the latency, which
	/// the tail does not count. An infinite tail does not lengthen it. Spike: it starts the plugin's head before the
	/// selection's start.
	AAX_Result TranslateOutputBounds(int64_t iSrcStart, int64_t iSrcEnd, int64_t& oDstStart,
	                                 int64_t& oDstEnd) AAX_OVERRIDE;

private:
	/// The Rust instance the data model holds, or null before it has one.
	const PfPlugin* Plugin() const;
	/// The tail of a clip's render, asked before processing is set up for the clip, and of no channel count: a
	/// processing AudioSuite plugin's clips are in its stem's layout, and the analysis plugin's, in any of the plugin's
	/// layouts, take the longest finite one of theirs. -1 for an infinite one.
	int64_t ClipTail(const PfPlugin* plugin, AAX_CSampleRate sampleRate) const;
	/// Spike: the head of a clip's render, asked as ClipTail is: the processing plugin's stem's, the analysis plugin's
	/// longest.
	int64_t ClipHead(const PfPlugin* plugin, AAX_CSampleRate sampleRate) const;
	/// Spike: logs message after the effect's id, which tells apart builds of one plugin that share its log.
	void SpikeLog(const char* message) const;
	/// The layout of a clip of count channels, and in mOrder, its channels' order; PF_LAYOUT_NONE for none, as for a
	/// processing AudioSuite plugin's clip of other channels than its stem's.
	uint32_t ClipLayout(const PfPlugin* plugin, int32_t count);
	/// Whether this is the analysis AudioSuite plugin's host processor, rather than a processing one's.
	bool AnalysisPlugin() const;
	/// The layout of the plugin's input stem, and in order, its channels' order; PF_LAYOUT_NONE for none.
	uint32_t StemLayout(uint32_t* order) const;
	/// The clip as the Rust side reads it: the host's audio from the timeline, through the render's input buffers.
	static uint32_t Read(void* context, int64_t location, uint32_t frames, float* const* channels);

	/// The clip under way is analysed: it began in the plugin.
	bool mAnalysing = false;
	/// The frames of the clip not yet analysed: Pro Tools fills the last window past the clip's end with silence,
	/// which is not part of it.
	int64_t mLeft = 0;
	/// For each channel of the clip under way in plugframe's order, the host's channel it is.
	std::array<uint32_t, PF_MAX_CHANNELS> mOrder{};
	/// The window being rendered: its input buffers, which the host reads the clip into, and its channels.
	const float* const* mInputs = nullptr;
	int32_t mInputCount = 0;
	int32_t mChannels = 0;
	/// Spike: whether the clip under way has rendered a window, and what is added to GetLocation() to count from the
	/// selection's start: the first window is at the output's start, GetDstStart().
	bool mRendered = false;
	int64_t mLocationOffset = 0;
};
