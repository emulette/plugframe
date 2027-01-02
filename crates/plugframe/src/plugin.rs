//! What a plugin implements: its description, the processor the host's audio thread runs, its latency and tail, and
//! the state it keeps beside its parameters.
//!
//! What hosts do that the contracts here come from:
//!
//! - **Key.** A VST3 host turns the bus of a key that is not routed off, and Pro Tools gives none, while a CLAP host
//!   that does not turn the port off, and an AU host that keeps the element connected, give silence.
//! - **AudioSuite.** Pro Tools renders on its main thread. With handles, it takes an output longer than the selection
//!   as longer handles, and a clip that started ahead of the selection would slip: `Plugin::head` is used without them
//!   alone.
//! - **Track.** Most hosts tell the track after they restore the state as they open a project; Pro Tools tells it
//!   before, and as it duplicates a track first tells a passing name, the duplicate's own coming after the restore.
//! - **Off the main thread.** Pro Tools restores an AAX plugin off the main thread as it opens a session, inserts the
//!   plugin and duplicates its track.
//! - **Offline edits.** Cubase and Nuendo set the I/O mode to offline processing for Direct Offline Processing alone;
//!   their Export, Render in Place and Freeze process offline without it.

use std::error::Error;

use crate::analysis::Analysis;
use crate::articulation::Articulations;
use crate::block::Block;
use crate::curve::{Curve, CurveKind};
use crate::editor::{Editor, EditorContext};
use crate::edits::ParameterEdits;
use crate::equalizer::EqualizerBand;
use crate::host::Host;
use crate::layout::{AuxBus, AuxDirection, Buses, Layout};
use crate::meter::Meter;
use crate::note_expressions::NoteExpressionLane;
use crate::notifier::HostNotifier;
use crate::parameter::Parameter;
use crate::parameters::Parameters;
use crate::preset::{self, Preset};
use crate::project::Project;
use crate::state::Saved;
use crate::track::Track;

/// Whether the host processes in real time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProcessMode {
    /// In real time, as the host plays or records. A host may say real time yet process faster than playback, off its
    /// audio thread, as it renders a take's effects into the take: a plugin that learns from what it hears learns then
    /// too.
    Realtime,
    /// Ahead of playback, as fast as the plugin can: a host's prefetch.
    Prefetch,
    /// Faster than real time: a bounce or an export. Not every host says so as it exports: a plugin may be told real
    /// time while the host exports.
    Offline,
}

/// What an instance is to its host: Pro Tools makes an AAX plugin's instances as inserts and as its AudioSuite plugin,
/// which analyses the clips first for a plugin with an `Analysis`; every other host makes inserts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Role {
    /// Processing the track's audio as it plays.
    Insert,
    /// Processing the clips selected, offline, each from a fresh start; analysing them first, through the plugin's
    /// `Analysis`, for a plugin with one.
    AudioSuite,
}

/// What the host set processing up with.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Setup {
    /// The sample rate, in hertz.
    pub sample_rate: f64,
    /// The most frames a block has: the host's most, from 1 to 65,536, a host's longer blocks reaching the processor in
    /// parts, and a host's most of none taken as 1.
    pub max_frames: usize,
    /// The layout of the main output, and of the input where they are the same: one of `Plugin::LAYOUTS`, or an output
    /// of `Plugin::BUSES` for a plugin that lists them. A block has its channels, in its order. `Layout::Mono` for a
    /// plugin without audio (`Buses::NONE`), whose blocks have no channels.
    pub layout: Layout,
    /// The layout of the main input; `None` for a plugin without an input, an instrument or a MIDI effect. Where it is
    /// not `layout`, a block's channels start silent and `Block::input` gives the input.
    pub input: Option<Layout>,
    /// The layout of the key input the host chose, for a plugin with one (`Plugin::SIDECHAIN`): mono, stereo or one
    /// of the plugin's main layouts, of `Plugin::LAYOUTS`, or of the inputs and outputs of `Plugin::BUSES` where it lists
    /// them. `None` for a plugin without a key input.
    pub key: Option<Layout>,
    /// Whether the host processes in real time, as it set processing up. A block's mode is the host's for that block
    /// (`Block::mode`), which may differ from this, as for a host that bounces while it plays in real time, or that
    /// processes a remote round trip offline. The latency and the tail are the processor's from this set-up, whatever
    /// a block's mode.
    pub mode: ProcessMode,
    /// What the instance is to its host, as `Plugin::set_role` learned it: `Role::Insert` unless Pro Tools made it as
    /// its AudioSuite plugin.
    pub role: Role,
    /// Whether the host processes with the instance offline as an edit, as Cubase's Direct Offline Processing does a
    /// clip, both with the instance whose editor auditions the edit and with the one that applies it. Only a VST3 host
    /// says so, by its I/O mode, and not for a bounce or an export; always `false` in CLAP, AU and AAX.
    pub offline_edit: bool,
    /// Whether the host renders for the user to listen, as Pro Tools' Preview of an AudioSuite plugin does, and not for
    /// a clip that stays, for which the plugin may take a costlier processing. Only AAX says so; always `false` in the
    /// other formats and in an insert.
    pub preview: bool,
}

/// How long the plugin goes on sounding after its input falls silent: on the output's timeline, how long the output
/// goes on after the input's end, its latency not counted. A lookahead limiter whose output ends as its input, delayed by
/// its latency, has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Tail {
    /// It falls silent with its input.
    None,
    /// It sounds for so many samples more.
    Samples(u32),
    /// It may sound on for ever, as a generator or an endless reverb does.
    Infinite,
}

/// What the host keeps a state for.
///
/// Hosts do not all tell them apart: some give a preset as `Project`, and some neither save nor restore a state,
/// keeping the parameters' values alone. Keep what makes the sound in parameters, and the state for what a session adds.
///
/// `Preset` is the kind that holds less: a plugin that keeps more in a project than in a preset tests for `Preset`, so
/// that a duplicate keeps what a project does. A preset's state may hold a project's bytes (`Plugin::restore`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StateKind {
    /// The session: everything the instance holds.
    Project,
    /// A preset: what makes the sound.
    Preset,
    /// A copy of an instance the host is making, as of a track or a plugin duplicated: it holds what a project's does.
    /// CLAP hosts alone tell it; elsewhere a duplicate comes as a project's. The original is asked to `save` it, and the
    /// copy to `restore` it: a plugin that keeps an identity of its own in a project, as a link to a track or a
    /// measurement of one, drops it as it takes a duplicate back.
    Duplicate,
}

/// An error a plugin gives when it cannot do what the host asks.
pub type PluginError = Box<dyn Error + Send + Sync>;

/// Checks what a plugin declares of its notes as it builds: one that reads MPE (`mpe`) takes notes and MIDI
/// (`midi_input`), and one that plays notes of a key over each other (`overlapping`) says how many voices it has
/// (`voices`), as CLAP tells the one with the other.
pub(crate) const fn check_notes(midi_input: bool, mpe: bool, voices: u32, overlapping: bool) {
    if mpe && !midi_input {
        panic!("a plugin reads MPE (MPE) without taking notes and MIDI: set MIDI_INPUT too");
    }
    if overlapping && voices == 0 {
        panic!(
            "a plugin plays overlapping notes (OVERLAPPING_NOTES) without voices: set VOICES too"
        );
    }
}

/// Checks the maker's links a plugin gives as it builds: a nul would end the text a host reads.
pub(crate) const fn check_links(links: [&str; 4]) {
    let mut link = 0;
    while link < links.len() {
        if preset::has(links[link], 0) {
            panic!(
                "one of the plugin's links (URL, EMAIL, MANUAL_URL, SUPPORT_URL) holds a nul, which ends the text a host reads"
            );
        }
        link += 1;
    }
}

/// The most MIDI outputs a plugin lists: as many as a MIDI 2.0 endpoint has groups.
const MAX_MIDI_OUTPUTS: usize = 16;

/// Checks a plugin's MIDI outputs as it builds: one that names some (`names`) sends notes and MIDI (`midi_output`), and
/// names at most `MAX_MIDI_OUTPUTS`, each, no two alike.
pub(crate) const fn check_midi_outputs(midi_output: bool, names: &[&str]) {
    if !names.is_empty() && !midi_output {
        panic!(
            "a plugin lists MIDI outputs (MIDI_OUTPUTS) without sending notes and MIDI: set MIDI_OUTPUT too"
        );
    }
    if names.len() > MAX_MIDI_OUTPUTS {
        panic!("a plugin lists more than 16 MIDI outputs (MIDI_OUTPUTS): list at most 16");
    }
    let mut each = 0;
    while each < names.len() {
        if names[each].is_empty() {
            panic!(
                "a MIDI output's name is empty (MIDI_OUTPUTS): hosts show the user each output by its name"
            );
        }
        let mut other = 0;
        while other < each {
            if preset::same(names[other], names[each]) {
                panic!(
                    "two MIDI outputs have one name (MIDI_OUTPUTS): the user could not tell them apart"
                );
            }
            other += 1;
        }
        each += 1;
    }
}

/// Checks a plugin's articulations as it builds: one that plays them (`articulations`) takes notes and MIDI
/// (`midi_input`).
pub(crate) const fn check_articulations(midi_input: bool, articulations: bool) {
    if articulations && !midi_input {
        panic!(
            "a plugin plays articulations (ARTICULATIONS) without taking notes and MIDI: set MIDI_INPUT too"
        );
    }
}

/// An audio plugin: by default an effect with a main input and output of the same layout, one of those it takes
/// (`LAYOUTS`), and a key input if it asks for one (`SIDECHAIN`).
///
/// A plugin that lists the pairs of layouts it takes (`BUSES`) may have an output of another layout than its input, or
/// no input, as an instrument, or no audio at all, as a MIDI effect. One that takes notes and MIDI (`MIDI_INPUT`) gets
/// them in each block (`Block::events`), and one that sends them (`MIDI_OUTPUT`) gives them the host from each block
/// (`Block::send`): an instrument takes them, a MIDI-controlled effect takes them beside its audio, and a MIDI effect
/// takes and sends them without audio.
///
/// One value of the type is one instance. The host's threads share it: the main thread describes and saves it and makes
/// its processor, which the audio thread runs, and a host restores it on the main thread or, as Pro Tools does,
/// another one.
pub trait Plugin: Send + Sync + Sized + 'static {
    /// The plugin's name, as hosts list it.
    const NAME: &'static str;
    /// The vendor's name, as hosts list it.
    const VENDOR: &'static str;
    /// The address of the plugin's page or its maker's, as `https://example.com/gain`, for hosts that show one: VST3 and
    /// CLAP hosts read it, and AU and AAX have no place for any of the four links. Empty for none, as by default. VST3
    /// has room for 255 bytes, and an address cut short leads nowhere: the VST3 adapter does not build with a longer
    /// one. A link that holds a nul does not build in any format.
    const URL: &'static str = "";
    /// The maker's e-mail address as it is, as `support@example.com`, without `mailto:`: VST3 hosts read it. Empty for
    /// none, as by default. VST3 has room for 127 bytes, and the VST3 adapter does not build with a longer one.
    const EMAIL: &'static str = "";
    /// The address of the plugin's manual, as `https://example.com/gain/manual`: CLAP hosts read it. Empty for none, as
    /// by default.
    const MANUAL_URL: &'static str = "";
    /// The address of the plugin's support page, as `https://example.com/support`: CLAP hosts read it. Empty for none,
    /// as by default.
    const SUPPORT_URL: &'static str = "";
    /// The plugin's version, as `env!("CARGO_PKG_VERSION")`.
    const VERSION: &'static str;
    /// The parameters, in the order hosts list them. plugframe adds the host bypass after them.
    ///
    /// The plugin's build checks them: two whose ids hash the same, one whose id hashes as the host bypass's, or a
    /// range that cannot map its values, stop it. The compiler limits the steps a check takes (its
    /// `long_running_const_eval` lint). More than 16,384 parameters are compared pairwise, which takes far longer: such
    /// a plugin builds only with the lint allowed.
    const PARAMETERS: &'static [Parameter];
    /// The layouts the main input and output take, the same in and out: mono and stereo by default. A host that does
    /// not choose one gets stereo where they have it, or else the first, unless `DEFAULT_BUSES` names another. A plugin
    /// that lists none, or one twice, does not build. A plugin that lists `BUSES` takes those pairs instead, and its
    /// `LAYOUTS` are not read.
    ///
    /// The order counts for an AU host that tells how many channels it has and not in which layout: of the layouts of as
    /// many, it gets the first listed, for the key too. So list the likelier first, as 7.0 before 7.0 SDDS.
    const LAYOUTS: &'static [Layout] = &[Layout::Mono, Layout::Stereo];
    /// The factory presets, which the editor can apply and VST3, CLAP and AU hosts list; none by default. A preset's
    /// id, which hosts know it by, never changes. A preset naming a parameter id none of the parameters has, or that of
    /// the host bypass or of a parameter excluded from presets (`Parameter::excluded_from_presets`), one whose id is
    /// empty or holds a nul, and two presets of one id or of one name do not build. A preset's bytes beside its values
    /// come from `preset_state`, and what a host's browser finds it by from the preset itself (`Preset::with_tags`,
    /// `with_creator`, `with_description`).
    ///
    /// The steps the check of the presets takes grow with the count of the values they all list, fewest where each
    /// lists its values in the parameters' order. Presets past the compiler's limit (its `long_running_const_eval`
    /// lint) build only with the lint allowed.
    const PRESETS: &'static [Preset] = &[];
    /// The ids of the parameters that say most of the plugin, the first the most: AU hosts with room for a few, as a
    /// mixer's strip, show those (`kAudioUnitProperty_ParametersForOverview`). Without any, such hosts choose by
    /// themselves. The other formats have nothing like it. An id none of the parameters has, that of a hidden or a
    /// read-only parameter, and one listed twice do not build. None by default.
    const OVERVIEW: &'static [&'static str] = &[];
    /// The log target of this plugin's crate. Set this to `Some(env!("CARGO_CRATE_NAME"))` in the
    /// crate defining the plugin to keep its full Rust type name out of log initialization.
    /// By default the logger takes the first component of the plugin's type name.
    const LOG_CRATE: Option<&'static str> = None;
    /// The crates besides the plugin's own whose lines its log keeps from `info` up, by the name their log lines' target
    /// starts with (`env!("CARGO_CRATE_NAME")` of each, as `my_plugin_ui`): the plugin's screen or measurement in crates of
    /// their own. None by default; other crates log only their warnings and errors.
    const LOG_CRATES: &'static [&'static str] = &[];
    /// Whether the plugin shows the host the gain its processor lowers, `Processor::gain_reduction`, in the host's gain
    /// reduction meter: Pro Tools' in its mixer and inserts, for AAX, that of a VST3 host that reads PreSonus'
    /// `IGainReductionInfo`, which gets the most of the blocks since it last asked, and that of a CLAP host that reads
    /// the draft extension `gain-adjustment-metering`, which gets the last block's. REAPER reads both. AU hosts show
    /// none. Not by default.
    const GAIN_REDUCTION_METER: bool = false;
    /// The meters the plugin shows the host beside `GAIN_REDUCTION_METER`'s, in their order, each of a name and a
    /// `MeterKind`, their values the processor's (`Processor::meters`). For AAX, Pro Tools shows a gain reduction's
    /// alone, `MeterKind::CompressorReduction` and `MeterKind::GateReduction`, in its mixer and on the insert, and has
    /// those of every kind for control surfaces; VST3, CLAP and AU hosts show none. At most 16, each named in at most
    /// 255 bytes. None by default.
    const METERS: &'static [Meter] = &[];
    /// The curves the plugin gives the host to draw, at most one of each `CurveKind`, their values
    /// `Plugin::curve_values`'. In AAX, Pro Tools draws an equalizer's in its Mix window and has the others for control
    /// surfaces, and asks each of a plugin in the category (`category` of the manifest's `aax`) the kind says. A CLAP
    /// host that reads the draft extension `mini-curve-display` gets all of them in their order, painted one over
    /// another. An AU host reads an equalizer's as the unit's frequency response, and none of the others. VST3 hosts
    /// draw none. None by default.
    const CURVES: &'static [Curve] = &[];
    /// Whether the plugin takes a key input, a sidechain: another track's audio, which `Block::key` gives the processor
    /// beside the main input, as a ducker's or a keyed gate's. Its layout is the host's choice, mono, stereo or one of
    /// `LAYOUTS` (of `BUSES`' inputs and outputs, for a plugin that lists them), whatever the main input's, and
    /// `Setup::key` gives it: Pro Tools gives a mono key alone. Whether a key that is not routed reaches the processor
    /// as none or as silence is the host's. Not by default.
    const SIDECHAIN: bool = false;
    /// Whether the plugin asks its host to start and stop playing (`EditorContext::request_transport`), which an AAX
    /// plugin declares to Pro Tools. Not by default.
    const REQUESTS_TRANSPORT: bool = false;
    /// The plugin's auxiliary inputs, beyond its main input and its key: signals it takes beside them, as a mixer's
    /// returns, each of its own fixed layout, the only one VST3 and CLAP hosts get for it, and the one the processor
    /// gets it in, though an AU host may give a mono one stereo and a stereo one mono (`AuxBus`); none by default.
    /// `Block::aux_input` gives each one's channels, by its index here, in step with the block and not delayed by the
    /// latency, as the key is. A VST3 host has each as a bus off until the user routes it, or on from the start where
    /// the bus says so (`AuxBus::on_from_start`), and a CLAP host may turn its port off: the processor then gets none,
    /// as from an AU host that feeds its element nothing. AAX has no input beyond its one sidechain: there the
    /// processor gets none of them. A plugin without audio (`Buses::NONE`), one that lists more than 8, and one whose
    /// bus has an empty name, do not build.
    const AUX_INPUTS: &'static [AuxBus] = &[];
    /// The plugin's auxiliary outputs, beyond its main output: signals it sends out on outputs of their own, as the
    /// bands a splitter makes or the parts a separator takes apart, each of its own fixed layout, the only one hosts
    /// get for it; none by default. `Block::aux_output` gives each one's channels, by its index here, silent as each
    /// block starts, for the processor to write. A VST3 host has each as a bus off until the user routes it, or on from
    /// the start where the bus says so (`AuxBus::on_from_start`), and a CLAP host may turn its port off: the processor
    /// then gets none. An AU host gets every one. Pro Tools takes only mono and stereo ones, as an AAX plugin's
    /// auxiliary output stems; there the processor gets none of the others, and none in AudioSuite. A plugin without
    /// audio (`Buses::NONE`), one that lists more than 8, and one whose bus has an empty name, do not build.
    ///
    /// Bypassed, the auxiliary outputs are silent, crossfaded as the bypass switches. What the processor writes in them
    /// is on the main output's timeline: the processor's latency applies to it as it does to the main output, and the
    /// bypass does not delay it.
    const AUX_OUTPUTS: &'static [AuxBus] = &[];
    /// The main input's and output's layouts the plugin takes, as pairs. None listed, the default: each of `LAYOUTS`,
    /// the same in and out. A plugin that lists pairs takes those alone, its `LAYOUTS` not read. An effect lists pairs
    /// with an input, as mono in and stereo out; an instrument lists outputs without an input (`Buses::instrument`); a
    /// MIDI effect lists `Buses::NONE` alone, with `MIDI_INPUT` and `MIDI_OUTPUT`. A host that does not choose one gets
    /// the first whose output is stereo, or else the first, unless `DEFAULT_BUSES` names another. A plugin whose pairs
    /// mix having an input or an output with not, that lists one twice, that lists `Buses::NONE` otherwise, or that has
    /// a key input (`SIDECHAIN`) without audio, does not build.
    ///
    /// A CLAP host may show the user the pairs as a list, each by its layout's name, or "Mono to Stereo".
    ///
    /// Of the pairs of as many channels in and out, an AU host that tells its channels and not their layout gets the
    /// first listed, as with `LAYOUTS`.
    ///
    /// Bypassed, the output is the input delayed by the latency: a mono input in every channel of the output, and
    /// otherwise each input channel in the output's of its index, the output's channels past the input's silent and the
    /// input's past the output's not heard, as a stereo input bypassed to a mono output gives its left alone. AAX
    /// bypasses no pair with fewer channels out than in: the bypass stays off there, whatever sets it. Without an
    /// input, an instrument's bypassed output is silent.
    const BUSES: &'static [Buses] = &[];
    /// The pair of main input and output layouts the plugin starts in where the host does not choose one, as REAPER
    /// does not for a CLAP plugin added to a stereo track: one of `BUSES`, or for a plugin that lists none, one of
    /// `LAYOUTS` the same in and out (`Buses::effect`). `None`, the default, leaves it to `LAYOUTS` and `BUSES`: stereo,
    /// or else the first. A pair the plugin does not take does not build.
    const DEFAULT_BUSES: Option<Buses> = None;
    /// Whether an AU of the plugin may process a stream of more channels than it has a layout for with a processor for
    /// each channel, each made for mono. Not by default.
    ///
    /// Hosts are told of the plugin's layouts alone, and one that asks, as Logic Pro does, makes its own instance for
    /// each channel; it is for a host that sets the stream's channels without asking, as Audacity does, where the
    /// plugin would otherwise be refused. auval passes such a unit, with a warning for each number of channels it takes
    /// without telling of it. `Plugin::processor` is then called once for each channel, with the same `Setup`, whose
    /// layouts are mono, and the same parameters.
    ///
    /// The processors of an instance share the plugin and its parameters: a plugin that hands its processor something
    /// only one may hold, as the end of a queue, leaves it off. Each processor gets the whole of the key, of the
    /// auxiliary inputs and of the notes and MIDI. A plugin that sets it without taking mono in and out, or with
    /// `MIDI_OUTPUT` or `AUX_OUTPUTS`, which the processors cannot share, does not build. VST3, CLAP and AAX hosts are
    /// not concerned.
    const PROCESSOR_PER_CHANNEL: bool = false;
    /// Whether the plugin takes notes and MIDI, which `Block::events` gives its processor. Not by default.
    ///
    /// The processor takes each controller, the channel pressure and the pitch bend as 0 until an event says otherwise,
    /// at the start and after a reset: a VST3 host's first value of 0 is no change and does not reach it.
    ///
    /// An AU host may map messages to the plugin's parameters, as its MIDI Learn, which then change as by automation; the
    /// processor gets the messages too.
    const MIDI_INPUT: bool = false;
    /// Whether the plugin reads MPE, with `mpe::Mpe` or by itself: a CLAP host is told its note port takes the dialect
    /// (`CLAP_NOTE_DIALECT_MIDI_MPE`) beside its notes and MIDI, which stay as they are, and an AU host that it
    /// supports MPE (`kAudioUnitProperty_SupportsMPE`). VST3 hosts turn MPE into note expressions by themselves; AAX
    /// hosts are told nothing. Not by default. A plugin that sets it without `MIDI_INPUT` does not build.
    const MPE: bool = false;
    /// The note expressions a VST3 host lists for the plugin's notes, in this order; an empty list for none. The other
    /// formats' hosts do not ask. The seven plugframe names by default.
    ///
    /// The host gives, and is given, changes of those listed alone, and turns MPE into the tuning, the brightness and
    /// the pressure where they are listed. A note's poly pressure and the tuning it starts with, which VST3 says
    /// without a note expression, come and go whatever is listed. A plugin that lists an expression twice, one without
    /// a name, one whose default is out of its range, or one of a parameter it has not or hides (`Parameter::hidden`),
    /// does not build.
    const NOTE_EXPRESSIONS: &'static [NoteExpressionLane] = &NoteExpressionLane::ALL;
    /// Whether the processor looks over each clip an AAX processing AudioSuite plugin renders before it renders it
    /// (`Processor::scan_clip`): to measure the clip's level or other statistics and process it from its first sample
    /// with them, with Render alone, no Analyze. The clip is read twice, so a plugin that does not scan leaves it off.
    /// Not by default.
    const SCANS_CLIPS: bool = false;
    /// Whether the plugin sends notes and MIDI, which its processor gives the host through `Block::send`. Not by
    /// default.
    const MIDI_OUTPUT: bool = false;
    /// The names of the plugin's MIDI outputs, for one that sends to more than one (`MIDI_OUTPUT`): hosts show each as
    /// a port of its own under its name, and an event goes to the one its `Event::output` says. Empty, the default, for
    /// one, which plugframe names; one name alone names the only output. At most 16. A plugin that lists some without
    /// `MIDI_OUTPUT`, one without a name, two of one name, or more than 16, does not build.
    ///
    /// The first is the main one: Pro Tools gives the plugin after this one on the track that one alone, and another
    /// track the one it picks.
    ///
    /// A host tells the outputs apart by their places in the list: a later version of the plugin adds one at its end.
    const MIDI_OUTPUTS: &'static [&'static str] = &[];
    /// How many voices the plugin plays at most, for a host that shows it, as CLAP's voice info; 0, the default, tells
    /// none. `voices` says how many it plays at most now, where a polyphony setting makes them fewer.
    const VOICES: u32 = 0;
    /// Whether the plugin plays a key again on its channel while an earlier note of it sounds, telling the two apart by
    /// `Note::id`: CLAP hosts are told so (`CLAP_VOICE_INFO_SUPPORTS_OVERLAPPING_NOTES`) and may then send such notes.
    /// Not by default. A plugin that sets it without `VOICES` does not build.
    ///
    /// With this set, the CLAP input tracks up to [`MAX_BLOCK_EVENTS`](crate::MAX_BLOCK_EVENTS) notes across blocks,
    /// including notes whose voices the plugin has since reused. To make room for another it first sends a note off
    /// for an older note on a key with overlapping notes, on the new note's key if it can. That note off also takes
    /// room in the block.
    const OVERLAPPING_NOTES: bool = false;
    /// Whether the plugin plays the articulations a host tags its notes with (`Note::articulation`): VST3 hosts ask it
    /// for those it has (`articulations`), and give them to such a plugin alone. Not by default. A plugin that sets it
    /// without `MIDI_INPUT` does not build.
    const ARTICULATIONS: bool = false;
    /// The version of the bytes `save` gives, which plugframe saves with them: a plugin raises it when it changes how
    /// it lays them out, and `migrate` takes the bytes of an earlier version to this one. 0 by default, a state of
    /// which plugframe saves in a format with no field for the version. A state saved with a higher version, by a newer
    /// version of the plugin, is refused (`state::StateError::NewerPluginVersion`).
    const STATE_VERSION: u32 = 0;

    /// The processor the audio thread runs.
    type Processor: Processor;

    /// A new instance; its parameters start at their defaults, or where `initial_values` sets them.
    fn new() -> Self;

    /// Gives the instance what tells its host that its latency, its tail, its state or its parameters' names changed
    /// outside its parameters' values (`HostNotifier`), which the plugin keeps to call when they do, from any thread.
    /// plugframe calls it once, after `new` and before `initial_values` and the first `processor`. Nothing by default.
    fn set_host_notifier(&self, _notifier: HostNotifier) {}

    /// Gives the instance what changes its parameters from outside its editor and tells the host as the editor's edits
    /// do (`ParameterEdits`), which the plugin keeps to call from any thread, as a network thread taking a remote's
    /// changes or another instance's link does. plugframe calls it once, after `new` and `set_host_notifier` and before
    /// `initial_values` and the first `processor`. Nothing by default.
    ///
    /// Keep the handle for later: a value set through it here or in `initial_values` reaches the host as the user's
    /// edit, recorded as the host makes the instance. `initial_values` sets the parameters themselves.
    fn set_parameter_edits(&self, _edits: ParameterEdits) {}

    /// Sets where a new instance's `parameters` start, as the user's default preset gives them; by default they stay at
    /// their defaults. plugframe calls it once, after `new`. A host's reset of a parameter still goes to its default,
    /// and a state the host restores replaces these values.
    fn initial_values(&self, _parameters: &Parameters) {}

    /// Learns what the instance is to its host, before the host sets processing up or opens the editor: an AudioSuite
    /// instance, which processes offline (`ProcessMode::Offline` from the start). Not called for an insert, which an
    /// instance is until then.
    fn set_role(&self, _role: Role) {}

    /// The processor for `setup`, starting from `parameters`, made on the main thread before processing starts, and
    /// while it runs for a new latency where the format's host does not set processing up again (`latency`). Its
    /// latency is the one `latency` gives as it is made, for the same arguments, and it keeps that latency while it
    /// lives: a latency the plugin's own state changes later is the next processor's.
    ///
    /// # Errors
    ///
    /// An `Err` when the plugin cannot process with `setup`: plugframe tells the host processing did not start. For a
    /// new latency while processing runs, a VST3 plugin and an AU keep the processor they have, and the latency the
    /// host was told.
    fn processor(
        &self,
        setup: &Setup,
        parameters: &Parameters,
    ) -> Result<Self::Processor, PluginError>;

    /// How many samples the processor made with these arguments lags its input. It may depend on the plugin's own state
    /// beside `parameters`, as a setting `save` keeps or a delay a network measured: a plugin that changes that state
    /// so that the latency changes tells the host after (`Notice::Latency` through its `HostNotifier`). A CLAP host
    /// processes with the new latency once it sets processing up again, which it does as it is told; for VST3 and AU,
    /// whose hosts may read the new latency and go on processing, plugframe makes the next processor as the host is
    /// told. Until then the processor keeps the latency it was made with. A parameter that changes the latency
    /// (`Automation::ChangesLatency`) needs no notice.
    ///
    /// It is the latency of the set-up's mode (`Setup::mode`): a block in another mode (`Block::mode`), as a host
    /// bouncing while it plays in real time gives, does not change it.
    fn latency(&self, _setup: &Setup, _parameters: &Parameters) -> u32 {
        0
    }

    /// How long the processor made with these arguments goes on sounding after its input falls silent, its latency not
    /// counted (`Tail`); by default none, or infinite for a plugin with nothing in that could fall silent, neither audio,
    /// a key, an auxiliary input nor notes and MIDI, as a tone generator, which a host that hears of no tail may stop
    /// processing. Hosts ask on the audio thread too, and plugframe asks after each CLAP block, to tell the host of a
    /// tail the parameters changed: it neither blocks nor allocates. A tail the plugin's own state changes is told the
    /// host with `Notice::Tail`. Like the latency, it is the set-up's (`Setup::mode`), whatever a block's mode: AU's tail
    /// is asked of the set-up alone.
    fn tail(&self, setup: &Setup, _parameters: &Parameters) -> Tail {
        let nothing_in = setup.input.is_none()
            && setup.key.is_none()
            && !Self::MIDI_INPUT
            && Self::AUX_INPUTS.is_empty();
        if nothing_in {
            Tail::Infinite
        } else {
            Tail::None
        }
    }

    /// The level in dBFS of the noise the plugin makes by itself, as a tape's hiss, which a host may take as silence: Pro
    /// Tools' Dynamic Plug-In Processing then rests the tracks that have nothing more. Negative infinity, the default,
    /// for none, and at most 0, never a NaN. As `latency`, it may depend on the plugin's own state beside
    /// `parameters`; a plugin whose level changes, by either, tells the host with `Notice::NoiseFloor`. Asked on the
    /// host's main thread, by AAX alone, for an insert, as the instance is made and at each such notice.
    fn noise_floor(&self, _parameters: &Parameters) -> f32 {
        f32::NEG_INFINITY
    }

    /// How many voices the plugin plays at most now, as a polyphony setting leaves it, no more than `VOICES`, which it
    /// is by default; it tells the host of a change with `Notice::Voices`. A CLAP host reads it, on its main thread,
    /// and gets at least 1. Not asked of a plugin whose `VOICES` is 0.
    fn voices(&self, _parameters: &Parameters) -> u32 {
        Self::VOICES
    }

    /// The articulations the plugin has for the notes of `channel`, 0 to 15, with `ARTICULATIONS`: none by default. A
    /// VST3 host reads them, on its main thread; the plugin tells it of a change, as of a library loaded, or one the
    /// parameters or a state brought, with `Notice::Articulations`. The processor finds what to play for one it has not
    /// with `Articulations::nearest`.
    fn articulations(&self, _channel: u8, _parameters: &Parameters) -> Articulations {
        Articulations::new()
    }

    /// How many samples before its input the processor made with these arguments starts sounding, using its latency as
    /// lookahead: the squelch ahead of a word, a reverse reverb's pre-verb, a linear-phase filter's pre-ringing. None by
    /// default; plugframe takes at most the latency.
    ///
    /// Only an AAX AudioSuite render uses it: the clip it renders starts that far ahead of the selection, so that the
    /// sound ahead of the clip's first sample is kept, as an insert plays it. Only a processing plugin rendering
    /// without handles (the manifest's `disable-handles = true`) and the analysis plugin, which takes the longest head
    /// of its layouts, start ahead. The clip rendered covers that much of the end of a clip just before it, and starts
    /// before the session does for a selection at its start. Like the tail, it is asked before processing is set up for
    /// the clip.
    fn head(&self, _setup: &Setup, _parameters: &Parameters) -> u32 {
        0
    }

    /// Writes into `values`, each 0 as given, the value of the plugin's curve of `kind`, one of `CURVES`, at each of
    /// `inputs`, in the units the kind says, for `parameters`, as the host has them now, which the processor may not
    /// have yet: an equalizer's gain at each frequency, say. A read-only one, which the processor shows, may be at its
    /// default, and no host is told to draw a curve again as it changes.
    ///
    /// A host asks it from any thread but the audio one, a few hundred points at a time and more than once at a time,
    /// and asks again as a parameter changes or, but for an AU host, the plugin tells of its state (`Notice::State`).
    /// Its inputs are the host's, past the axes' ends too. By default nothing: the curve stays at 0.
    fn curve_values(
        &self,
        _kind: CurveKind,
        _parameters: &Parameters,
        _inputs: &[f32],
        _values: &mut [f32],
    ) {
    }

    /// The band of an equalizer the parameter at `index` is one of, as `parameters`, the values the host has now, which
    /// the processor may not have yet, have it: for the lamps of a control surface that show a band's kind and whether
    /// it is in. Given for each of a band's parameters, whichever of them chooses the kind, as a surface asks by any of
    /// them. AAX hosts alone ask, from any thread but the audio one and more than once at a time, and none by default.
    fn equalizer_band(&self, _index: usize, _parameters: &Parameters) -> Option<EqualizerBand> {
        None
    }

    /// The name hosts show now for the parameter at `index` of `PARAMETERS` (`Param::index`), in place of its name and
    /// its short name; `None`, the default, keeps them. For a name that follows a setting the plugin keeps, as a macro
    /// named for what the user assigned it, or another parameter's value in `parameters`. The parameter's id, which
    /// sessions save it by, stays.
    ///
    /// plugframe has the host read the names again where a state or a factory preset the host sets changed what it
    /// gives. The plugin tells the host of every other change (`Notice::ParameterNames` through its `HostNotifier`), as
    /// where an edit, automation or the editor's preset sets the value a name follows, which its processor can as it
    /// sees the value. Asked where the host asks for a parameter's info, and before and after a state or a preset is
    /// taken back: on the host's main thread for VST3 and CLAP, and possibly on another for AU and AAX, but not on the
    /// audio thread. Hosts differ in where they show a new name, and some keep the name they read first in places;
    /// plugframe-ui's widgets show the parameter's own.
    fn parameter_name(&self, _index: usize, _parameters: &Parameters) -> Option<String> {
        None
    }

    /// The name hosts show now for the auxiliary bus at `index` of `AUX_INPUTS` or `AUX_OUTPUTS`, in place of its own
    /// (`AuxBus::name`); `None`, the default, keeps that, as an empty one does. For a name that follows a setting the
    /// plugin keeps, as a return named for what the user feeds it, or a parameter's value in `parameters`.
    ///
    /// As with `parameter_name`, plugframe has the host read the names again where a state or a factory preset the host
    /// sets changed what it gives, and the plugin tells the host of every other change (`Notice::AuxNames` through its
    /// `HostNotifier`). Asked on the host's main thread for VST3 and CLAP, and possibly on another for AU, as the unit
    /// is made, and before and after a state or a preset is taken back. AAX keeps the buses' own names: Pro Tools has
    /// them from the plugin's description, before there is an instance. Hosts differ in where they show a bus's name,
    /// and some keep the one they read first.
    fn aux_name(
        &self,
        _direction: AuxDirection,
        _index: usize,
        _parameters: &Parameters,
    ) -> Option<String> {
        None
    }

    /// The text hosts show now for the value `plain` of the parameter at `index` of `PARAMETERS` (`Param::index`), in
    /// place of the parameter's own (`Parameter::text_in`), without its unit, which hosts show after it; `None`, the
    /// default, keeps that. For a text that follows what the instance holds, as one another program names the values of,
    /// where a function of the value (`Parameter::with_text`) or of other parameters (`Parameter::with_text_of`) cannot
    /// give it. `plain` is within the parameter's range and on its steps, and any of them: a host asks for values the
    /// parameter does not have now, and for every choice of a list.
    ///
    /// When what it gives changes, the plugin tells the host (`Notice::ParameterTexts` through its `HostNotifier`),
    /// which then reads the texts again. Asked where the host shows a value: on its main thread for VST3 and CLAP, and
    /// possibly on another for AU and AAX, but not on the audio thread; each value shown asks, so it answers from what
    /// the instance holds rather than wait for it. AU and AAX hosts get up to 255 bytes of it. Hosts differ in when they
    /// show the new text, and some keep the one they show until they open the view again; plugframe-ui's widgets show the
    /// parameter's own.
    fn parameter_text(
        &self,
        _index: usize,
        _plain: f64,
        _parameters: &Parameters,
    ) -> Option<String> {
        None
    }

    /// The plain value of `text`, typed in the host for the parameter at `index` of `PARAMETERS`, without its unit and
    /// the spaces around it: `parameter_text` read back, which a host expects of each text it shows. `None`, the
    /// default, has the parameter's own parse read it (`Parameter::parse_in`). A value past the range is taken to its
    /// nearest end, and one between steps to the nearest; NaN is no value, and the host refuses the text. Asked where
    /// `parameter_text` is.
    fn parse_parameter_text(
        &self,
        _index: usize,
        _text: &str,
        _parameters: &Parameters,
    ) -> Option<f64> {
        None
    }

    /// The state the instance keeps beside its parameters, for `kind`; plugframe saves the parameters itself. Less than 4
    /// GiB: a longer one is logged and left out of the state. A host that does not say that it saves a preset has it
    /// saved as a project's, which `restore` may then get back as a preset's.
    ///
    /// When a setting it holds changes, the plugin tells the host (`Notice::State` through its `HostNotifier`), so that
    /// the host sees the session or the preset as changed and not saved; it does not for what changes alone beside the
    /// settings, as measurements or how the editor was left, nor within `restore` or `initial_values`. The settings are those
    /// `state_matches` compares. Pro Tools sees no other change: state that `state_matches` leaves out, as a value the
    /// plugin learns as it plays, is saved only when the session is saved for another change. To keep such a value with
    /// the session, `state_matches` compares it too, and Compare then lights as it changes.
    fn save(&self, _kind: StateKind) -> Vec<u8> {
        Vec::new()
    }

    /// Tells the instance the track the host has it on, on the host's main thread, each time the host tells it: CLAP
    /// hosts as the instance is set up, AAX hosts as well with the instance's group alone (`Track::instance_group`)
    /// where they give one, and hosts of every format as the track changes. The same track may be told again, and a
    /// host that tells nothing of the track either gives an empty `Track` or never calls it. It comes before or after
    /// `restore`, as the host has it. Nothing by default.
    fn set_track(&self, _track: &Track) {}

    /// Tells the instance the host it runs in (`Host`), on the host's main thread, once its format tells it: a VST3
    /// instance as it is initialized, a CLAP and an AAX one as it is made, and an AU one as the host sets its host
    /// identifier, which not every AU host does. A host may tell it again, and does with what it tells later, as its
    /// language, beside all it told before; one that tells nothing never calls it. Nothing by default.
    fn set_host(&self, _host: &Host) {}

    /// Tells the instance the project it is in (`Project`), as far as its host does, on the main thread, each time the
    /// host tells it, before or after `restore`: Pro Tools the session's file, CLAP hosts with the draft extension
    /// `project-location` where in the project the instance is. The other hosts never call it. Nothing by default.
    fn set_project(&self, _project: &Project) {}

    /// Gives the instance's context outside its editor, on the host's main thread: edits made through it reach the host
    /// as the editor's do (`begin`, `set_value`, `end`, or `edit`), for what sets the parameters without the editor, as
    /// an analysis that hands its results to an insert. The context is the main thread's: keep it there, as in a
    /// `thread_local`, with what knows which instance it is. AAX gives it as the instance is set up; VST3, CLAP and AU
    /// instances get no such context: they ask for a call with one (`on_main_thread`), and `ParameterEdits`
    /// (`set_parameter_edits`) edits from any thread, in every format. Nothing by default.
    fn host_context(&self, _context: EditorContext) {}

    /// Called on the host's main thread after `HostNotifier::call_on_main_thread`, for what only that thread may do,
    /// with an editor open or not: opening a window, asking the host for something through `context`, which is the
    /// instance's own outside its editor. What to do is the plugin's to keep, in an atomic or a queue of its own. It
    /// must return soon: the host waits for it. Never called at once from within `call_on_main_thread`, and not again
    /// while it runs. A VST3 host on Linux that gives no run loop has no way to call it: nothing asked for this way
    /// happens there, as no notice is told. Nothing by default.
    fn on_main_thread(&self, _context: &EditorContext) {}

    /// Takes back what `save` gave, after plugframe restored the parameters. A factory preset's bytes (`preset_state`)
    /// come back as `StateKind::Preset` too.
    ///
    /// A `StateKind::Preset` may bring a project's bytes: from Pro Tools, which keeps one state for its sessions and its
    /// .tfx presets, from Logic Pro and REAPER, which say that a state is a preset's only as they load it, and from a
    /// preset saved by a version of the plugin built with an earlier plugframe, which took more hosts' presets for
    /// projects. A plugin that keeps more in a project than in a preset takes of such bytes what a preset holds and
    /// leaves the rest aside.
    ///
    /// `check_state` was asked first, before the parameters were set: bytes the plugin cannot take back are refused
    /// there, leaving the instance as it was. An `Err` here comes too late for that: it leaves the parameters restored,
    /// which the host is told, and the host is told of the failure.
    ///
    /// # Errors
    ///
    /// An `Err` when the plugin cannot take `bytes` back, as bytes it did not save.
    fn restore(&self, _bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
        Ok(())
    }

    /// Whether `restore` can take `bytes` back for `kind`, asked before plugframe sets the parameters, on every path
    /// that restores: a project's or a preset's state from the host, and a factory preset's bytes (`preset_state`) as
    /// the host or the editor applies it. `Ok` by default.
    ///
    /// # Errors
    ///
    /// An `Err` for bytes `restore` would refuse, as those of a newer version of the plugin: the instance is left as it
    /// is, its parameters untouched and `restore` not called, and the host is told the restore failed; an editor's
    /// preset is not applied.
    fn check_state(&self, _bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
        Ok(())
    }

    /// The bytes `save` gave when `STATE_VERSION` was `from`, lower than it is now, as the plugin lays them out now,
    /// for `kind`. plugframe asks it on every path that takes a saved state back, before `check_state`, and hands what
    /// it gives to `check_state`, `restore` and `state_matches` in place of `bytes`, with the same `kind`. By default,
    /// `bytes` as they are.
    ///
    /// The bytes come as `restore` gets them: an AAX plugin's .tfx preset is a project's bytes, which come as
    /// `StateKind::Preset` to be restored and as `StateKind::Project` to be compared, so a plugin whose preset bytes
    /// are laid out apart from a project's takes either here.
    ///
    /// # Errors
    ///
    /// An `Err` for bytes the plugin cannot take to the version it is now: the instance is left as it is, as for bytes
    /// `check_state` refuses, and the host is told the restore failed.
    fn migrate(&self, _from: u32, bytes: &[u8], _kind: StateKind) -> Result<Vec<u8>, PluginError> {
        Ok(bytes.to_vec())
    }

    /// What `bytes`, a state of `kind` that plugframe did not save, holds: each parameter's value by id, plain, and the
    /// plugin's own bytes as `save` gives them now, in a `state::Saved::new`. For a plugin that takes the place of one
    /// built with another framework, whose sessions hold that one's states. plugframe takes back what it gives as a
    /// state of its own, `check_state` first; a parameter it does not name goes to its default. `None`, the default,
    /// for bytes the plugin does not know: the host is told the restore failed.
    ///
    /// The bytes come as a VST3 or CLAP host saved them, a host's own header around a VST2 plugin's among them; as a data
    /// value of an AU's class info that holds no state of plugframe's, the unit's own or an older unit's; or as a chunk
    /// of an older AAX plugin. The older AU and AAX plugins are those the manifest's `replaces` lists. Each value and
    /// each chunk comes by itself, until the plugin takes one, without its key or its format's name, so tell them apart
    /// by what they hold, and read them as hostile.
    fn adopt_state(&self, _bytes: &[u8], _kind: StateKind) -> Option<Saved> {
        None
    }

    /// The bytes the factory preset at `preset`, an index into `PRESETS`, keeps beside its parameters' values, as its
    /// samples or a macro's links: as a host or the editor applies the preset, plugframe asks `check_state` of them,
    /// sets the values, and takes them back with `restore(bytes, StateKind::Preset)`. `None` by default: the preset is
    /// its values alone, and the plugin's state is left as it is.
    fn preset_state(&self, _preset: usize) -> Option<Vec<u8>> {
        None
    }

    /// Whether taking back `saved`, which `save` gave for `kind`, would leave the instance's settings as they are, for
    /// a host that compares the state it saved with the instance's, as Pro Tools' Compare does. By default, whether
    /// `save` gives the same bytes now; a plugin whose state holds more than its settings (measurements, how the
    /// editor was left) compares its settings alone.
    fn state_matches(&self, saved: &[u8], kind: StateKind) -> bool {
        saved == self.save(kind)
    }

    /// An editor for the host to open, on the host's main thread; `None` for a plugin without one. plugframe asks once an
    /// instance and keeps the editor while the instance lives, opening it in each window the host gives it, so that
    /// what it holds outlives a window.
    fn editor(&self) -> Option<Box<dyn Editor>> {
        None
    }

    /// The analysis an analysis AudioSuite plugin runs, made once per instance; `None` for a plugin without one.
    fn analysis(&self) -> Option<Box<dyn Analysis>> {
        None
    }
}

/// The plugin's processing on the host's audio thread.
///
/// `process`, `reset`, `gain_reduction` and `meters` must not allocate, free, lock, block, log or do I/O. In
/// `ProcessMode::Offline` a block may wait, as for a worker thread to make room in a ring rather than drop what it hands
/// on: the host renders as fast as the plugin goes, not to an audio device. While it waits, a thread that sets the
/// processing up again, ends it or resets the processor, as the host's main thread does, waits for the block to
/// return: what the block waits for must not itself wait for that thread.
///
/// A processor is made on the host's main thread, as the host sets processing up, and dropped there too, as it ends
/// processing or a new processor replaces it: never in a process call, which plugframe lets finish first. An AAX
/// AudioSuite render makes each clip's processor, drops the one before and processes on the thread it renders on,
/// which Pro Tools makes its main thread: an offline block that waits there holds Pro Tools' window up with it, which
/// takes no cancel until the block returns, and what it waits for must not need the main thread. Dropping a processor
/// may free and join what it holds.
pub trait Processor: Send + 'static {
    /// Processes one block in place.
    fn process(&mut self, block: &mut Block<'_, '_>);

    /// Clears what the processor holds of the audio it processed (delay lines, tails, levels), as it was when made,
    /// keeping its set-up: the host's next block does not follow on from the last, as after a jump in the timeline.
    fn reset(&mut self);

    /// How far the processor lowered the gain over the block it last processed, at most, in decibels: 0 for none, 6 for a
    /// gain 6 dB down. Read on the audio thread after each part of a block processed unbypassed, and shown by the host
    /// for a plugin with `Plugin::GAIN_REDUCTION_METER`; a block split at the host's automation gives the most of its
    /// parts. 0 by default.
    fn gain_reduction(&self) -> f32 {
        0.0
    }

    /// Writes into `values`, one for each of `Plugin::METERS` in its order and each at rest as given, 0 or a
    /// `MeterKind::Phase`'s 1, the meter's value over the block the processor last processed, as its `MeterKind` says.
    /// Read after each block, on the audio thread, for a plugin with meters. A block split at the host's automation
    /// gives the most of its parts, of a `MeterKind::GainChange` the one farther from none and of a `MeterKind::Phase`
    /// the least; a part processed while bypassed, which takes the plugin out of the signal, leaves a meter at rest. By
    /// default all stay so.
    fn meters(&self, _values: &mut [f32]) {}

    /// The next frames of the clip an AudioSuite render is about to render, one slice per channel of its layout, in its
    /// order, all as long, with the key's where the render has one: for a plugin with `Plugin::SCANS_CLIPS`, which an AAX
    /// processing AudioSuite plugin's processor is given before it renders each clip, from the input's first frame to
    /// its last, in blocks as long as the host's render windows. The render then processes the clip from
    /// its start, with no `reset` or `process` between: what the processor changed of its signal state as it scanned,
    /// it puts back itself. The analysis plugin's renders do not scan: `analysis-required` gives it an analysis before
    /// each render.
    ///
    /// It is called on the render's thread, not a real-time one, and may allocate, as statistics as long as the clip
    /// need. The input is what Pro Tools renders from: with handles on, they are in it. Entire Selection scans the
    /// whole selection as one clip, and a multi-mono render each channel apart, as Pro Tools renders them. Scanning
    /// happens as the render's first window is asked for, so the host's progress stands still for it. Nothing by
    /// default.
    fn scan_clip(&mut self, _channels: &[&[f32]], _key: Option<&[&[f32]]>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_that_takes_notes_may_read_mpe_and_one_with_voices_may_overlap_notes() {
        check_notes(false, false, 0, false);
        check_notes(true, false, 8, false);
        check_notes(true, true, 0, false);
        check_notes(true, true, 8, true);
    }

    #[test]
    #[should_panic(expected = "holds a nul")]
    fn a_link_with_a_nul_is_refused() {
        check_links(["https://example.com", "", "https://example.com/\0", ""]);
    }

    #[test]
    #[should_panic(expected = "set MIDI_INPUT too")]
    fn mpe_without_notes_is_refused() {
        check_notes(false, true, 0, false);
    }

    #[test]
    fn named_midi_outputs_of_a_plugin_that_sends_midi_pass_the_check() {
        check_midi_outputs(false, &[]);
        check_midi_outputs(true, &[]);
        check_midi_outputs(true, &["Kick", "Snare"]);
    }

    #[test]
    #[should_panic(expected = "set MIDI_OUTPUT too")]
    fn midi_outputs_of_a_plugin_that_sends_none_are_refused() {
        check_midi_outputs(false, &["Kick"]);
    }

    #[test]
    #[should_panic(expected = "more than 16")]
    fn more_midi_outputs_than_16_are_refused() {
        check_midi_outputs(true, &["Kick"; MAX_MIDI_OUTPUTS + 1]);
    }

    #[test]
    #[should_panic(expected = "name is empty")]
    fn a_midi_output_without_a_name_is_refused() {
        check_midi_outputs(true, &["Kick", ""]);
    }

    #[test]
    #[should_panic(expected = "have one name")]
    fn two_midi_outputs_of_one_name_are_refused() {
        check_midi_outputs(true, &["Kick", "Snare", "Kick"]);
    }

    #[test]
    fn a_plugin_that_takes_notes_may_play_articulations() {
        check_articulations(false, false);
        check_articulations(true, true);
    }

    #[test]
    #[should_panic(expected = "set MIDI_INPUT too")]
    fn articulations_without_notes_are_refused() {
        check_articulations(false, true);
    }

    #[test]
    #[should_panic(expected = "set VOICES too")]
    fn overlapping_notes_without_voices_are_refused() {
        check_notes(true, false, 0, true);
    }
}
