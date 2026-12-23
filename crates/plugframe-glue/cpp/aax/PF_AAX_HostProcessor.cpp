#include "PF_AAX_HostProcessor.h"

#include <algorithm>
#include <array>
#include <cstdint>
#include <cstring>
#include <vector>

#include "AAX_CString.h"
#include "AAX_IController.h"
#include "AAX_IEffectParameters.h"
#include "PF_AAX_Ids.h"
#include "PF_AAX_Layouts.h"

namespace {

/// What a render whose block the processor could not process ends in, in the range the SDK leaves to plug-ins.
constexpr AAX_Result cPF_BlockFailed = AAX_ERROR_PLUGIN_BEGIN - 1;

} // namespace

AAX_CHostProcessor* AAX_CALLBACK PF_AAX_HostProcessor::Create()
{
	return new PF_AAX_HostProcessor();
}

AAX_Result PF_AAX_HostProcessor::Initialize(IACFUnknown* iController)
{
	const AAX_Result result = AAX_CHostProcessor::Initialize(iController);
	if (result != AAX_SUCCESS || !AnalysisPlugin())
		return result;
	AAX_IHostProcessorDelegate* const delegate = GetHostProcessorDelegate();
	if (AAX_IEffectParameters* const parameters = GetEffectParameters(); parameters && delegate)
		parameters->SetCustomData(cPF_AnalyserDataID, sizeof(delegate), &delegate);
	return result;
}

AAX_Result PF_AAX_HostProcessor::Uninitialize()
{
	if (AAX_IEffectParameters* const parameters = GetEffectParameters())
		parameters->SetCustomData(cPF_AnalyserDataID, 0, nullptr);
	return AAX_CHostProcessor::Uninitialize();
}

const PfPlugin* PF_AAX_HostProcessor::Plugin() const
{
	return PF_AAX_PluginOf(GetEffectParameters());
}

bool PF_AAX_HostProcessor::AnalysisPlugin() const
{
	AAX_CString effect;
	return Controller()->GetEffectID(&effect) == AAX_SUCCESS && effect == AAX_CString(cPF_AnalysisEffectID);
}

uint32_t PF_AAX_HostProcessor::StemLayout(uint32_t* order) const
{
	AAX_EStemFormat stemFormat = AAX_eStemFormat_None;
	if (Controller()->GetInputStemFormat(&stemFormat) != AAX_SUCCESS)
		return PF_LAYOUT_NONE;
	return plugframe_aax_layout(static_cast<uint32_t>(stemFormat), order);
}

uint32_t PF_AAX_HostProcessor::ClipLayout(const PfPlugin* plugin, int32_t count)
{
	// Two layouts may have as many channels, as 7.1 and 5.1.2 do: a processing plugin's stem tells which its clip is in.
	if (!AnalysisPlugin())
	{
		const uint32_t layout = StemLayout(mOrder.data());
		return plugframe_layout_channels(layout) == static_cast<uint32_t>(count) ? layout : PF_LAYOUT_NONE;
	}
	const uint32_t layout = plugframe_layout_of(plugin, static_cast<uint32_t>(count));
	if (layout != PF_LAYOUT_NONE)
		plugframe_aax_layout(plugframe_aax_stem(layout), mOrder.data());
	return layout;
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
	mAnalysing = plugframe_analysis_begin(plugin, sampleRate, ClipLayout(plugin, inAudioInCount));
	mLeft = GetInputRange();
	return AAX_SUCCESS;
}

AAX_Result PF_AAX_HostProcessor::AnalyzeAudio(const float* const inAudioIns[], int32_t inAudioInCount,
                                              int32_t* ioWindowSize)
{
	if (!mAnalysing)
		return AAX_SUCCESS;
	if (inAudioInCount < 0 || inAudioInCount > static_cast<int32_t>(PF_MAX_CHANNELS))
		return AAX_ERROR_INVALID_ARGUMENT;
	// The window is always full: past the clip's end, Pro Tools fills it with silence.
	const int64_t frames = *ioWindowSize < mLeft ? *ioWindowSize : mLeft;
	mLeft -= frames;
	if (frames > 0)
	{
		std::array<const float*, PF_MAX_CHANNELS> inputs{};
		for (int32_t channel = 0; channel < inAudioInCount; channel++)
			inputs[static_cast<size_t>(channel)] = inAudioIns[mOrder[static_cast<size_t>(channel)]];
		plugframe_analysis_add(Plugin(), inputs.data(), static_cast<uint32_t>(inAudioInCount),
		                       static_cast<uint32_t>(frames));
	}
	return AAX_SUCCESS;
}

AAX_Result PF_AAX_HostProcessor::PostAnalyze()
{
	if (mAnalysing)
		plugframe_analysis_end(Plugin());
	mAnalysing = false;
	return AAX_SUCCESS;
}

AAX_Result PF_AAX_HostProcessor::PreRender(int32_t /*inAudioInCount*/, int32_t iAudioOutCount, int32_t iWindowSize)
{
	const PfPlugin* const plugin = Plugin();
	if (!plugin)
		return AAX_ERROR_NULL_OBJECT;
	AAX_CSampleRate sampleRate = 0;
	const AAX_Result result = Controller()->GetSampleRate(&sampleRate);
	if (result != AAX_SUCCESS)
		return result;
	// From the first clip the host renders through it, the instance leaves the processing to the host processor.
	if (AAX_IEffectParameters* const parameters = GetEffectParameters())
		parameters->SetCustomData(cPF_HostRendersDataID, 0, nullptr);
	// Each clip, and each loop of a preview, from a fresh processor, in blocks as long as the host's windows. The clip
	// has as many channels as the outputs: the inputs may have the key besides. The render starts as far ahead of the
	// clip as TranslateOutputBounds moved the output's start. A processing plugin's render scans the clip first, for a
	// plugin that does; the analysis plugin's has its analysis for that.
	const int64_t ahead = std::clamp<int64_t>(GetSrcStart() - GetDstStart(), 0, UINT32_MAX);
	if (!plugframe_render_begin(plugin, sampleRate, ClipLayout(plugin, iAudioOutCount),
	                            static_cast<uint32_t>(iWindowSize > 0 ? iWindowSize : 1), static_cast<uint32_t>(ahead),
	                            !AnalysisPlugin()))
		return AAX_ERROR_INVALID_ARGUMENT;
	return AAX_SUCCESS;
}

AAX_Result PF_AAX_HostProcessor::TranslateOutputBounds(int64_t iSrcStart, int64_t iSrcEnd, int64_t& oDstStart,
                                                       int64_t& oDstEnd)
{
	oDstStart = iSrcStart;
	oDstEnd = iSrcEnd;
	if (!PF_AAX_DISABLE_HANDLES && !AnalysisPlugin())
		return AAX_SUCCESS;
	const PfPlugin* const plugin = Plugin();
	AAX_CSampleRate sampleRate = 0;
	if (!plugin || Controller()->GetSampleRate(&sampleRate) != AAX_SUCCESS)
		return AAX_SUCCESS;
	const int64_t tail = ClipTail(plugin, sampleRate);
	if (tail > 0)
		oDstEnd = iSrcEnd + tail;
	oDstStart = iSrcStart - ClipHead(plugin, sampleRate);
	return AAX_SUCCESS;
}

int64_t PF_AAX_HostProcessor::ClipHead(const PfPlugin* plugin, AAX_CSampleRate sampleRate) const
{
	if (AnalysisPlugin())
	{
		uint32_t longest = 0;
		for (const uint32_t layout : PF_AAX_Layouts())
			longest = std::max(longest, plugframe_head_at(plugin, sampleRate, layout));
		return longest;
	}
	std::array<uint32_t, PF_MAX_CHANNELS> order{};
	return plugframe_head_at(plugin, sampleRate, StemLayout(order.data()));
}

int64_t PF_AAX_HostProcessor::ClipTail(const PfPlugin* plugin, AAX_CSampleRate sampleRate) const
{
	if (AnalysisPlugin())
	{
		int64_t longest = 0;
		for (const uint32_t layout : PF_AAX_Layouts())
			longest = std::max(longest, plugframe_tail_at(plugin, sampleRate, layout));
		return longest;
	}
	std::array<uint32_t, PF_MAX_CHANNELS> order{};
	return plugframe_tail_at(plugin, sampleRate, StemLayout(order.data()));
}

uint32_t PF_AAX_HostProcessor::Read(void* context, int64_t location, uint32_t frames, float* const* channels,
                                    float* key)
{
	auto* const self = static_cast<PF_AAX_HostProcessor*>(context);
	const int64_t left = self->GetInputRange() - location;
	if (left <= 0)
		return 0;
	int32_t read = left < frames ? static_cast<int32_t>(left) : static_cast<int32_t>(frames);
	// The host reads into the render's own input buffers, whatever the buffers given.
	if (self->GetAudio(self->mInputs, self->mInputCount, location, &read) != AAX_SUCCESS || read <= 0)
		return 0;
	for (int32_t channel = 0; channel < self->mChannels; channel++)
		std::memcpy(channels[channel], self->mInputs[self->mOrder[static_cast<size_t>(channel)]],
		            sizeof(float) * static_cast<size_t>(read));
	if (key && self->mKey >= 0)
		std::memcpy(key, self->mInputs[self->mKey], sizeof(float) * static_cast<size_t>(read));
	return static_cast<uint32_t>(read);
}

AAX_Result PF_AAX_HostProcessor::RenderAudio(const float* const inAudioIns[], int32_t inAudioInCount,
                                             float* const iAudioOuts[], int32_t iAudioOutCount, int32_t* ioWindowSize)
{
	// The outputs are taken in the order of the inputs' layout: as many of each, which the render checks is the
	// layout's. The inputs may have the key besides, past the clip's channels, as on the insert.
	if (inAudioInCount < iAudioOutCount || iAudioOutCount < 0 || iAudioOutCount > static_cast<int32_t>(PF_MAX_CHANNELS))
		return AAX_ERROR_INVALID_ARGUMENT;
	const int32_t channels = iAudioOutCount;
	const int32_t key = plugframe_sidechain() && !AnalysisPlugin() ? GetSideChainInputNum() : -1;
	mKey = key >= channels && key < inAudioInCount && inAudioIns[key] ? key : -1;
	const PfPlugin* const plugin = Plugin();
	if (!plugin)
		return AAX_ERROR_NULL_OBJECT;
	mInputs = inAudioIns;
	mInputCount = inAudioInCount;
	mChannels = channels;
	std::array<float*, PF_MAX_CHANNELS> outputs{};
	for (int32_t channel = 0; channel < channels; channel++)
		outputs[static_cast<size_t>(channel)] = iAudioOuts[mOrder[static_cast<size_t>(channel)]];
	// Past the input's range the reader gives silence, for the tail: the range is the selection's without handles, and
	// has the handles' audio in it with them.
	switch (plugframe_render(plugin, PfClipReader{ this, &PF_AAX_HostProcessor::Read }, outputs.data(),
	                         static_cast<uint32_t>(channels), mKey >= 0, GetLocation(),
	                         static_cast<uint32_t>(*ioWindowSize)))
	{
		case PF_RENDER_DONE:
			return AAX_SUCCESS;
		case PF_RENDER_REFUSED:
			return AAX_ERROR_INVALID_ARGUMENT;
		default:
			return cPF_BlockFailed;
	}
}
