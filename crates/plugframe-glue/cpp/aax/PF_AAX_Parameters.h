// The plugin's data model: one object that holds the Rust instance and processes audio in it, as the SDK's monolithic
// parameters allow. Its parameters are the plugin's, described by the Rust side, and the master bypass, which is
// plugframe's host bypass; the host keeps them, and each change reaches the Rust instance. Its state is the SDK's chunk
// of the parameters presets hold and plugframe's own, a project's but for the one a .tfx preset gives, which is taken as
// a preset's. The GUI gets the Rust instance from it as custom data.

#pragma once

#include <array>
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <mutex>
#include <string>
#include <utility>
#include <vector>

#include "AAX_CMonolithicParameters.h"
#include "AAX_IHostProcessorDelegate.h"
#include "PF_AAX_LatencyWait.h"
#include "plugframe.h"

/// The render context: the SDK's monolithic one, and after it, for a plugin with a key input the side-chain field,
/// which points to the index of the key's channel among the audio inputs, 0 while the user routes no key, and for a
/// plugin that sends notes and MIDI its MIDI outputs, as many as it has. The SDK's render passes the context on as it
/// is.
struct PF_SRenderInfo
{
	AAX_SInstrumentRenderInfo mBase;
	int32_t* mSideChainP;
	AAX_IMIDINode* mMIDIOutputs[PF_MAX_MIDI_OUTPUTS];
};
static_assert(offsetof(PF_SRenderInfo, mSideChainP) == sizeof(AAX_SInstrumentRenderInfo),
              "the side-chain field follows the SDK's context, a field of its own");
static_assert(offsetof(PF_SRenderInfo, mMIDIOutputs) == sizeof(AAX_SInstrumentRenderInfo) + sizeof(void*),
              "the MIDI outputs follow the side-chain field, each a field of its own");

class PF_AAX_Parameters : public AAX_CMonolithicParameters
{
public:
	static AAX_CEffectParameters* AAX_CALLBACK Create();

	PF_AAX_Parameters();
	~PF_AAX_Parameters() AAX_OVERRIDE;

	PF_AAX_Parameters(const PF_AAX_Parameters&) = delete;
	PF_AAX_Parameters& operator=(const PF_AAX_Parameters&) = delete;

	AAX_Result EffectInit() AAX_OVERRIDE;
	AAX_Result UpdateParameterNormalizedValue(AAX_CParamID iParameterID, double iValue,
	                                          AAX_EUpdateSource iSource) AAX_OVERRIDE;
	/// The parameter's default, and until the host first sets the parameter the value the plugin starts at. Pro Tools
	/// starts an instance at the defaults: after EffectInit it asks for each parameter's, sets the parameter to it, and
	/// asks for them all again, for its resets.
	AAX_Result GetParameterDefaultNormalizedValue(AAX_CParamID iParameterID, double* oValue) const AAX_OVERRIDE;
	AAX_Result GenerateCoefficients() AAX_OVERRIDE;
	AAX_Result NotificationReceived(AAX_CTypeID inNotificationType, const void* inNotificationData,
	                                uint32_t inNotificationDataSize) AAX_OVERRIDE;
	void RenderAudio(AAX_SInstrumentRenderInfo* ioRenderInfo, const TParamValPair* inSynchronizedParamValues[],
	                 int32_t inNumSynchronizedParamValues) AAX_OVERRIDE;

	AAX_Result GetNumberOfChunks(int32_t* oNumChunks) const AAX_OVERRIDE;
	AAX_Result GetChunkIDFromIndex(int32_t iIndex, AAX_CTypeID* oChunkID) const AAX_OVERRIDE;
	AAX_Result GetChunkSize(AAX_CTypeID iChunkID, uint32_t* oSize) const AAX_OVERRIDE;
	AAX_Result GetChunk(AAX_CTypeID iChunkID, AAX_SPlugInChunk* oChunk) const AAX_OVERRIDE;
	AAX_Result SetChunk(AAX_CTypeID iChunkID, const AAX_SPlugInChunk* iChunk) AAX_OVERRIDE;
	/// Compares the values past what a float loses: the host gives a continuous parameter's back in one.
	AAX_Result CompareActiveChunk(const AAX_SPlugInChunk* iChunkP, AAX_CBoolean* oIsEqual) const AAX_OVERRIDE;
	AAX_Result GetCustomData(AAX_CTypeID iDataBlockID, uint32_t inDataSize, void* oData,
	                         uint32_t* oDataWritten) const AAX_OVERRIDE;
	AAX_Result SetCustomData(AAX_CTypeID iDataBlockID, uint32_t inDataSize, const void* iData) AAX_OVERRIDE;
	/// The host's count of changes, with one more for each time the plugin said its state changed beside its
	/// parameters, and for a plugin with a curve one more as a parameter's value reaches its curves: Pro Tools polls it,
	/// and compares the state with the preset's and draws the curve again as it changes.
	AAX_Result GetNumberOfChanges(int32_t* oNumChanges) const AAX_OVERRIDE;
	/// The plugin's curves, which the host asks for on threads of its own, for each kind the plugin has.
	AAX_Result GetCurveData(AAX_CTypeID iCurveType, const float* iValues, uint32_t iNumValues,
	                        float* oValues) const AAX_OVERRIDE;
	AAX_Result GetCurveDataMeterIds(AAX_CTypeID iCurveType, uint32_t* oXMeterId,
	                                uint32_t* oYMeterId) const AAX_OVERRIDE;
	AAX_Result GetCurveDataDisplayRange(AAX_CTypeID iCurveType, float* oXMin, float* oXMax, float* oYMin,
	                                    float* oYMax) const AAX_OVERRIDE;
	/// The names, read while the timer does not rename the parameter: the SDK does not say which thread asks.
	AAX_Result GetParameterName(AAX_CParamID iParameterID, AAX_IString* oName) const AAX_OVERRIDE;
	AAX_Result GetParameterNameOfLength(AAX_CParamID iParameterID, AAX_IString* oName,
	                                    int32_t iNameLength) const AAX_OVERRIDE;

	/// Whether a control surface's control of the parameter turns on past its ends, which a wrapping parameter's does
	/// both ways.
	AAX_Result GetParameterValueInfo(AAX_CParamID iParameterID, int32_t iSelector, int32_t* oValue) const AAX_OVERRIDE;

	/// A parameter's name and short name, the short name empty where there is none of its own.
	using Names = std::pair<std::string, std::string>;

protected:
	/// Has parameter, the plugin's at index, reach the processing with the audio its changes belong to.
	void Synchronize(size_t index, const AAX_IParameter& parameter);

private:
	/// Where the host said the next chunk of plugframe's comes from.
	enum class ChunkFrom
	{
		/// Not said, as of pasted settings.
		Unsaid,
		Session,
		/// A .tfx preset.
		Preset,
	};

	/// The editor's edits, which go to the host as a control surface's do.
	static void Begin(void* context, uint32_t index);
	static void Perform(void* context, uint32_t index, double normalized);
	static void End(void* context, uint32_t index);
	/// The plugin's request to analyse the clips selected, which reaches the analysis plugin's host processor while
	/// there is one, its window open, and is dropped while there is none.
	static void RequestAnalysis(void* context);
	/// The plugin's request that Pro Tools play, if start, or else stop; whether it took it.
	static bool RequestTransport(void* context, bool start);
	/// The plugin's request to render the clips selected, which reaches the AudioSuite plugin's host processor, a
	/// processing one's or the analysis one's, as the request to analyse does.
	static void RequestRender(void* context);

	/// The index of the plugin's parameter the host calls id; -1 for none, as the master bypass.
	int IndexOf(AAX_CParamID id) const;
	/// What the host calls the parameter at index: the master bypass past the plugin's.
	AAX_CParamID IdOf(uint32_t index) const;
	/// Sets the parameter at index, the master bypass past the plugin's, to the plain value the host gave it with this
	/// buffer; nothing where the host processor renders.
	void SetWithAudio(size_t index, double value);
	/// Sets the parameter at index, as SetWithAudio, to the last change kept for it, where that is of state or before.
	void TakeChange(size_t index, int64_t state);
	/// TakeChange of every parameter whose changes are kept.
	void TakeChanges(int64_t state);
	/// Whether the host's master bypass is on, as the host set it last.
	bool HostBypasses() const;
	/// After a project's state set the plugin's bypass: has it as the host's again. The host keeps its bypass apart from
	/// the chunks and sets it by itself, before or after them, so a chunk of pasted settings says nothing of it. A
	/// session's may turn it on, and the host's with it.
	void SettleBypass(bool session);
	/// Whether the host has every parameter at the value the plugin starts at, and the bypass off.
	bool AtStart() const;
	/// Whether the parameters presets hold have the values of controls, the SDK's chunk, past what a float loses.
	bool HasValuesOf(const AAX_SPlugInChunk& controls) const;
	/// Sets each host parameter to the Rust instance's value.
	void PushValues();
	/// Gives the plugin the MIDI the host sent the block on input, a system exclusive message once whole.
	void ReceiveMIDI(AAX_IMIDINode& input);
	/// Posts the MIDI the plugin sent in the block to output, a system exclusive message in packets of four bytes.
	static void PostMIDI(void* context, uint32_t offset, const uint8_t* data, size_t len);
	/// Asks the host for the latency the parameters give, if it is not the one it has, which the processor takes as the
	/// host answers, or on the main thread where it does not.
	void RequestLatency();
	/// Tells the host the latency of the processing just set up, if it is not the one it has.
	void TellLatency();
	/// Tells the host the level of the noise the plugin makes by itself, if it is not the one told last: an insert's,
	/// as an AudioSuite instance is no track's.
	void TellNoiseFloor();
	/// Whether the latency the host was given last is latency.
	bool HostHas(int32_t latency) const;
	/// On the main thread, at each tick of the timer: tells the host the plugin's edits outside its editor, and what
	/// it told.
	void TellNotices();
	static void Tick(void* context) noexcept;

	PfPlugin* mPlugin;
	/// Each parameter's id, by index; empty for one the host does not have.
	std::vector<std::string> mIds;
	/// Whether the host has set each parameter, by index: atomic, as the SDK does not say which thread asks for a default.
	std::vector<std::atomic<bool>> mHostSet;
	/// The state the plugin starts at, empty where it could not save it, and each parameter's normalized value there, by
	/// index.
	std::vector<uint8_t> mStart;
	std::vector<double> mStartValues;
	/// Whether the host is still making the instance: until it takes or sets a chunk of plugframe's or lets the timer
	/// run. A chunk taken later is a session's or a copy's.
	mutable std::atomic<bool> mNew{ true };
	/// Each of the plugin's parameters' names as its host's parameter has them, by index, and the lock its renaming and
	/// the host's reading of the names hold: recursive, as a rename tells Pro Tools, which may read the name as it is
	/// told.
	std::vector<Names> mNames;
	mutable std::recursive_mutex mNamesLock;
	/// Parameters whose values the SDK delivers with the corresponding audio. Reserve one slot for bypass.
	std::array<bool, kSynchronizedParameterQueueSize - 1> mSynchronized{};
	/// The number the SDK gives the next state it generates, which the changes until then belong to: it counts them from
	/// 0 and keeps the count to itself.
	std::atomic<int64_t> mNextState{ 0 };
	/// Whether the host bypasses the version: not where its output has fewer channels than its input.
	bool mCanBypass = true;
	/// The input and output stems' channels, which differ for a pair's version.
	uint32_t mInputChannels;
	uint32_t mOutputChannels;
	/// For each channel of the input stem's layout, and of the output's, in plugframe's order, the stem's channel it is.
	std::array<uint32_t, PF_MAX_CHANNELS> mInputOrder{};
	std::array<uint32_t, PF_MAX_CHANNELS> mOutputOrder{};
	/// The plugin shows its gain reduction: the render context has its meter's tap.
	bool mGainReductionMeter;
	/// How many meters the plugin shows besides the gain reduction's, whose taps follow its.
	uint32_t mMeters;
	/// The plugin takes a key input: the render context has the side-chain field.
	bool mSidechain;
	/// For each of the plugin's auxiliary outputs, in its order, the index of its first channel among the audio outputs,
	/// after the main output's and the auxiliary output stems' before it, and its channels; none for one that is no
	/// stem, or for an instance the host gives no auxiliary output stems: an AudioSuite instance's.
	std::array<uint32_t, PF_MAX_AUX> mAuxFirst{};
	std::array<uint32_t, PF_MAX_AUX> mAuxChannels{};
	uint32_t mAuxOutputs = 0;
	/// The plugin takes notes and MIDI, on the render context's input node, and how many MIDI outputs it sends them on.
	bool mTakesMIDI;
	uint32_t mMIDIOutputs;
	/// The system exclusive message the host is sending, in packets of four bytes, made before rendering; how much of
	/// it came, and whether one is coming.
	std::vector<uint8_t> mSysEx;
	size_t mSysExLength = 0;
	bool mInSysEx = false;
	/// plugframe's chunk as its size was last asked for, which the host then asks for in a chunk of that size; held
	/// with its lock, as the host may ask on more than one thread.
	mutable std::vector<uint8_t> mStateChunk;
	mutable std::mutex mStateChunkLock;
	/// Whether the host records, as its transport state notifications say, for the audio thread to read.
	std::atomic<bool> mRecording{ false };
	/// Whether the host is ready to record, as its transport state notifications say, for the audio thread to read, as
	/// PfTransport's record_enabled: 0 until the first one.
	std::atomic<uint8_t> mRecordEnabled{ 0 };
	/// Whether the host scrubs or shuttles, as its transport state notifications say, for the audio thread to read.
	std::atomic<bool> mScrubbing{ false };
	/// The instance is the analysis AudioSuite plugin's, whose runs end in its analysis, and whose host processor sets
	/// up any processing.
	bool mAnalysis = false;
	ChunkFrom mNextChunk = ChunkFrom::Unsaid;
	/// The data of the SDK's chunk set last, until plugframe's is set after it; and of the one set before the factory
	/// default's, which is the factory default's too: it holds the values of an older default without a mark of its own.
	/// It stays as other chunks are set, as the host goes on comparing with it.
	std::vector<uint8_t> mLastControls;
	std::vector<uint8_t> mFactoryControls;
	/// The instance renders clips through the host processor, which sets the processing up for each and aligns it by
	/// the latency itself: the analysis AudioSuite plugin's from the start, and a processing AudioSuite plugin's from
	/// the first clip its host processor renders. Until then a processing AudioSuite plugin's instance processes as an
	/// insert's, as a host that renders through the algorithm has it do.
	std::atomic<bool> mRendersClips{ false };
	/// The AudioSuite plugin's host processor's delegate, from its initialization to its teardown; null otherwise. Pro
	/// Tools makes the data model first as the AudioSuite window opens.
	std::atomic<AAX_IHostProcessorDelegate*> mDelegate{ nullptr };
	/// The host is told the latency: an insert's. An AudioSuite instance tells it 0 from the start, as its host
	/// processor aligns each clip and the algorithm then delays nothing; a latency told before the first render would
	/// have the host shift the render a second time.
	bool mTellsLatency = true;
	/// When the processor takes a latency the host was asked for.
	PF_AAX_LatencyWait mLatencyWait;
	/// The noise floor the host was told last, as an amplitude; 0, for none, is not told of at the start.
	double mNoiseFloor = 0;
	/// The timer on the main thread that takes the plugin's notices; null where the system made none.
	PfTimer* mNotices = nullptr;
	/// How many times the plugin said its state changed beside its parameters.
	std::atomic<int32_t> mStateChanges{ 0 };
	/// Whether the plugin has a curve, and how many times a parameter's value reached the curves of one that has.
	bool mCurves = false;
	std::atomic<int32_t> mCurveChanges{ 0 };
};
