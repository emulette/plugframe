// The Rust side of a plugframe plugin, as the formats' C++ glue calls it. Each function hands one host call over; the
// instance is an opaque pointer, made by plugframe_new and freed by plugframe_free. Nothing here is a format SDK's type:
// the glue turns what its host says into these plain values.
//
// Parameters are by index, the plugin's in its order, without the host bypass, which the glue sets from its format's
// own with plugframe_set_bypass. Values are plain, as AU and AAX hosts take them, or normalized where a host's own
// taper gives them so, through the functions whose names say so (plugframe_set_normalized).

#pragma once

#include <cstddef>
#include <cstdint>

extern "C" {

struct PfPlugin;

struct PfBytes {
	uint8_t* data;
	size_t len;
};

/// What the host says of a block's transport.
struct PfTransport {
	bool playing;
	bool recording;
	bool looping;
	bool has_position;
	/// The frames the host's timecode numbers in a second; 0 when it gives no timecode.
	uint32_t timecode_frames;
	/// The timeline position of the block's first frame, in samples, when has_position.
	int64_t position;
	/// Beats per minute; 0 when the host gives none.
	double tempo;
	/// The timecode of timeline position 0, in frames from 00:00:00:00 (108000 for 01:00:00:00 at 30 frames).
	int64_t timecode_start;
	/// The timecode's frames run 1000/1001 as fast, as 29.97's do.
	bool timecode_pulled_down;
	/// The timecode drops frame numbers.
	bool timecode_drop;
	/// The host gives beats.
	bool has_beats;
	bool has_bar_start;
	bool has_loop_range;
	/// The host scrubs or shuttles; it then plays, and gives no position.
	bool scrubbing;
	/// The host's click: 0 when the host does not say, 1 off, 2 on.
	uint8_t metronome;
	/// The host's transport is ready to record: 0 when the host does not say, 1 not, 2 ready.
	uint8_t record_enabled;
	/// The time signature; 0 when the host gives none.
	uint32_t time_signature_numerator;
	uint32_t time_signature_denominator;
	/// The musical position of the block's first frame, in quarter notes.
	double beats;
	/// Where the bar the block starts in began, in quarter notes.
	double bar_start;
	/// The loop's start and end, in quarter notes, when has_loop_range.
	double loop_start;
	double loop_end;
	/// The start and end of the timeline's selection, in samples, when has_selection.
	int64_t selection_start;
	int64_t selection_end;
	/// The film count at timeline position 0, in frames.
	int64_t feet_frames_start;
	/// The frames the host's film count numbers in a second; 0 when it gives none.
	uint32_t feet_frames;
	/// The bar the block starts in, 1 for the timeline's first, when has_bar_number.
	int32_t bar_number;
	bool has_selection;
	bool has_bar_number;
	/// The film count's frames run 1000/1001 as fast, as 23.976's do.
	bool feet_frames_pulled_down;
	/// The key signature at the block's first frame, in the bits AAX gives one in; 0 when the host gives none.
	uint32_t key_signature;
};

/// A bit of PfParameterInfo's flags: hosts only read the parameter. A format whose hosts have no such parameter leaves
/// it out.
const uint32_t PF_PARAMETER_READ_ONLY = 1;
/// A bit of PfParameterInfo's flags: the plugin's own parameter, which the glue leaves out of its host's.
const uint32_t PF_PARAMETER_HIDDEN = 2;
/// A bit of PfParameterInfo's flags: the parameter's most value lies next to its least.
const uint32_t PF_PARAMETER_WRAPPING = 4;
/// A bit of PfParameterInfo's flags: normalized 0 is the parameter's most value.
const uint32_t PF_PARAMETER_REVERSED = 8;
/// Set apart for expert users.
const uint32_t PF_PARAMETER_FOR_EXPERTS = 16;
/// Others change as it does: plugframe_parameter_dependents gives them.
const uint32_t PF_PARAMETER_HAS_DEPENDENTS = 32;
/// Continuous and automatable, so that a host's ramp passes through its values.
const uint32_t PF_PARAMETER_RAMPS = 64;
/// The switch that takes the plugin's equalizer out.
const uint32_t PF_PARAMETER_EQUALIZER_BYPASS = 128;
/// The switch that takes the plugin's dynamics out.
const uint32_t PF_PARAMETER_DYNAMICS_BYPASS = 256;

/// PfParameterInfo's ring: the lights around a control surface's knob show a dot at the value, as where the plugin says
/// nothing of them.
const uint32_t PF_RING_DOT = 0;
/// They light from the centre out to the value.
const uint32_t PF_RING_BOOST_CUT = 1;
/// They light from the start of the knob's travel up to the value.
const uint32_t PF_RING_WRAP = 2;
/// They light from the centre to both sides alike.
const uint32_t PF_RING_SPREAD = 3;

/// PfParameterInfo's unit: one the glue shows as the parameter's label gives it (PF_LABEL_UNIT), or none.
const uint32_t PF_UNIT_CUSTOM = 0;
/// Hertz, decibels, milliseconds, seconds and percent, whose values a host that knows the unit may write itself.
const uint32_t PF_UNIT_HERTZ = 1;
const uint32_t PF_UNIT_DECIBELS = 2;
const uint32_t PF_UNIT_MILLISECONDS = 3;
const uint32_t PF_UNIT_SECONDS = 4;
const uint32_t PF_UNIT_PERCENT = 5;

/// A parameter as the glue describes it to its host.
struct PfParameterInfo {
	/// The numeric id sessions save it by.
	uint32_t id;
	/// How many steps from the least value to the most: 0 for a continuous one.
	uint32_t steps;
	/// The least and the most plain value, both finite. A taper with -inf gives its least for -inf, and a value at or
	/// below the least reads back as -inf.
	double min;
	double max;
	double default_value;
	bool automatable;
	bool toggle;
	/// How many steps a control surface's knob takes over the whole range.
	uint32_t surface_steps;
	/// A preset holds it: it is not excluded from presets.
	bool in_presets;
	/// How many labelled choices it is one of, by index from 0; 0 for any other range. A slotted choice has fewer than
	/// its steps, and a format whose hosts save plain values lists these alone.
	uint32_t choices;
	/// What else it is: PF_PARAMETER_*, a bit each.
	uint32_t flags;
	/// How a control surface's ring of lights shows it: one of PF_RING_*.
	uint32_t ring;
	/// The unit hosts may know by themselves: one of PF_UNIT_*.
	uint32_t unit;
	/// The curve an AU host draws it along, one of AudioToolbox's kAudioUnitParameterFlag_Display*; 0 for a line.
	uint32_t au_display;
};

/// How the editor's edits reach the glue's host: each is called with context and the parameter's index, the host
/// bypass's being plugframe_parameter_count, perform with its normalized value too, on the host's main thread.
/// request_analysis, null where the host cannot, asks the host to run the analysis over the clips selected.
/// request_transport, null where the host takes no such request, asks it to start playing if start, or else to stop,
/// and returns whether it took the request. request_render, null where the host cannot, asks it to render the clips
/// selected.
struct PfEdits {
	void* context;
	void (*begin)(void* context, uint32_t index);
	void (*perform)(void* context, uint32_t index, double normalized);
	void (*end)(void* context, uint32_t index);
	void (*request_analysis)(void* context);
	bool (*request_transport)(void* context, bool start);
	void (*request_render)(void* context);
};

/// A size in logical pixels.
struct PfSize {
	double width;
	double height;
};

/// What the glue does for an open editor, each called with context: resize asks the host for the size and returns whether
/// it took it; mouse offers the host the mouse on the control of the parameters at the count indices, one or more, the
/// host bypass's being plugframe_parameter_count, phase being one of PF_MOUSE_*, secondary with the secondary button,
/// and returns whether the host took it; hover tells that the pointer came onto the control of the parameter at index,
/// as for mouse, or onto none, PF_NO_PARAMETER.
struct PfEditorHost {
	void* context;
	bool (*resize)(void* context, PfSize size);
	bool (*mouse)(void* context, const uint32_t* indices, uint32_t count, uint32_t phase, bool secondary);
	void (*hover)(void* context, uint32_t index);
};

/// No parameter, where one's index is told.
const uint32_t PF_NO_PARAMETER = UINT32_MAX;

/// A press, and the move and the release of one the host took.
const uint32_t PF_MOUSE_PRESS = 0;
const uint32_t PF_MOUSE_DRAG = 1;
const uint32_t PF_MOUSE_RELEASE = 2;

struct PfEditor;

/// What plugframe_parameter_label writes.
const uint32_t PF_LABEL_NAME = 0;
const uint32_t PF_LABEL_UNIT = 1;
const uint32_t PF_LABEL_ID = 2;
const uint32_t PF_LABEL_SHORT_NAME = 3;

/// The version of these functions and their types: a glue of another version does not link.
void plugframe_glue_abi_21();

/// The kind of plugin a bundle is built as, which plugframe_new takes: an effect, an effect that takes notes and MIDI,
/// an instrument, and a MIDI effect.
const uint32_t PF_KIND_EFFECT = 0;
const uint32_t PF_KIND_MIDI_CONTROLLED_EFFECT = 1;
const uint32_t PF_KIND_INSTRUMENT = 2;
const uint32_t PF_KIND_MIDI_EFFECT = 3;
/// An instrument that takes no notes and MIDI, as an AU that is a generator is built for.
const uint32_t PF_KIND_GENERATOR = 4;

/// What plugframe_shape gives: the plugin has a main audio input, an audio output, takes notes and MIDI, sends them,
/// and reads MPE.
const uint32_t PF_SHAPE_INPUT = 1;
const uint32_t PF_SHAPE_OUTPUT = 2;
const uint32_t PF_SHAPE_MIDI_INPUT = 4;
const uint32_t PF_SHAPE_MIDI_OUTPUT = 8;
const uint32_t PF_SHAPE_MPE = 16;

/// Each speaker layout, by its number, its channels in plugframe's order: mono (M), stereo (L R), LCR (L R C), quad (L
/// R Ls Rs), 5.0 (L R C Ls Rs), 5.1 (L R C LFE Ls Rs), 7.0 (L R C Ls Rs Lss Rss), 7.1 (L R C LFE Ls Rs Lss Rss), 5.1.2
/// (L R C LFE Ls Rs Ltm Rtm), 5.1.4 (L R C LFE Ls Rs Ltf Rtf Ltr Rtr), 7.1.2 (L R C LFE Ls Rs Lss Rss Ltm Rtm), 7.1.4
/// (L R C LFE Ls Rs Lss Rss Ltf Rtf Ltr Rtr), 9.1.6 (L R C LFE Ls Rs Lss Rss Ltf Rtf Ltr Rtr Ltm Rtm Lw Rw), 7.0.2 (L R
/// C Ls Rs Lss Rss Ltm Rtm), 7.1.6 (L R C LFE Ls Rs Lss Rss Ltf Rtf Ltr Rtr Ltm Rtm), ambisonics of the first to the
/// seventh order (4, 9, 16, 25, 36, 49 and 64 channels, in ACN order, SN3D normalized), LCRS (L R C Cs), 6.0 (L R C Ls
/// Rs Cs), 6.1 (L R C LFE Ls Rs Cs), 7.0 SDDS (L R C Ls Rs Lc Rc), 7.1 SDDS (L R C LFE Ls Rs Lc Rc), 5.0.2 (L R C Ls Rs
/// Ltm Rtm), 5.0.4 (L R C Ls Rs Ltf Rtf Ltr Rtr), 7.0.4 (L R C Ls Rs Lss Rss Ltf Rtf Ltr Rtr), 7.0.6 (L R C Ls Rs Lss
/// Rss Ltf Rtf Ltr Rtr Ltm Rtm), 9.0.4 (L R C Ls Rs Lss Rss Ltf Rtf Ltr Rtr Lw Rw), 9.1.4 (L R C LFE Ls Rs Lss Rss Ltf
/// Rtf Ltr Rtr Lw Rw), and 9.0.6 (L R C Ls Rs Lss Rss Ltf Rtf Ltr Rtr Ltm Rtm Lw Rw). A layout with sides (Lss Rss) has
/// its Ls Rs at the rear.
const uint32_t PF_LAYOUT_MONO = 0;
const uint32_t PF_LAYOUT_STEREO = 1;
const uint32_t PF_LAYOUT_LCR = 2;
const uint32_t PF_LAYOUT_QUAD = 3;
const uint32_t PF_LAYOUT_5_0 = 4;
const uint32_t PF_LAYOUT_5_1 = 5;
const uint32_t PF_LAYOUT_7_0 = 6;
const uint32_t PF_LAYOUT_7_1 = 7;
const uint32_t PF_LAYOUT_5_1_2 = 8;
const uint32_t PF_LAYOUT_5_1_4 = 9;
const uint32_t PF_LAYOUT_7_1_2 = 10;
const uint32_t PF_LAYOUT_7_1_4 = 11;
const uint32_t PF_LAYOUT_9_1_6 = 12;
const uint32_t PF_LAYOUT_7_0_2 = 13;
const uint32_t PF_LAYOUT_7_1_6 = 14;
const uint32_t PF_LAYOUT_AMBISONICS_1 = 15;
const uint32_t PF_LAYOUT_AMBISONICS_2 = 16;
const uint32_t PF_LAYOUT_AMBISONICS_3 = 17;
const uint32_t PF_LAYOUT_AMBISONICS_4 = 18;
const uint32_t PF_LAYOUT_AMBISONICS_5 = 19;
const uint32_t PF_LAYOUT_AMBISONICS_6 = 20;
const uint32_t PF_LAYOUT_AMBISONICS_7 = 21;
const uint32_t PF_LAYOUT_LCRS = 22;
const uint32_t PF_LAYOUT_6_0 = 23;
const uint32_t PF_LAYOUT_6_1 = 24;
const uint32_t PF_LAYOUT_7_0_SDDS = 25;
const uint32_t PF_LAYOUT_7_1_SDDS = 26;
const uint32_t PF_LAYOUT_5_0_2 = 27;
const uint32_t PF_LAYOUT_5_0_4 = 28;
const uint32_t PF_LAYOUT_7_0_4 = 29;
const uint32_t PF_LAYOUT_7_0_6 = 30;
const uint32_t PF_LAYOUT_9_0_4 = 31;
const uint32_t PF_LAYOUT_9_1_4 = 32;
const uint32_t PF_LAYOUT_9_0_6 = 33;
/// No layout.
const uint32_t PF_LAYOUT_NONE = UINT32_MAX;
/// The most channels a layout has.
const uint32_t PF_MAX_CHANNELS = 64;
/// The most auxiliary inputs, and the most auxiliary outputs, a plugin has.
const uint32_t PF_MAX_AUX = 8;

/// Writes the layouts of the plugin's main output that come with an input of the same layout, or with none, without an
/// instance, in its order, up to capacity, and returns how many there are: an effect's that keep their layout, an
/// instrument's, and none for a MIDI effect.
uint32_t plugframe_layouts(uint32_t* layouts, uint32_t capacity);
/// Writes the layouts of each of the plugin's pairs of main input and output, without an instance, in its order, the
/// input's to inputs and the output's to outputs, PF_LAYOUT_NONE for none, up to capacity pairs, and returns how many
/// there are: an instrument's have no input, and a MIDI effect's one pair neither. A key takes mono, stereo and these.
uint32_t plugframe_buses(uint32_t* inputs, uint32_t* outputs, uint32_t capacity);
/// The plugin's buses and MIDI, without an instance, as PF_SHAPE_* bits.
uint32_t plugframe_shape();
/// The channels of layout; 0 for none.
uint32_t plugframe_layout_channels(uint32_t layout);
/// Writes the AudioChannelLayoutTags an AU offers for layout, up to capacity, and returns how many there are.
uint32_t plugframe_au_tags(uint32_t layout, uint32_t* tags, uint32_t capacity);
/// The layout whose channels have the AudioChannelLabels labels, count of them in an element's order, and in order, for
/// each of its channels in plugframe's order, the element's channel it is, of PF_MAX_CHANNELS; PF_LAYOUT_NONE for
/// labels no layout has.
uint32_t plugframe_au_layout(const uint32_t* labels, uint32_t count, uint32_t* order);
/// The AAX_EStemFormat of layout; 0 for none.
uint32_t plugframe_aax_stem(uint32_t layout);
/// The layout whose AAX_EStemFormat is stem, and in order, for each of its channels in plugframe's order, the stem's
/// channel it is, of PF_MAX_CHANNELS; PF_LAYOUT_NONE for a stem of no layout.
uint32_t plugframe_aax_layout(uint32_t stem, uint32_t* order);

/// format names the format in the log: "AU" or "AAX"; kind is the kind of plugin the bundle was built as (PF_KIND_*).
/// Null when the plugin panicked as it was made, and, logged, when its buses and MIDI make it another kind.
PfPlugin* plugframe_new(const char* format, uint32_t kind);
/// An instance whose editor opened is freed on the main thread, where the editor and what it shares with the instance
/// live. Null frees nothing.
void plugframe_free(PfPlugin* plugin);
/// Whether the plugin shows the host its gain reduction, without an instance: as the AAX plugin is described.
bool plugframe_gain_reduction_meter();
/// Whether the plugin takes a key input, without an instance: as the AU's and the AAX plugin's inputs are described.
bool plugframe_sidechain();
/// Whether an AU of the plugin may process a stream of more channels than it has a layout for with a processor for
/// each, without an instance: plugframe_prepare_per_channel.
bool plugframe_processor_per_channel();
/// Whether the plugin asks its host to play and stop, without an instance: as the AAX plugin is described.
bool plugframe_requests_transport();
/// Writes the layouts of the plugin's auxiliary inputs if input, or of its auxiliary outputs, without an instance, in
/// its order, up to capacity, and returns how many there are, at most PF_MAX_AUX: as the AU's elements and the AAX
/// plugin's auxiliary output stems are described. Each takes its own layout only.
uint32_t plugframe_aux_buses(bool input, uint32_t* layouts, uint32_t capacity);
/// Writes the name of the plugin's auxiliary input at index if input, or of its auxiliary output, without an instance,
/// into buffer, capacity bytes, nul-terminated; whether there is one and it fit.
bool plugframe_aux_name(bool input, uint32_t index, char* buffer, size_t capacity);
/// The most MIDI outputs a plugin has.
const uint32_t PF_MAX_MIDI_OUTPUTS = 16;
/// How many MIDI outputs the plugin has, without an instance, at most PF_MAX_MIDI_OUTPUTS and 0 for one that sends no
/// notes and MIDI: as the AU's and the AAX plugin's are described.
uint32_t plugframe_midi_outputs();
/// Writes the name the plugin gives its MIDI output at index, without an instance, into buffer, capacity bytes,
/// nul-terminated; whether it names one, as a plugin need not name its only one, and it fit.
bool plugframe_midi_output_name(uint32_t index, char* buffer, size_t capacity);
/// The most meters a plugin shows besides the gain reduction's.
const uint32_t PF_MAX_METERS = 16;
/// How many meters the plugin shows the host besides the gain reduction's, without an instance, at most PF_MAX_METERS:
/// as the AAX plugin is described.
uint32_t plugframe_meter_count();
/// How an AAX host shows a meter, by AAX's numbers: AAX_EMeterType, AAX_EMeterOrientation and AAX_EMeterBallisticType.
struct PfMeter
{
	uint32_t kind;
	uint32_t orientation;
	uint32_t ballistics;
};
static_assert(sizeof(PfMeter) == 12 && offsetof(PfMeter, ballistics) == 8, "PfMeter is laid out as Rust's");
/// Writes how an AAX host shows the plugin's meter at index to shown and its name into buffer, capacity bytes,
/// nul-terminated, without an instance; whether there is one and its name fit.
bool plugframe_meter(uint32_t index, PfMeter* shown, char* buffer, size_t capacity);

uint32_t plugframe_parameter_count(const PfPlugin* plugin);
PfParameterInfo plugframe_parameter_info(const PfPlugin* plugin, uint32_t index);
/// Writes the name, unit, id or short name, as kind says (PF_LABEL_*), nul-terminated; whether it fit. A name or a short
/// name that does not fit is cut between characters to what does; a unit or an id is not written.
bool plugframe_parameter_label(const PfPlugin* plugin, uint32_t index, uint32_t kind, char* buffer, size_t capacity);
/// The index of the parameter an older plugin's becomes, by id, nul-terminated, as the manifest gives it:
/// plugframe_parameter_count for the host bypass's, and UINT32_MAX for none of the plugin's, which it logs.
uint32_t plugframe_replaced_parameter(const PfPlugin* plugin, const char* id);
/// Writes the numeric ids of the parameters that change as the one at index does into ids, as many as capacity holds,
/// in the plugin's order; returns how many there are.
uint32_t plugframe_parameter_dependents(const PfPlugin* plugin, uint32_t index, uint32_t* ids, uint32_t capacity);
/// Writes the numeric ids of the parameters that say most of the plugin into ids, as many as capacity holds, the first
/// the most; returns how many there are.
uint32_t plugframe_overview(const PfPlugin* plugin, uint32_t* ids, uint32_t capacity);
/// The number of the group the parameter is in, from 1 in the order of each group's first parameter; 0 for none.
uint32_t plugframe_parameter_group(const PfPlugin* plugin, uint32_t index);
/// Writes the name of the group numbered group, nul-terminated; whether there is one and it fit.
bool plugframe_group_name(const PfPlugin* plugin, uint32_t group, char* buffer, size_t capacity);
/// Lays the parameters out on a control surface's pages of size controls by their groups: each group from a page of its
/// own, in the order of its first parameter, the parameters of none as one more group, a group longer than a page
/// going on over the next; then the host bypass on a page of its own. Writes in slots, for each parameter by index and
/// then the bypass, the slot it takes, counted from 0 over the pages, its page slot / size, and UINT32_MAX for one an
/// AAX host does not have; returns how many pages there are, or 0 where size is 0 or capacity is below the parameters
/// and the bypass.
uint32_t plugframe_aax_pages(const PfPlugin* plugin, uint32_t size, uint32_t* slots, uint32_t capacity);
/// The plugin's factory presets: how many, the name of the one at index (nul-terminated, whether it fit), and setting
/// the parameters to it on the main thread, after which the glue gives the host the values and checks the latency;
/// false, the parameters left as they were, where there is none or the plugin's check_state refuses its bytes.
uint32_t plugframe_preset_count(const PfPlugin* plugin);
bool plugframe_preset_name(const PfPlugin* plugin, uint32_t index, char* buffer, size_t capacity);
bool plugframe_apply_preset(const PfPlugin* plugin, uint32_t index);
/// Writes the plain value as text, without the unit, nul-terminated; whether it did: not a text of the parameter's own
/// that does not fit, while one the plugin gives is cut to what does.
bool plugframe_parameter_text(const PfPlugin* plugin, uint32_t index, double value, char* buffer, size_t capacity);
/// Writes the plain value as text with the unit after a space, but a taper's top label alone, as
/// plugframe_parameter_text does: the text for a host that shows no unit of its own.
bool plugframe_parameter_text_with_unit(const PfPlugin* plugin, uint32_t index, double value, char* buffer,
                                        size_t capacity);
bool plugframe_parameter_parse(const PfPlugin* plugin, uint32_t index, const char* text, double* value);
double plugframe_parameter_value(const PfPlugin* plugin, uint32_t index);
/// Sets the plain value from frame frame of the next block on, as a host's automation within a block does: at once at
/// frame 0, or while no block is being processed. A parameter that changes the latency changes at once; whether it is
/// one, after which the glue checks the latency on its host's main thread, with plugframe_update_latency. On any
/// thread, the audio thread too, neither waiting nor allocating.
bool plugframe_set_parameter_at(const PfPlugin* plugin, uint32_t index, double value, uint32_t frame);
double plugframe_parameter_normalized(const PfPlugin* plugin, uint32_t index);
/// A plain value's normalized value along the parameter's taper, and back.
double plugframe_parameter_to_normalized(const PfPlugin* plugin, uint32_t index, double value);
double plugframe_parameter_to_plain(const PfPlugin* plugin, uint32_t index, double value);
/// Sets the normalized value an AAX host gives at once; whether that changed the latency, checked only when
/// check_latency, off the audio thread. Pro Tools gives a value back in steps of 1/(2^32 - 1), its most a step below 1: a
/// value within a step and a half of the parameter's is that value, and any other is taken as float holds it, as is the
/// value plugframe_parameter_to_plain is given.
bool plugframe_set_normalized(const PfPlugin* plugin, uint32_t index, double value, bool check_latency);
/// Sets the host bypass, on any thread: AAX sets it on the audio thread, with the buffer it applies to.
void plugframe_set_bypass(const PfPlugin* plugin, bool bypassed);
/// Turns the host bypass off and has it stay off, whatever sets it from then, a state or the editor among them: for an
/// insert whose host bypasses none of its layouts. Called once, before processing is set up.
void plugframe_refuse_bypass(const PfPlugin* plugin);
/// Keeps the plain value the host gave the parameter at index, the host bypass's being the plugin's parameter count, for
/// plugframe_take_change to give with the audio of state or later, in place of the change kept before. States count up
/// from one change of the audio's parameters to the next.
void plugframe_keep_change(const PfPlugin* plugin, uint32_t index, double value, int64_t state);
/// Writes into value the plain value last kept for the parameter at index, where the audio at state has come to its
/// state; whether there was one, which is given once. On the audio thread, neither waiting nor allocating.
bool plugframe_take_change(const PfPlugin* plugin, uint32_t index, int64_t state, double* value);
/// Gives the callbacks the editor's edits reach the host by; they may be called until the instance is freed.
void plugframe_set_edits(const PfPlugin* plugin, PfEdits edits);
/// Gives the plugin its context outside the editor, whose edits reach the host through the callbacks plugframe_set_edits
/// gave; on the host's main thread, once the host's parameters are there to take them.
void plugframe_host_connected(const PfPlugin* plugin);
/// On the host's main thread: tells the host the edits the plugin made through its ParameterEdits since the last call,
/// through the callbacks plugframe_set_edits gave, as the editor's are, with or without an editor open; until those are
/// given, the edits wait. The callbacks do not free the instance.
void plugframe_take_edits(const PfPlugin* plugin);
/// On the host's main thread, after the notices and the edits: calls the plugin's on_main_thread where it asked for
/// that since the last call, its context's edits reaching the host through the callbacks plugframe_set_edits gave;
/// until those are given, the call waits. The plugin may have the host free the instance within it, as a modal dialog
/// does: the caller reaches nothing of it after.
void plugframe_call_main_thread(const PfPlugin* plugin);

/// Sets up processing for the main input in input and the output in output, PF_LAYOUT_NONE for none, as an instrument
/// has no input and a MIDI effect no audio, and the key in key, PF_LAYOUT_NONE keeping the key's; whether the plugin
/// takes the layouts and can run so. Not called during plugframe_process.
bool plugframe_prepare(const PfPlugin* plugin, double sample_rate, uint32_t input, uint32_t output, uint32_t key,
                       uint32_t max_frames);
/// Sets up processing for channels channels, 2 to PF_MAX_CHANNELS, each with a processor of its own made for mono in
/// and out, and the key as plugframe_prepare does; whether the plugin allows it (plugframe_processor_per_channel) and
/// can run so. Until processing is set up again or ends, plugframe_process takes as many inputs and outputs, in one
/// order, and gives each processor its channel, with the whole of the key, of the auxiliary inputs, of the parameter
/// changes and of the events; the key's and the auxiliary inputs' buffers are then no output's. The latency and the
/// tail are the instance's, and the meters the most of the channels'. Not called during plugframe_process.
bool plugframe_prepare_per_channel(const PfPlugin* plugin, double sample_rate, uint32_t channels, uint32_t key,
                                   uint32_t max_frames);
/// The number of the main output's layout, mono for a plugin without audio: the plugin's default until
/// plugframe_prepare sets up another.
uint32_t plugframe_layout(const PfPlugin* plugin);
/// The number of the main input's layout, PF_LAYOUT_NONE for none: the plugin's default until plugframe_prepare sets up
/// another.
uint32_t plugframe_input_layout(const PfPlugin* plugin);
/// The layout of a clip of channels channels, as a host that tells only how many gives it: the first of the plugin's
/// layouts that are the same in and out (its BUSES, or else its LAYOUTS) with as many; PF_LAYOUT_NONE where none has.
uint32_t plugframe_layout_of(const PfPlugin* plugin, uint32_t channels);
/// Ends processing until it is set up again. Not called during plugframe_process.
void plugframe_stop(const PfPlugin* plugin);
/// Makes the processor again for the processing set up, as at a new AudioSuite pass or once the host took a new
/// latency, in place of the one there; whether it could. One that cannot be made leaves the one there. Not called during
/// plugframe_process.
bool plugframe_restart(const PfPlugin* plugin);
/// On the host's main thread, while processing is set up: where the parameters give another latency than the host was
/// told, makes the processor with it in place of the one there, the latency then the one told; whether it changed. One
/// that cannot be made leaves the processor and the latency as they are. Not called during plugframe_process.
bool plugframe_restart_for_latency(const PfPlugin* plugin);
/// Clears what the processor holds of the audio, keeping its set-up; on any thread, allocating nothing.
void plugframe_reset(const PfPlugin* plugin);
void plugframe_set_offline(const PfPlugin* plugin, bool offline);
/// On the host's main thread, for an insert's instance, which the host switches to offline processing and back without
/// setting it up again: processes offline from now, or in real time again, and sets the processing up again in that
/// mode with the same buses and blocks, so that the latency is the mode's; whether it did, after which the glue tells
/// the host the latency. It does not for an AudioSuite instance, where the mode is already so, or before processing is
/// set up, which then takes the mode.
bool plugframe_switch_offline(const PfPlugin* plugin, bool offline);
/// Tells the plugin the track the host has the instance on: its name and the instance's own as UTF-8, each null for
/// none the host gives, and the group of instances the host runs as one there, 0 for none it tells of: at once on the
/// host's main thread, as on_main_thread says this is, and otherwise at the next plugframe_tell_deferred.
void plugframe_set_track(const PfPlugin* plugin, const char* name, const char* instance_name, uint64_t instance_group,
                         bool on_main_thread);
/// Tells the plugin the host it runs in, its name and version as UTF-8, each null where the host does not tell it,
/// beside the language told, when plugframe_set_track tells the track's.
void plugframe_set_host(const PfPlugin* plugin, const char* name, const char* version, bool on_main_thread);
/// Tells the plugin the language the host shows itself in, as UTF-8, as Pro Tools writes it: null or empty where the
/// host does not tell it, beside the name and the version told, when plugframe_set_track tells the track's.
void plugframe_set_host_language(const PfPlugin* plugin, const char* language, bool on_main_thread);
/// Tells the plugin the file of the project the instance is in, as UTF-8, as the host writes it: null or empty for a
/// project without one, when plugframe_set_track tells the track's name.
void plugframe_set_project_path(const PfPlugin* plugin, const char* path, bool on_main_thread);
/// On the host's main thread, at each tick of the glue's timer: tells the plugin the track's name, the host and the
/// project set last off that thread, where it is yet to be told of them.
void plugframe_tell_deferred(const PfPlugin* plugin);
/// What plugframe_set_role takes.
const uint32_t PF_ROLE_AUDIOSUITE = 1;
/// Tells the plugin what the instance is to its host, before processing is set up or the editor opens; an AudioSuite
/// instance processes offline from then, its blocks neither playing nor at a position: each clip starts over as its pass
/// does.
void plugframe_set_role(const PfPlugin* plugin, uint32_t role);
/// Holds the key's key_channels channels, each of frames samples, for the block: null for none. Then processes a block
/// of frames frames, the outputs in place. Where the main input set up has the output's layout, each input channel is
/// copied to its output first, unless they are the same; where it has another, or there is none, the plugin reads the
/// inputs apart, and the outputs start silent. The channels are in plugframe's order of the layouts set up. The key and
/// the inputs may be in an output's buffer: they are held before the outputs are written. A block of no frames is
/// processed only for the events plugframe_push_midi gave it; a MIDI effect's has no channels, and null pointers.
/// Without the outputs of a plugin that has outputs, or an input of the output's layout, no block is processed: the
/// parameter changes held for it take effect at once, and the events held for it reach the plugin in a block of no
/// frames, at its start. While processing is not active, as while plugframe_restart makes the new processor, no block
/// is processed either, and outputs apart from the input are silence; while plugframe_reset runs, or processing is
/// being set up, every output is. aux_inputs holds aux_input_count of the plugin's auxiliary inputs, and aux_outputs
/// aux_output_count of its auxiliary outputs, in its order, each the channels of its layout, frames samples each, or
/// null for one the host does not give or take; either array may be null for none. The auxiliary inputs are held before
/// the outputs are written; the auxiliary outputs are written over, and are silence when no block is processed.
/// Returns whether the host is to go on as ever: not where the processor could not process the block, which the outputs
/// then hold as it left them.
bool plugframe_process(const PfPlugin* plugin, const float* const* inputs, uint32_t input_channels,
                       float* const* outputs, uint32_t output_channels, uint32_t frames, const float* const* key,
                       uint32_t key_channels, const float* const* const* aux_inputs, uint32_t aux_input_count,
                       float* const* const* aux_outputs, uint32_t aux_output_count, PfTransport transport);
/// On the audio thread, before plugframe_process: gives the next block the MIDI message of len bytes at data, at offset
/// frames from its first, a channel message or a whole system exclusive one (0xF0 to 0xF7); whether the plugin took it.
/// A plugin that takes no notes and MIDI, a system message other than system exclusive, and a full block take none.
bool plugframe_push_midi(const PfPlugin* plugin, uint32_t offset, const uint8_t* data, size_t len);
/// On the audio thread, before plugframe_process: starts a note in the next block, at offset frames from its first, on
/// channel, its lowest 4 bits: its key pitch rounded, in semitones as keys are, with how far the pitch is off it as the
/// note's tuning, and its velocity MIDI's 0 to 127, at least 1. Returns the note's id, which the plugin gets with it,
/// neither 0 nor 0xFFFFFFFF; 0 where the note was not taken, as plugframe_push_midi takes none, or for a pitch or a
/// velocity that is not finite.
uint32_t plugframe_start_note(const PfPlugin* plugin, uint32_t offset, uint32_t channel, double pitch, double velocity);
/// What became of the note plugframe_stop_note was to end: nothing, as plugframe_start_note gives no note the id; its
/// end was given to the next block; or its end was not taken, as plugframe_push_midi takes none.
const uint32_t PF_NOTE_UNKNOWN = 0;
const uint32_t PF_NOTE_STOPPED = 1;
const uint32_t PF_NOTE_NOT_TAKEN = 2;
/// On the audio thread, before plugframe_process: ends the note plugframe_start_note gave id, on the channel it started
/// on, in the next block at offset frames from its first; PF_NOTE_*.
uint32_t plugframe_stop_note(const PfPlugin* plugin, uint32_t offset, uint32_t id);
/// How plugframe_output_midi hands the glue each event: send is called with context, the event's offset in frames from
/// the block's first, and its bytes, valid for the call alone.
struct PfMidiSender {
	void* context;
	void (*send)(void* context, uint32_t offset, const uint8_t* data, size_t len);
};
/// On the audio thread, after plugframe_process: hands sender each event the block sent through the MIDI output at
/// output that MIDI can say, in the order of their offsets, a channel message's two or three bytes or a whole system
/// exclusive message's; none when the call processed no block.
void plugframe_output_midi(const PfPlugin* plugin, uint32_t output, PfMidiSender sender);
/// On the audio thread, before plugframe_process: gives the next block the messages of the count words of Universal MIDI
/// Packets at words, whole packets one after another, at offset frames from its first: MIDI 1.0's and 2.0's channel
/// messages and system exclusive data, whose messages go on over packets and calls, all of group 0.
void plugframe_push_packets(const PfPlugin* plugin, uint32_t offset, const uint32_t* words, size_t count);
/// A MIDI message an AU's host maps to a parameter, as AudioToolbox's AUParameterMIDIMapping lays it out, which the AU
/// glue asserts: at any address.
struct PfMidiMapping {
	uint32_t scope;
	uint32_t element;
	/// The parameter's id.
	uint32_t parameter;
	uint32_t flags;
	float sub_range_min;
	float sub_range_max;
	uint8_t status;
	uint8_t data1;
	uint8_t reserved1;
	uint8_t reserved2;
	uint32_t reserved3;
};
/// What plugframe_au_change_midi_mappings does with the mappings given: puts them in place of all there, puts each in
/// place of its parameter's, or takes the mapping of each one's parameter away.
const uint32_t PF_MAPPINGS_REPLACE = 0;
const uint32_t PF_MAPPINGS_ADD = 1;
const uint32_t PF_MAPPINGS_REMOVE = 2;
/// Replaces the table only where every entry is usable.
const uint32_t PF_MAPPINGS_SET_ALL = 3;
/// The messages the host maps to parameters, one a parameter at most, for a plugin that takes notes and MIDI: each
/// message given to the next block sets the parameters mapped to it from its frame, as the host's automation does, and
/// reaches the plugin too. None of these is called on the audio thread.
///
/// Writes the mappings in the parameters' order, up to capacity, and returns how many there are, which a message
/// learned meanwhile may change from a call to the next.
uint32_t plugframe_au_midi_mappings(const PfPlugin* plugin, PfMidiMapping* mappings, uint32_t capacity);
/// Changes the mappings by the count at mappings, as how says (PF_MAPPINGS_*). For PF_MAPPINGS_SET_ALL, whether
/// the whole table was accepted. For the others, whether any mapping changed, ignoring unusable entries.
bool plugframe_au_change_midi_mappings(const PfPlugin* plugin, uint32_t how, const PfMidiMapping* mappings,
                                       size_t count);
/// Has the next message that can be mapped become mapping's, whose own is not read, in place of its parameter's
/// mapping; null learns nothing. Either forgets the mapping learned before and the one that was to be. Whether one is to
/// be learned: not one plugframe_au_change_midi_mappings leaves out.
bool plugframe_au_learn_midi_mapping(const PfPlugin* plugin, const PfMidiMapping* mapping);
/// Writes the mapping learned; whether there is one since plugframe_au_learn_midi_mapping last asked.
bool plugframe_au_learned_midi_mapping(const PfPlugin* plugin, PfMidiMapping* mapping);
/// On the host's main thread: whether a mapping was learned since the last call, for the host to be told.
bool plugframe_au_take_learned(const PfPlugin* plugin);
/// On the host's main thread: writes the indices of the parameters mapped messages moved since the last call, each once
/// and only once the parameter has its value, up to capacity, the rest left for the next call; how many it wrote.
uint32_t plugframe_au_take_moved(const PfPlugin* plugin, uint32_t* indices, uint32_t capacity);
/// How plugframe_output_packets hands the glue each packet: send is called with context, the event's offset in frames
/// from the block's first, and the packet's words, valid for the call alone.
struct PfPacketSender {
	void* context;
	void (*send)(void* context, uint32_t offset, const uint32_t* words, size_t count);
};
/// As plugframe_output_midi, in Universal MIDI Packets of group 0, of MIDI 2.0's messages if midi_2_0 and else of MIDI
/// 1.0's; once a block for each output.
void plugframe_output_packets(const PfPlugin* plugin, uint32_t output, bool midi_2_0, PfPacketSender sender);
/// After plugframe_process, on the audio thread: how far the processor lowered the gain over the block, at most, as a
/// host's meter takes it, from 0 for none toward 1, as 1 less the gain.
float plugframe_gain_reduction_level(const PfPlugin* plugin);
/// After plugframe_process, on the audio thread: each of the plugin's meters over the block, in its order, as a host's
/// meter takes it, from 0 for none to 1 for full (a gain reduction as 1 less the gain), into levels, up to count.
void plugframe_meter_levels(const PfPlugin* plugin, float* levels, uint32_t count);
/// The kinds of curve a plugin gives its host to draw: an equalizer's gain in dB by the frequency in Hz, the level a
/// dynamics plugin gives by its input's, and how far it lowers the gain by its input's level, both in dB.
const uint32_t PF_CURVE_EQUALIZER = 0;
const uint32_t PF_CURVE_DYNAMICS = 1;
const uint32_t PF_CURVE_REDUCTION = 2;
/// A curve's meter where it has none.
const uint32_t PF_NO_METER = UINT32_MAX;
/// A curve's axes and the meters along them, by their indices among the plugin's (plugframe_meter).
struct PfCurve
{
	float across_min;
	float across_max;
	float up_min;
	float up_max;
	uint32_t across_meter;
	uint32_t up_meter;
};
static_assert(sizeof(PfCurve) == 24 && offsetof(PfCurve, across_meter) == 16, "PfCurve is laid out as Rust's");
/// Writes the axes and the meters of the plugin's curve of kind (PF_CURVE_*) to curve; whether the plugin has one.
bool plugframe_curve(const PfPlugin* plugin, uint32_t kind, PfCurve* curve);
/// Notes the normalized value the host has for the parameter at index, or for the host bypass at the plugin's parameter
/// count, which the curves are drawn and the equalizer's bands given for from now; plugframe_restore has them so for the
/// values it sets. On any thread.
void plugframe_set_curve_parameter(const PfPlugin* plugin, uint32_t index, double value);
/// Writes the plugin's curve of kind (PF_CURVE_*) at each of inputs to values, count of each, two arrays apart; whether
/// the plugin has one. On any thread but the audio one, on several at a time.
bool plugframe_curve_values(const PfPlugin* plugin, uint32_t kind, const float* inputs, float* values, uint32_t count);
/// The kinds of an equalizer's band.
const uint32_t PF_BAND_HIGH_PASS = 0;
const uint32_t PF_BAND_LOW_SHELF = 1;
const uint32_t PF_BAND_BELL = 2;
const uint32_t PF_BAND_HIGH_SHELF = 3;
const uint32_t PF_BAND_LOW_PASS = 4;
const uint32_t PF_BAND_NOTCH = 5;
/// Whether a band is in: it shapes the sound, it has its place and changes nothing, or the sound does not go through it.
const uint32_t PF_BAND_ON = 0;
const uint32_t PF_BAND_BYPASSED = 1;
const uint32_t PF_BAND_REMOVED = 2;
/// Writes the kind and the state, each one of PF_BAND_*, of the band of the plugin's equalizer the parameter at index is
/// one of; whether it is one of a band, and nothing written where it is not. On any thread but the audio one, on several
/// at a time.
bool plugframe_equalizer_band(const PfPlugin* plugin, uint32_t index, uint32_t* kind, uint32_t* state);
/// A frequency in Hz a host asks an equalizer's gain at, and the gain in dB: AU's AudioUnitFrequencyResponseBin.
struct PfResponseBin
{
	double frequency;
	double magnitude;
};
static_assert(sizeof(PfResponseBin) == 16 && offsetof(PfResponseBin, magnitude) == 8,
              "PfResponseBin is laid out as Rust's");
/// Writes the gain of the plugin's equalizer's curve at the frequency of each of the count bins, up to the first with a
/// negative one, which it and those after it are left past: a frequency that is not finite has the least of the curve's
/// axis up. Whether the plugin has the curve. On any thread but the audio one.
bool plugframe_frequency_response(const PfPlugin* plugin, PfResponseBin* bins, uint32_t count);
uint32_t plugframe_latency(const PfPlugin* plugin);
/// Notes the latency the parameters give now; whether it changed.
bool plugframe_update_latency(const PfPlugin* plugin);
/// The latency in samples processing set up at sample_rate for input and output, as plugframe_prepare takes them, would
/// have in real time, before it is, as the AAX plugin is described; 0 for layouts the plugin does not take.
uint32_t plugframe_latency_at(const PfPlugin* plugin, double sample_rate, uint32_t input, uint32_t output);
/// The tail in samples at the processing set up; -1 for an infinite one. It never waits.
int64_t plugframe_tail(const PfPlugin* plugin);
/// The tail in samples processing set up at sample_rate in layout would have, before it is, as an AudioSuite host asks;
/// -1 for an infinite one, 0 for no layout.
int64_t plugframe_tail_at(const PfPlugin* plugin, double sample_rate, uint32_t layout);
/// The head in samples processing set up at sample_rate in layout would have, before it is, as an AudioSuite host asks:
/// how far ahead of the selection its render may start, at most the latency; 0 for no layout.
uint32_t plugframe_head_at(const PfPlugin* plugin, double sample_rate, uint32_t layout);
/// On the host's main thread: notes the tail now as the one the host is told of; whether it changed, which the glue
/// tells its host.
bool plugframe_update_tail(const PfPlugin* plugin);

/// On the host's main thread: the level of the noise the plugin makes by itself, as an amplitude, 0 for none and at most
/// 1, which the glue tells its host as the instance is made and at each PF_NOTICE_NOISE_FLOOR.
double plugframe_noise_floor(const PfPlugin* plugin);

/// What plugframe_take_notices gives: the plugin's latency, its tail, its state beside its parameters, the names it
/// gives its parameters, the texts it gives their values, the names it gives its auxiliary buses, or its noise floor
/// changed.
const uint32_t PF_NOTICE_LATENCY = 1;
const uint32_t PF_NOTICE_TAIL = 2;
const uint32_t PF_NOTICE_STATE = 4;
const uint32_t PF_NOTICE_PARAMETER_NAMES = 8;
const uint32_t PF_NOTICE_PARAMETER_TEXTS = 16;
const uint32_t PF_NOTICE_AUX_NAMES = 64;
const uint32_t PF_NOTICE_NOISE_FLOOR = 128;
/// On the host's main thread: the notices the plugin gave since the last call, each once, as PF_NOTICE_* bits. The glue
/// tells its host of those its format has a call for, the latency through plugframe_update_latency; AAX has none for
/// the tail, which it reads at each AudioSuite render without handles, and none for the auxiliary buses' names.
uint32_t plugframe_take_notices(const PfPlugin* plugin);
/// Writes the name the plugin gives now, in place of its own, to its auxiliary input at index if input, or to its
/// auxiliary output, into buffer, capacity bytes, nul-terminated, cut between characters to what fits; whether it gives
/// one.
bool plugframe_given_aux_name(const PfPlugin* plugin, bool input, uint32_t index, char* buffer, size_t capacity);

struct PfTimer;
/// Calls tick with context every few tens of milliseconds on this thread, the host's main thread, as it runs its run
/// loop or dispatches its messages, until plugframe_timer_stop on this thread; a tick within a tick is skipped. Null
/// where the system makes no timer.
PfTimer* plugframe_timer_start(void* context, void (*tick)(void* context));
/// Stops the timer: tick is not called again. Null stops nothing.
void plugframe_timer_stop(PfTimer* timer);

PfBytes plugframe_save(const PfPlugin* plugin, bool preset);
void plugframe_bytes_free(PfBytes bytes);
/// What plugframe_restore changed: nothing, the bytes not a state plugframe saved, of a newer version of the plugin's
/// state, or one the plugin's migrate or check_state refused; the whole state; or the parameters alone, the plugin not taking back its own part. Unless nothing, the glue tells its host the parameters' values;
/// unless all, it reports an error.
const uint32_t PF_RESTORED_NOTHING = 0;
const uint32_t PF_RESTORED_ALL = 1;
const uint32_t PF_RESTORED_PARAMETERS = 2;
uint32_t plugframe_restore(const PfPlugin* plugin, const uint8_t* data, size_t len, bool preset);
/// As plugframe_restore, for bytes that may be no state at all: PF_RESTORED_NOTHING, without a warning in the log, for
/// bytes that are neither plugframe's state nor one the plugin adopts.
uint32_t plugframe_restore_known(const PfPlugin* plugin, const uint8_t* data, size_t len, bool preset);
/// Whether restoring a project's state as a preset would leave the parameters and the plugin's settings as they are, as
/// Pro Tools' Compare asks of a .tfx preset, which holds a project's state.
bool plugframe_matches_as_preset(const PfPlugin* plugin, const uint8_t* data, size_t len);

/// The plugin's analysis of clips, as an analysis AudioSuite plugin runs it: plugframe_analysis_run as the host starts a
/// run over the clips selected; then for each clip plugframe_analysis_begin with its layout, which returns whether it is
/// analysed, plugframe_analysis_add for each block of its channels in plugframe's order, and plugframe_analysis_end,
/// only after a begin that returned true.
void plugframe_analysis_run(const PfPlugin* plugin);
bool plugframe_analysis_begin(const PfPlugin* plugin, double sample_rate, uint32_t layout);
void plugframe_analysis_add(const PfPlugin* plugin, const float* const* inputs, uint32_t channels, uint32_t frames);
void plugframe_analysis_end(const PfPlugin* plugin);
/// The host ended the run.
void plugframe_analysis_end_run(const PfPlugin* plugin);

/// The host starts a preview, or ended it, before the passes it makes for it: the renders that begin from now on have it
/// in their processors' set-up, and with analysis, for the analysis AudioSuite plugin's instance, the analysis is told
/// where it changed. Not called during plugframe_render.
void plugframe_set_preview(const PfPlugin* plugin, bool previewing, bool analysis);

/// How the glue reads the clip a render processes: read writes up to frames frames from location, in frames from the
/// clip's start, into each of channels, and as many of the key's, at the same location, to key where it is not null,
/// and returns how many it wrote: fewer, or none, where it has no more. The clip is length frames long, past which the
/// reader may give what the track has there.
struct PfClipReader {
	void* context;
	uint32_t (*read)(void* context, int64_t location, uint32_t frames, float* const* channels, float* key);
	int64_t length;
};
/// What plugframe_render returns: the window is rendered; the channels are not the layout's, and nothing is written; or
/// the processor could not process a block, and the outputs hold what it left in them.
const uint32_t PF_RENDER_DONE = 0;
const uint32_t PF_RENDER_REFUSED = 1;
const uint32_t PF_RENDER_FAILED = 2;
/// An AudioSuite render through the processing, as each AudioSuite plugin, the processing one and the analysis one,
/// runs it: before each clip, plugframe_render_begin with its layout, how far ahead of the clip the render starts and
/// whether a plugin that scans clips scans it, which sets processing up afresh as plugframe_prepare does and returns
/// whether the plugin can run so; then plugframe_render for each window of the clip, at its location in frames from
/// the clip's start, negative ahead of it, which writes the processor's output for it, aligned: the processor reads
/// ahead of the window by its latency. Ahead of the clip the reader gives what the host gives there. The first
/// window's render reads the whole clip for the processor to scan first, where it scans. The reader and the outputs
/// have the channels in plugframe's order. With keyed, the reader gives the key too, which the processor reads as its
/// block's key, in step with the clip.
/// plugframe_render returns one of PF_RENDER_*; without outputs or frames it writes nothing, and is done.
bool plugframe_render_begin(const PfPlugin* plugin, double sample_rate, uint32_t layout, uint32_t max_frames,
                            uint32_t ahead, bool scan);
uint32_t plugframe_render(const PfPlugin* plugin, PfClipReader reader, float* const* outputs, uint32_t channels,
                          bool keyed, int64_t location, uint32_t frames);

/// Whether the plugin has an editor, which it makes the first time; on the host's main thread.
bool plugframe_has_editor(const PfPlugin* plugin);
/// The size the plugin's editor opens at; zero for a plugin without one. Not called while the editor opens.
PfSize plugframe_editor_size(const PfPlugin* plugin);
/// The least size the plugin's editor takes as it is resized; zero for one without resize limits, which has the size it
/// sets, and for a plugin without an editor. Not called while the editor opens.
PfSize plugframe_editor_least_size(const PfPlugin* plugin);
/// On the main thread, opens the editor in parent, an NSView on macOS, an HWND on Windows; null for a plugin without one
/// or one that did not open. host may be called until the editor is closed.
PfEditor* plugframe_editor_open(const PfPlugin* plugin, void* parent, PfEditorHost host);
/// On the main thread, gives an open editor the scale of the host's view, the pixels in a logical one, as the editor
/// opens and as it changes; the editor keeps its logical size. A scale that is not finite and above 0 is ignored.
void plugframe_editor_set_scale(PfEditor* editor, double scale);
void plugframe_editor_close(PfEditor* editor);

}

// The Rust side asserts the same layouts, so that a field changed on one side only stops the build.
static_assert(sizeof(PfEdits) == 56 && offsetof(PfEdits, begin) == 8 && offsetof(PfEdits, perform) == 16 &&
                  offsetof(PfEdits, end) == 24 && offsetof(PfEdits, request_analysis) == 32 &&
                  offsetof(PfEdits, request_transport) == 40 && offsetof(PfEdits, request_render) == 48,
              "PfEdits as the Rust side lays it out");
static_assert(sizeof(PfSize) == 16 && offsetof(PfSize, height) == 8, "PfSize as the Rust side lays it out");
static_assert(sizeof(PfEditorHost) == 32 && offsetof(PfEditorHost, resize) == 8 &&
                  offsetof(PfEditorHost, mouse) == 16 && offsetof(PfEditorHost, hover) == 24,
              "PfEditorHost as the Rust side lays it out");
static_assert(sizeof(PfBytes) == 16 && offsetof(PfBytes, len) == 8, "PfBytes as the Rust side lays it out");
static_assert(sizeof(PfMidiSender) == 16 && offsetof(PfMidiSender, send) == 8,
              "PfMidiSender as the Rust side lays it out");
static_assert(sizeof(PfPacketSender) == 16 && offsetof(PfPacketSender, send) == 8,
              "PfPacketSender as the Rust side lays it out");
static_assert(sizeof(PfClipReader) == 24 && offsetof(PfClipReader, read) == 8 && offsetof(PfClipReader, length) == 16,
              "PfClipReader as the Rust side lays it out");
static_assert(sizeof(PfTransport) == 120 && offsetof(PfTransport, recording) == 1 &&
                  offsetof(PfTransport, looping) == 2 && offsetof(PfTransport, has_position) == 3 &&
                  offsetof(PfTransport, timecode_frames) == 4 && offsetof(PfTransport, position) == 8 &&
                  offsetof(PfTransport, tempo) == 16 && offsetof(PfTransport, timecode_start) == 24 &&
                  offsetof(PfTransport, timecode_pulled_down) == 32 && offsetof(PfTransport, timecode_drop) == 33 &&
                  offsetof(PfTransport, has_beats) == 34 && offsetof(PfTransport, has_bar_start) == 35 &&
                  offsetof(PfTransport, has_loop_range) == 36 &&
                  offsetof(PfTransport, scrubbing) == 37 && offsetof(PfTransport, metronome) == 38 &&
                  offsetof(PfTransport, record_enabled) == 39 &&
                  offsetof(PfTransport, time_signature_numerator) == 40 &&
                  offsetof(PfTransport, time_signature_denominator) == 44 && offsetof(PfTransport, beats) == 48 &&
                  offsetof(PfTransport, bar_start) == 56 && offsetof(PfTransport, loop_start) == 64 &&
                  offsetof(PfTransport, loop_end) == 72 &&
                  offsetof(PfTransport, selection_start) == 80 && offsetof(PfTransport, selection_end) == 88 &&
                  offsetof(PfTransport, feet_frames_start) == 96 && offsetof(PfTransport, feet_frames) == 104 &&
                  offsetof(PfTransport, bar_number) == 108 && offsetof(PfTransport, has_selection) == 112 &&
                  offsetof(PfTransport, has_bar_number) == 113 &&
                  offsetof(PfTransport, feet_frames_pulled_down) == 114 &&
                  offsetof(PfTransport, key_signature) == 116,
              "PfTransport as the Rust side lays it out");
static_assert(sizeof(PfParameterInfo) == 64 && offsetof(PfParameterInfo, steps) == 4 &&
                  offsetof(PfParameterInfo, min) == 8 && offsetof(PfParameterInfo, max) == 16 &&
                  offsetof(PfParameterInfo, default_value) == 24 && offsetof(PfParameterInfo, automatable) == 32 &&
                  offsetof(PfParameterInfo, toggle) == 33 &&
                  offsetof(PfParameterInfo, surface_steps) == 36 &&
                  offsetof(PfParameterInfo, in_presets) == 40 && offsetof(PfParameterInfo, choices) == 44 &&
                  offsetof(PfParameterInfo, flags) == 48 && offsetof(PfParameterInfo, ring) == 52 &&
                  offsetof(PfParameterInfo, unit) == 56 && offsetof(PfParameterInfo, au_display) == 60,
              "PfParameterInfo as the Rust side lays it out");
