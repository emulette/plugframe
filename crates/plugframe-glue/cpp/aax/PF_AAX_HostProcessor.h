// An AudioSuite plugin's offline processing, the processing one's and the analysis one's: Pro Tools hands each clip the
// analysis plugin analyses, clip by clip, to the analysis callbacks, which give it to the plugin's analysis. A
// processing AudioSuite plugin's clips are in its stem's layout. The analysis plugin takes clips of any of the plugin's
// layouts, and Pro Tools tells a clip's channels and not its stem: the clip is in the plugin's first layout of as many
// channels. The channels come in the layout's stem's order. A render processes each clip from a fresh start, aligned
// with it, and, where the plugin renders without handles, goes on past its end for the plugin's tail, over silence. With
// the manifest's whole-track, a render that ends with the clip reads the track past it where the processor reads ahead.

#pragma once

#include <array>

#include "AAX_CHostProcessor.h"
#include "PF_AAX_Config.h"
#include "plugframe.h"

class PF_AAX_HostProcessor : public AAX_CHostProcessor
{
public:
	static AAX_CHostProcessor* AAX_CALLBACK Create();

	/// The analysis plugin's host processor gives the data model its delegate from here to its teardown, for the
	/// plugin's requests to analyse.
	AAX_Result Initialize(IACFUnknown* iController) AAX_OVERRIDE;
	AAX_Result Uninitialize() AAX_OVERRIDE;

	AAX_Result PreAnalyze(int32_t inAudioInCount, int32_t iWindowSize) AAX_OVERRIDE;
	AAX_Result AnalyzeAudio(const float* const inAudioIns[], int32_t inAudioInCount,
	                        int32_t* ioWindowSize) AAX_OVERRIDE;
	AAX_Result PostAnalyze() AAX_OVERRIDE;
	AAX_Result PreRender(int32_t inAudioInCount, int32_t iAudioOutCount, int32_t iWindowSize) AAX_OVERRIDE;
	AAX_Result RenderAudio(const float* const inAudioIns[], int32_t inAudioInCount, float* const iAudioOuts[],
	                       int32_t iAudioOutCount, int32_t* ioWindowSize) AAX_OVERRIDE;
	/// What the manifest has the host add to a rendered clip's name, cut at a character's end where the host allows
	/// less.
	AAX_Result GetClipNameSuffix(int32_t inMaxLength, AAX_IString* outString) const AAX_OVERRIDE;

protected:
	/// The rendered clip of a plugin without handles, the analysis plugin and a processing one the manifest turns them
	/// off for, ends the plugin's tail after the selection's end: the render reads ahead by the latency, which the tail
	/// does not count. An infinite tail does not lengthen it. With handles, the input's range has them in it and the
	/// output's is the same: the tail goes on into the handle after the selection, beyond the rendered clip's end. The
	/// rendered clip without handles starts the plugin's head ahead of the selection's start; with them Pro Tools takes
	/// the longer output as longer handles and the clip slips, so it starts at the selection's start.
	AAX_Result TranslateOutputBounds(int64_t iSrcStart, int64_t iSrcEnd, int64_t& oDstStart,
	                                 int64_t& oDstEnd) AAX_OVERRIDE;

private:
	/// The Rust instance the data model holds, or null before it has one.
	const PfPlugin* Plugin() const;
	/// The tail of a clip's render, asked before processing is set up for the clip, and of no channel count: a
	/// processing AudioSuite plugin's clips are in its stem's layout, and the analysis plugin's, in any of the plugin's
	/// layouts, take the longest finite one of theirs. -1 for an infinite one.
	int64_t ClipTail(const PfPlugin* plugin, AAX_CSampleRate sampleRate) const;
	/// The head of a clip's render, asked as ClipTail asks the tail: a processing plugin's stem's, the analysis plugin's
	/// longest.
	int64_t ClipHead(const PfPlugin* plugin, AAX_CSampleRate sampleRate) const;
	/// The layout of a clip of count channels, and in mOrder, its channels' order; PF_LAYOUT_NONE for none, as for a
	/// processing AudioSuite plugin's clip of other channels than its stem's.
	uint32_t ClipLayout(const PfPlugin* plugin, int32_t count);
	/// Whether this is the analysis AudioSuite plugin's host processor, rather than a processing one's.
	bool AnalysisPlugin() const;
	/// The layout of the plugin's input stem, and in order, its channels' order; PF_LAYOUT_NONE for none.
	uint32_t StemLayout(uint32_t* order) const;
	/// The clip as the Rust side reads it: the host's audio from the timeline, through the render's input buffers, and
	/// the key's, where key is not null; past the clip's end, what the track has there for a render that reads on.
	static uint32_t Read(void* context, int64_t location, uint32_t frames, float* const* channels, float* key);
	/// Reads up to frames frames of the host's audio from location into channels, and the key's into key where it is not
	/// null, from their frame first on, and returns how many the host gave.
	uint32_t ReadHost(int64_t location, uint32_t frames, float* const* channels, float* key, uint32_t first);
	/// Whether the render reads the track past the clip's end, where the processor reads ahead of it: with the
	/// manifest's whole-track, for a render that ends with the clip. One that goes on for the tail does so over silence.
	bool ReadsOn() const;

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
	/// The index among the input buffers of the key the user routes, -1 for none.
	int32_t mKey = -1;
};
