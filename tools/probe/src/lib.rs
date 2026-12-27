//! plugframe's probe: a plugin with every feature plugframe has, to check plugframe in hosts and in its bundle tests,
//! not to learn from (the examples are for that). It is a gain with a lookahead: the output is the input times the
//! gain, ramped over 10 ms as it changes, delayed by the lookahead, which is the plugin's latency. A CLAP host may
//! modulate the gain. The lookahead is not automatable, and changing it tells the host the new latency. Each parameter
//! is in a group of its own, but the checks, Move Gain, Measure, Fine Steps and Threshold, share one, and Lookahead and
//! Low Latency share Timing. Snap and Depth are in Range, a group within the checks'. It has factory presets, one
//! AudioSuite plugin that both processes the clips and notes the peak of each, and an editor that shows what the
//! processor last saw of the host, to check a host against. It takes a key input: its Key parameter set to Listen, the
//! output is the key, a mono key on every channel, in place of the input, and no key is silence. It takes every layout
//! plugframe has, and its Solo parameter silences every channel but the one that feeds the speaker chosen. A project's
//! state keeps the editor's zoom, which the editor opens at; what the instance last saw, for a host's test to read
//! (`seen_in`): the process mode and whether processing is an offline edit, the transport, how many blocks started
//! over, whether an editor was open, the track, the host, the project and the kind of the last state taken back; and
//! the Name typed in the editor, a setting, which the plugin tells the host of as it changes. Its Echo repeats the
//! output once, at half its level, which is its tail. Its Measure stands for a measurement made on the audio thread:
//! turned on, the processor adds to the latency and tells the host so, as a plugin whose own state sets its latency
//! does, and has the main thread call the probe, which counts the call and logs it. Fine Steps has 4,096 steps over
//! 4,097 values, more than a control surface takes. Threshold, which changes nothing of the sound either, is a level
//! along a taper of segments, −∞ at its least and Auto at its most. Drive, which changes nothing of the sound, reads as
//! decibels of gain or of reduction as Drive Kind says, a text that reads another parameter, and is named Reduction for
//! reduction, a name that follows another parameter, which the processor tells the host of. Peak and Gain Reduction are
//! read-only: the processor shows in them the output's peak and how far the gain lowers it, while Show Levels is on.
//! Curve Off, the switch of the equalizer the curve stands for, makes the curve flat and changes nothing of the sound.
//! Hiss adds a noise of the probe's own, whose floor it tells the host. Phase, whose ends lie next to each other, Mark,
//! hidden, which the editor alone sets, Snap, on every 1.5 dB, and Depth, whose control runs from its most to its
//! least, change nothing of the sound. Show Editor, turned on, has the main thread ask the host to show the editor. Its
//! stereo Send, an auxiliary output, carries its stereo Return, an auxiliary input, where the host gives one, and the
//! main input otherwise, a mono input on both channels, each delayed by the lookahead and not changed by the gain. Its
//! mono Gain CV, another, carries the gain as a control voltage, or how far it lowers the level under the name
//! Reduction CV, as Drive Kind says. An AAX instance keeps its context outside the editor on the main thread, through
//! which its analysis, as a run of clips ends, sets the gain that would bring the last clip's peak to -6 dBFS; the log
//! says on which threads.
mod analysis;
mod dragged;
mod editor;
mod errors;
mod popup_menu;
mod seen;
mod work;

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use analysis::{ClipPeak, LastPeak};
use seen::Seen;
pub use seen::SeenRecord;
use work::Work;

use plugframe::state::Saved;
use plugframe::{
    Analysis, Automation, AuxBus, AuxDirection, BandKind, BandState, Block, Curve, CurveKind,
    Editor, EditorContext, EqualizerBand, Function, Host, HostNotifier, Layout, Meter, MeterKind,
    Notice, Param, Parameter, ParameterEdits, Parameters, Plugin, PluginError, Preset, PresetTag,
    ProcessMode, Processor, Project, Range, Ring, Role, Segment, Setup, Smoothed, Speaker,
    SpeakerKind, StateKind, Tail, Taper, Track, Values, units,
};
use plugframe_clap::features;
use plugframe_clap::{ClapPlugin, RemoteControls};
use plugframe_vst3::{Replaced, Vst3Plugin};

/// The class of a plugin that never was, which the probe says it takes the place of: its parameter 7 is the probe's gain
/// and its parameter 3 the bypass.
pub const OLD_CLASS: [u32; 4] = [0x5046_5052, 0x4F42_00FF, 0x1C74_E2B9, 0xA60D_3F58];

/// What the state of the older plugin the probe takes the place of starts with, before its gain in dB, an `f64` in
/// little-endian bytes.
pub const OLD_STATE_MARK: &[u8] = b"PfOldGain";

/// The ratio of the compressor the probe's curves show.
const CURVE_RATIO: f64 = 4.0;

/// The lookahead choices, in samples.
pub const LOOKAHEAD_SAMPLES: [u32; 3] = [0, 64, 256];

/// The layouts the probe takes: every one plugframe has but second-order ambisonics, which its bundle tests ask for as a
/// layout a plugin does not take.
pub const LAYOUTS: [Layout; 33] = [
    Layout::Mono,
    Layout::Stereo,
    Layout::Lcr,
    Layout::Quad,
    Layout::Surround50,
    Layout::Surround51,
    Layout::Surround70,
    Layout::Surround71,
    Layout::Surround512,
    Layout::Surround514,
    Layout::Surround712,
    Layout::Surround714,
    Layout::Surround916,
    Layout::Surround702,
    Layout::Surround716,
    Layout::Lcrs,
    Layout::Surround60,
    Layout::Surround61,
    Layout::Surround70Sdds,
    Layout::Surround71Sdds,
    Layout::Surround502,
    Layout::Surround504,
    Layout::Surround704,
    Layout::Surround706,
    Layout::Surround904,
    Layout::Surround914,
    Layout::Surround906,
    Layout::Ambisonics1,
    Layout::Ambisonics3,
    Layout::Ambisonics4,
    Layout::Ambisonics5,
    Layout::Ambisonics6,
    Layout::Ambisonics7,
];

/// The speakers Solo keeps, in the order of its choices after Off. A project stores the choice by number,
/// so new speakers go at the end.
pub const SPEAKERS: [Speaker; 84] = [
    Speaker::Mono,
    Speaker::Left,
    Speaker::Right,
    Speaker::Center,
    Speaker::Lfe,
    Speaker::SurroundLeft,
    Speaker::SurroundRight,
    Speaker::SideLeft,
    Speaker::SideRight,
    Speaker::TopFrontLeft,
    Speaker::TopFrontRight,
    Speaker::TopMiddleLeft,
    Speaker::TopMiddleRight,
    Speaker::TopRearLeft,
    Speaker::TopRearRight,
    Speaker::WideLeft,
    Speaker::WideRight,
    Speaker::Acn0,
    Speaker::Acn1,
    Speaker::Acn2,
    Speaker::Acn3,
    Speaker::Acn4,
    Speaker::Acn5,
    Speaker::Acn6,
    Speaker::Acn7,
    Speaker::Acn8,
    Speaker::Acn9,
    Speaker::Acn10,
    Speaker::Acn11,
    Speaker::Acn12,
    Speaker::Acn13,
    Speaker::Acn14,
    Speaker::Acn15,
    Speaker::Acn16,
    Speaker::Acn17,
    Speaker::Acn18,
    Speaker::Acn19,
    Speaker::Acn20,
    Speaker::Acn21,
    Speaker::Acn22,
    Speaker::Acn23,
    Speaker::Acn24,
    Speaker::Acn25,
    Speaker::Acn26,
    Speaker::Acn27,
    Speaker::Acn28,
    Speaker::Acn29,
    Speaker::Acn30,
    Speaker::Acn31,
    Speaker::Acn32,
    Speaker::Acn33,
    Speaker::Acn34,
    Speaker::Acn35,
    Speaker::Acn36,
    Speaker::Acn37,
    Speaker::Acn38,
    Speaker::Acn39,
    Speaker::Acn40,
    Speaker::Acn41,
    Speaker::Acn42,
    Speaker::Acn43,
    Speaker::Acn44,
    Speaker::Acn45,
    Speaker::Acn46,
    Speaker::Acn47,
    Speaker::Acn48,
    Speaker::Acn49,
    Speaker::Acn50,
    Speaker::Acn51,
    Speaker::Acn52,
    Speaker::Acn53,
    Speaker::Acn54,
    Speaker::Acn55,
    Speaker::Acn56,
    Speaker::Acn57,
    Speaker::Acn58,
    Speaker::Acn59,
    Speaker::Acn60,
    Speaker::Acn61,
    Speaker::Acn62,
    Speaker::Acn63,
    Speaker::LeftCenter,
    Speaker::RightCenter,
    Speaker::SurroundCenter,
];

/// Solo's choices: Off, then each of `SPEAKERS` by its abbreviation, and an ambisonic component by its name.
const SOLO_CHOICES: [&str; SPEAKERS.len() + 1] = {
    let mut choices = ["Off"; SPEAKERS.len() + 1];
    let mut each = 0;
    while each < SPEAKERS.len() {
        choices[each + 1] = match SPEAKERS[each].kind() {
            SpeakerKind::Ambisonic => SPEAKERS[each].name(),
            _ => SPEAKERS[each].short_name(),
        };
        each += 1;
    }
    choices
};

const PARAMETERS: [Parameter; 26] = [
    Parameter::new(
        "gain",
        "Gain",
        Range::Linear {
            min: -24.0,
            max: 12.0,
        },
        0.0,
    )
    .with_unit("dB")
    .with_modulation()
    .with_group("Level"),
    Parameter::new(
        "lookahead",
        "Lookahead",
        Range::Choice(&["Off", "64", "256"]),
        0.0,
    )
    .with_short_name("Look")
    .with_automation(Automation::ChangesLatency)
    .with_group("Timing"),
    Parameter::new("key", "Key", Range::Choice(&["Off", "Listen"]), 0.0).with_group("Key"),
    Parameter::new("move_gain", "Move Gain", Range::Toggle, 0.0)
        .with_automation(Automation::NotAutomatable)
        .with_group("Checks"),
    Parameter::new(
        "frequency",
        "Frequency",
        Range::Logarithmic {
            min: 20.0,
            max: 20_000.0,
        },
        1_000.0,
    )
    .with_unit("Hz")
    .with_decimals(0)
    .with_group("Frequency"),
    Parameter::new("solo", "Solo", Range::Choice(&SOLO_CHOICES), 0.0).with_group("Layout"),
    Parameter::new("echo", "Echo", Range::Toggle, 0.0).with_group("Tail"),
    Parameter::new("measure", "Measure", Range::Toggle, 0.0).with_group("Checks"),
    Parameter::new(
        "fine_steps",
        "Fine Steps",
        Range::Steps {
            min: 0,
            max: FINE_STEPS,
        },
        0.0,
    )
    .with_group("Checks"),
    Parameter::new(
        "threshold",
        "Threshold",
        Range::Tapered(
            Taper::from_segments(&THRESHOLD_SEGMENTS)
                .with_negative_infinity()
                .with_top_label("Auto"),
        ),
        -24.0,
    )
    .with_unit("dB")
    .with_group("Checks"),
    Parameter::new("low_latency", "Low Latency", Range::Toggle, 0.0)
        .with_automation(Automation::ChangesLatency)
        .with_function(Function::LowLatencyMode)
        .excluded_from_presets()
        .with_group("Timing"),
    Parameter::new(
        "drive_kind",
        "Drive Kind",
        Range::Choice(&["Gain", "Reduction"]),
        DRIVE_KIND_DEFAULT as f64,
    )
    .with_group("Checks"),
    Parameter::new(
        "drive",
        "Drive",
        Range::Linear {
            min: 0.0,
            max: 24.0,
        },
        0.0,
    )
    .with_text_of(drive_text, drive_parse)
    .with_group("Checks"),
    Parameter::new("offline_wait", "Offline Wait", Range::Toggle, 0.0)
        .with_automation(Automation::NotAutomatable)
        .with_group("Checks"),
    Parameter::new("offline_fail", "Offline Fail", Range::Toggle, 0.0)
        .with_automation(Automation::NotAutomatable)
        .for_experts()
        .with_group("Checks"),
    Parameter::new(
        "peak",
        "Peak",
        Range::Linear {
            min: PEAK_FLOOR,
            max: 12.0,
        },
        PEAK_FLOOR,
    )
    .with_unit("dB")
    .read_only()
    .with_group("Shown"),
    Parameter::new(
        "gain_reduction",
        "Gain Reduction",
        Range::Linear {
            min: -24.0,
            max: 0.0,
        },
        0.0,
    )
    .with_unit("dB")
    .read_only()
    .with_function(Function::GainReduction)
    .with_group("Shown"),
    Parameter::new(
        "phase",
        "Phase",
        Range::Linear {
            min: 0.0,
            max: 360.0,
        },
        0.0,
    )
    // Its third letter is two characters, which a name cut to a host's length does not part.
    .with_short_name("Pha\u{302}s")
    .with_unit("°")
    .with_decimals(0)
    .wrapping()
    .with_group("Checks"),
    Parameter::new("mark", "Mark", Range::Toggle, 0.0)
        .hidden()
        .with_group("Checks"),
    Parameter::new(
        "snap",
        "Snap",
        Range::Linear {
            min: -12.0,
            max: 12.0,
        },
        0.0,
    )
    .with_unit("dB")
    .with_interval(1.5)
    .with_ring(Ring::BoostCut)
    .with_group("Checks/Range"),
    Parameter::new(
        "depth",
        "Depth",
        Range::Linear {
            min: -60.0,
            max: 0.0,
        },
        0.0,
    )
    .with_unit("dB")
    .reversed()
    .with_group("Checks/Range"),
    Parameter::new(
        "macro",
        "Macro",
        Range::Linear {
            min: 0.0,
            max: 100.0,
        },
        0.0,
    )
    .with_unit("%")
    .with_dependents(&["fine_steps"])
    .with_group("Checks"),
    // Off by default: clap-validator takes a value that changes as the plugin plays for one that an event changed.
    Parameter::new("show_levels", "Show Levels", Range::Toggle, 0.0).with_group("Checks"),
    Parameter::new("curve_off", "Curve Off", Range::Toggle, 0.0)
        .with_function(Function::EqualizerBypass)
        .with_group("Checks"),
    Parameter::new("hiss", "Hiss", Range::Toggle, 0.0).with_group("Checks"),
    Parameter::new("show_editor", "Show Editor", Range::Toggle, 0.0)
        .with_automation(Automation::NotAutomatable)
        .with_group("Checks"),
];
/// Peak's least value, which silence reads as.
const PEAK_FLOOR: f64 = -60.0;
/// Drive's text: decibels of gain, "+6.0 dB", or of reduction, "6.0 dB less", as Drive Kind says.
fn drive_text(plain: f64, values: &Values<'_>) -> String {
    match values.value(DRIVE_KIND) {
        0 => format!("+{plain:.1} dB"),
        _ => format!("{plain:.1} dB less"),
    }
}
/// Drive's value of text as `drive_text` writes it for Drive Kind as it is, with or without the dB.
fn drive_parse(text: &str, values: &Values<'_>) -> Option<f64> {
    let number = match values.value(DRIVE_KIND) {
        0 => text.strip_prefix('+').unwrap_or(text),
        _ => text.strip_suffix("less")?.trim_end(),
    };
    number
        .strip_suffix("dB")
        .unwrap_or(number)
        .trim()
        .parse()
        .ok()
}
/// Threshold's segments: -60 to -24 dB over the first half, -24 to -0.1 dB up to 0.9, and Auto, 0 dB, above.
const THRESHOLD_SEGMENTS: [Segment; 3] = [
    Segment::linear(0.5, -60.0, -24.0),
    Segment::linear(0.9, -24.0, -0.1),
    Segment::linear(1.0, 0.0, 0.0),
];
/// Fine Steps' steps, from 0.
pub const FINE_STEPS: i32 = 4_096;
/// The gain in dB.
pub const GAIN: Param<f64> = Param::new(&PARAMETERS, 0);
/// The lookahead's choice, an index into `LOOKAHEAD_SAMPLES`.
pub const LOOKAHEAD: Param<usize> = Param::new(&PARAMETERS, 1);
/// The key's choice: Off, or `KEY_LISTEN`, the key in place of the input.
pub const KEY: Param<usize> = Param::new(&PARAMETERS, 2);
pub const KEY_LISTEN: usize = 1;
/// While on, the open editor moves the gain itself, an edit a second, as the user would: for a host's script to check
/// what the host records of an editor's edits, which setting a parameter from the script does not pass through.
pub const MOVE_GAIN: Param<bool> = Param::new(&PARAMETERS, 3);
/// A frequency in Hz that changes nothing of the sound: a logarithmic range, finer than a control surface's knob
/// steps, for a host's handling of both.
pub const FREQUENCY: Param<f64> = Param::new(&PARAMETERS, 4);
/// Solo's choice: Off, or one past the index in `SPEAKERS` of the speaker whose channel alone is not silenced. A layout
/// without that speaker is silent.
pub const SOLO: Param<usize> = Param::new(&PARAMETERS, 5);
/// While on, the output is repeated `ECHO_SECONDS` later at half its level: a tail of `ECHO_SECONDS`.
pub const ECHO: Param<bool> = Param::new(&PARAMETERS, 6);
/// While on, the latency is `MEASURED_SAMPLES` more than the lookahead's, as the processor finds and tells the host.
pub const MEASURE: Param<bool> = Param::new(&PARAMETERS, 7);
/// A step of `FINE_STEPS`, which changes nothing of the sound. Its text is the instance's: `MEASURED_TEXT` follows the
/// step while the processor has a latency measured.
pub const FINE: Param<i32> = Param::new(&PARAMETERS, 8);
/// A level in dB that changes nothing of the sound, along a taper of segments: −∞ at its least and Auto at its most.
pub const THRESHOLD: Param<f64> = Param::new(&PARAMETERS, 9);
/// While on, the lookahead adds no latency: the switch a VST3 host finds by its function, `LowLatencyMode`, and turns on
/// while it records with delay compensation constrained.
pub const LOW_LATENCY: Param<bool> = Param::new(&PARAMETERS, 10);
/// Whether Drive reads as gain or as reduction: it changes nothing of the sound, only Drive's text and its name.
pub const DRIVE_KIND: Param<usize> = Param::new(&PARAMETERS, 11);
/// A level whose text and name follow Drive Kind, which changes nothing of the sound either: named Drive for gain and
/// `DRIVE_REDUCTION` for reduction.
pub const DRIVE: Param<f64> = Param::new(&PARAMETERS, 12);
/// Drive Kind's default, Gain.
const DRIVE_KIND_DEFAULT: usize = 0;
/// Drive's name while Drive Kind is Reduction.
pub const DRIVE_REDUCTION: &str = "Reduction";
/// Send's index among the auxiliary outputs.
const SEND: usize = 0;
/// The auxiliary output of the gain as a control voltage: its index, its name, and its name while Drive Kind is
/// Reduction, when it carries how far the gain lowers the level.
const CV_OUTPUT: usize = 1;
pub const GAIN_CV: &str = "Gain CV";
pub const REDUCTION_CV: &str = "Reduction CV";
/// What follows Fine Steps' step in its text while a latency is measured.
pub const MEASURED_TEXT: &str = " measured";
/// While on, a processor's first offline block waits `OFFLINE_WAIT_SECONDS` before it is processed, as a plugin that
/// waits for its worker before it processes an offline render: for a host's handling of a long offline block.
pub const OFFLINE_WAIT: Param<bool> = Param::new(&PARAMETERS, 13);
/// While on, the processor says it could not process each offline block, which it leaves as it is with it off: for what
/// a host's render does with a plugin that fails. A real-time block does not fail, as the validators, which try every
/// parameter's values, take a block that fails for a fault.
pub const OFFLINE_FAIL: Param<bool> = Param::new(&PARAMETERS, 14);
/// The output's peak in the last block with Show Levels on, in dB: read-only.
pub const PEAK: Param<f64> = Param::new(&PARAMETERS, 15);
/// How far the gain lowered the last block with Show Levels on, in dB at most 0, and 0 for one whose input is silent, as
/// a compressor's is: read-only, by the function VST3 hosts find a plugin's gain reduction by.
pub const GAIN_REDUCTION: Param<f64> = Param::new(&PARAMETERS, 16);
/// An angle that changes nothing of the sound: its most lies next to its least, for a host's control to turn past them.
pub const PHASE: Param<f64> = Param::new(&PARAMETERS, 17);
/// A mark the editor's user sets, which changes nothing of the sound: hidden, it is in no host's list.
pub const MARK: Param<bool> = Param::new(&PARAMETERS, 18);
/// A level in dB that changes nothing of the sound, on every 1.5 dB alone, which a control surface's lights show from
/// 0 dB out.
pub const SNAP: Param<f64> = Param::new(&PARAMETERS, 19);
/// A level in dB that changes nothing of the sound, whose control runs from its most down to its least.
pub const DEPTH: Param<f64> = Param::new(&PARAMETERS, 20);
/// A macro in percent, which moves Fine Steps along with it, from its first step to its last.
pub const MACRO: Param<f64> = Param::new(&PARAMETERS, 21);
/// While on, Peak and Gain Reduction follow the sound; off, they stay as they are.
pub const SHOW_LEVELS: Param<bool> = Param::new(&PARAMETERS, 22);
/// While on, the equalizer's curve is flat, as with its one band taken out: it changes nothing of the sound. A control
/// surface's button for a plugin's equalizer turns it, by its function.
pub const CURVE_OFF: Param<bool> = Param::new(&PARAMETERS, 23);
/// While on, the output has a noise of the probe's own, below `HISS_FLOOR_DB`, which it tells the host as its floor.
pub const HISS: Param<bool> = Param::new(&PARAMETERS, 24);
/// The noise floor with Hiss on, in dBFS.
const HISS_FLOOR_DB: f32 = -60.0;
/// Hiss's amplitude, 6 dB below its floor.
const HISS_LEVEL: f32 = 0.0005;
/// Turned on, the probe's call on the main thread asks the host to show the editor, open or closed.
pub const SHOW_EDITOR: Param<bool> = Param::new(&PARAMETERS, 25);
/// The host's bypass, which plugframe adds after the plugin's parameters.
pub const BYPASS: Param<bool> = Param::bypass(&PARAMETERS);
/// The factory presets: the editor's menu and VST3, CLAP and AU hosts' preset menus list them.
pub const PRESETS: [Preset; 2] = [
    Preset::new("quiet", "Quiet", &[("gain", -12.0)])
        .with_creator("plugframe")
        .with_description("The gain at -12 dB")
        .with_tags(&[
            PresetTag::Instrument("Piano|A. Piano"),
            PresetTag::Style("Jazz"),
            PresetTag::Character("Soft"),
            PresetTag::Character("Clean"),
        ]),
    Preset::new("look-ahead", "Look ahead", &[("lookahead", 2.0)]),
];

/// How long after the output Echo repeats it.
pub const ECHO_SECONDS: f64 = 0.05;
/// What Measure adds to the latency.
pub const MEASURED_SAMPLES: u32 = 32;
/// How long Offline Wait has a processor's first offline block wait: seconds longer than any real-time host would wait
/// for a block, so that a host that times blocks out shows it.
pub const OFFLINE_WAIT_SECONDS: u64 = 3;
/// What a project's state holds after the zoom: then the length of the record of what the instance last saw, two
/// bytes, little-endian, the record (`SeenRecord`), then the Name, UTF-8.
pub const SEEN_MARK: &[u8; 6] = b"PfSeen";

/// The record of what the instance last saw a project's state `bytes` holds, and what follows it; `None` for a state
/// without one, as one of the zoom alone.
fn saved_record(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let seen = bytes.get(4..)?.strip_prefix(&SEEN_MARK[..])?;
    let (length, rest) = seen.split_at_checked(2)?;
    let length = u16::from_le_bytes(length.try_into().ok()?);
    rest.split_at_checked(usize::from(length))
}

/// The Name a project's state `bytes` holds; `None` for a state without one, as one of the zoom alone.
fn saved_name(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(saved_record(bytes)?.1).ok()
}

/// What the instance last saw, as a project's state `bytes` keeps it: for a host's test to read. `None` for a state
/// without it.
pub fn seen_in(bytes: &[u8]) -> Option<SeenRecord> {
    SeenRecord::read(saved_record(bytes)?.0)
}

/// `ECHO_SECONDS` in samples at `sample_rate`.
pub fn echo_samples(sample_rate: f64) -> usize {
    (ECHO_SECONDS * sample_rate).round() as usize
}

pub struct Probe {
    /// What tells the host of the latency the processor measured and of the Name typed in the editor.
    notifier: Arc<OnceLock<HostNotifier>>,
    /// What moves Fine Steps as Macro moves.
    edits: OnceLock<ParameterEdits>,
    /// The Name typed in the editor: a setting a project keeps.
    name: Arc<Mutex<String>>,
    /// The latency the processor measured beside the lookahead's.
    measured: Arc<AtomicU32>,
    /// The processor saw Show Editor turned on, and the call on the main thread is to ask for the editor.
    asks_for_editor: Arc<AtomicBool>,
    /// The peak of the last clip analysed.
    last_peak: Arc<LastPeak>,
    /// What the processor last saw of the host.
    seen: Arc<Seen>,
    /// The editor's zoom, as the bits of an `f32`: the editor keeps it, and a project's state saves it.
    zoom: Arc<AtomicU32>,
    /// What the editor's Work button starts, which ends with the probe.
    work: Arc<Work>,
    /// Which instance it is, by which its context outside the editor is kept.
    id: u64,
}

/// The next instance's id.
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

impl Probe {
    /// The peak of the last clip analysed, in dBFS; `None` before one was.
    pub fn last_peak_db(&self) -> Option<f64> {
        self.last_peak.db()
    }

    /// Takes back the Name `saved` holds; none leaves the Name as it is.
    fn restore_name(&self, saved: Option<&str>) {
        if let (Some(saved), Ok(mut name)) = (saved, self.name.lock()) {
            saved.clone_into(&mut name);
        }
    }
}

impl Plugin for Probe {
    const NAME: &'static str = "plugframe Probe";
    const VENDOR: &'static str = "plugframe";
    const URL: &'static str = "https://plugaudio.org";
    const EMAIL: &'static str = "probe@example.com";
    const MANUAL_URL: &'static str = "https://docs.rs/plugframe";
    const SUPPORT_URL: &'static str = "https://github.com/emulette/plugframe/issues";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;
    const PRESETS: &'static [Preset] = &PRESETS;
    /// The gain below 0 dB shows in the host's gain reduction meter.
    const GAIN_REDUCTION_METER: bool = true;
    /// The input's level and the output's, beside the gain reduction, in Pro Tools' meters, how far the gain changes
    /// either, up or down, the correlation of the output's first two channels, and the output's level again as it is,
    /// without the fall of Pro Tools' meters.
    const METERS: &'static [Meter] = &[
        Meter::new("Input", MeterKind::Input),
        Meter::new("Output", MeterKind::Output),
        Meter::new("Gain Change", MeterKind::GainChange),
        Meter::new("Correlation", MeterKind::Phase),
        Meter::new("Output, No Fall", MeterKind::Output).without_decay(),
    ];
    /// A bell of the gain at the frequency, and a compressor of `CURVE_RATIO` over the threshold: what an equalizer and
    /// a compressor with these parameters would show, though the probe is neither.
    const CURVES: &'static [Curve] = &[
        Curve::new(CurveKind::Equalizer, (20.0, 20_000.0), (-24.0, 24.0)),
        Curve::new(CurveKind::Dynamics, (-60.0, 0.0), (-60.0, 0.0)).with_meters(0, 1),
        Curve::new(CurveKind::Reduction, (-60.0, 0.0), (0.0, 60.0)),
    ];
    const SIDECHAIN: bool = true;
    const REQUESTS_TRANSPORT: bool = true;
    /// So that a processing AudioSuite render logs the clip it scanned before rendering it.
    const SCANS_CLIPS: bool = true;
    const LAYOUTS: &'static [Layout] = &LAYOUTS;
    const OVERVIEW: &'static [&'static str] = &["gain", "lookahead"];
    /// Return, which Send carries where the host gives it.
    const AUX_INPUTS: &'static [AuxBus] = &[AuxBus::new("Return", Layout::Stereo)];
    /// Send: Return, or the main input. The other the gain, or how far it lowers the level, as `aux_name` names it: a
    /// control voltage, on from the start in VST3 where Send is off.
    const AUX_OUTPUTS: &'static [AuxBus] = &[
        AuxBus::new("Send", Layout::Stereo),
        AuxBus::new(GAIN_CV, Layout::Mono)
            .on_from_start()
            .control_voltage(),
    ];

    type Processor = GainProcessor;

    fn new() -> Self {
        Probe {
            notifier: Arc::default(),
            edits: OnceLock::new(),
            name: Arc::default(),
            measured: Arc::default(),
            asks_for_editor: Arc::default(),
            last_peak: Arc::default(),
            seen: Arc::default(),
            zoom: Arc::new(AtomicU32::new(1f32.to_bits())),
            work: Arc::default(),
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        }
    }

    /// Notes the track, which the editor shows and a project's state keeps, and logs it.
    fn set_track(&self, track: &Track) {
        self.seen.told_track(track);
        log::info!(
            "track told: {:?}, colour {:?}, {:?}, instance group {:?}, instance name {:?}",
            track.name,
            track.color,
            track.kind,
            track.instance_group,
            track.instance_name
        );
    }

    /// Notes the host, which the editor shows and a project's state keeps, and logs it.
    fn set_host(&self, host: &Host) {
        self.seen.told_host(host);
        log::info!(
            "host told: {:?}, version {:?}, language {:?}, middle C {:?}",
            host.name,
            host.version,
            host.language,
            host.middle_c_octave
        );
    }

    /// Notes the project, which the editor shows and a project's state keeps, and logs it.
    fn set_project(&self, project: &Project) {
        self.seen.told_project(project);
        log::info!("project told: {project:?}");
    }

    fn set_host_notifier(&self, notifier: HostNotifier) {
        let _ = self.notifier.set(notifier);
    }

    fn set_parameter_edits(&self, edits: ParameterEdits) {
        let _ = self.edits.set(edits);
    }

    fn processor(
        &self,
        setup: &Setup,
        parameters: &Parameters,
    ) -> Result<GainProcessor, PluginError> {
        let latency = self.latency(setup, parameters);
        self.seen.made(setup, latency);
        if setup.role == Role::AudioSuite {
            log::info!("made to render, for a preview: {}", setup.preview);
        }
        let latency = latency as usize;
        let channels = setup.layout.channels();
        Ok(GainProcessor {
            gain: Smoothed::new(
                units::db_to_gain(parameters.value(GAIN)) as f32,
                RAMP_SECONDS,
                setup.sample_rate,
            ),
            lines: vec![vec![0.0; latency + 1]; channels],
            sends: vec![vec![0.0; latency + 1]; Layout::Stereo.channels()],
            echoes: vec![vec![0.0; echo_samples(setup.sample_rate).max(1)]; channels],
            echo_position: 0,
            speakers: setup.layout.speakers(),
            position: 0,
            seen: Arc::clone(&self.seen),
            reduction: 0.0,
            input_peak: 0.0,
            output_peak: 0.0,
            gain_change: 0.0,
            correlation: 1.0,
            measured: Arc::clone(&self.measured),
            show_editor: parameters.value(SHOW_EDITOR),
            asks_for_editor: Arc::clone(&self.asks_for_editor),
            notifier: self.notifier.get().cloned(),
            edits: self.edits.get().cloned().unwrap_or_default(),
            moved: (parameters.value(MACRO), parameters.value(FINE)),
            drive_kind: DRIVE_KIND_DEFAULT,
            hisses: false,
            scanned: None,
            waited: false,
        })
    }

    fn curve_values(
        &self,
        kind: CurveKind,
        parameters: &Parameters,
        inputs: &[f32],
        values: &mut [f32],
    ) {
        let gain = if parameters.value(CURVE_OFF) {
            0.0
        } else {
            parameters.value(GAIN)
        };
        let frequency = parameters.value(FREQUENCY);
        let threshold = parameters.value(THRESHOLD);
        for (value, &input) in values.iter_mut().zip(inputs) {
            let input = f64::from(input);
            let reduction = (input - threshold).max(0.0) * (1.0 - 1.0 / CURVE_RATIO);
            *value = match kind {
                CurveKind::Equalizer => gain * (-(input / frequency).log2().powi(2)).exp2(),
                CurveKind::Dynamics => input - reduction,
                CurveKind::Reduction => reduction,
                _ => 0.0,
            } as f32;
        }
    }

    fn noise_floor(&self, parameters: &Parameters) -> f32 {
        if parameters.value(HISS) {
            HISS_FLOOR_DB
        } else {
            f32::NEG_INFINITY
        }
    }

    /// The curve's one band: a bell of the gain at the frequency.
    fn equalizer_band(&self, index: usize, parameters: &Parameters) -> Option<EqualizerBand> {
        let state = if parameters.value(CURVE_OFF) {
            BandState::Bypassed
        } else {
            BandState::On
        };
        [GAIN.index(), FREQUENCY.index(), CURVE_OFF.index()]
            .contains(&index)
            .then(|| EqualizerBand::new(BandKind::Bell).with_state(state))
    }

    /// Drive's name follows Drive Kind, which the processor tells the host of as it sees it away from its default.
    fn parameter_name(&self, index: usize, parameters: &Parameters) -> Option<String> {
        (index == DRIVE.index() && parameters.value(DRIVE_KIND) != 0)
            .then(|| DRIVE_REDUCTION.to_owned())
    }

    /// The control voltage's name follows Drive Kind, as Drive's does.
    fn aux_name(
        &self,
        direction: AuxDirection,
        index: usize,
        parameters: &Parameters,
    ) -> Option<String> {
        (direction == AuxDirection::Output
            && index == CV_OUTPUT
            && parameters.value(DRIVE_KIND) != DRIVE_KIND_DEFAULT)
            .then(|| REDUCTION_CV.to_owned())
    }

    /// Fine Steps' text follows the latency measured, which the instance holds and the processor tells the host of.
    fn parameter_text(&self, index: usize, plain: f64, _parameters: &Parameters) -> Option<String> {
        (index == FINE.index() && self.measured.load(Ordering::Relaxed) != 0)
            .then(|| format!("{plain}{MEASURED_TEXT}"))
    }

    /// Fine Steps' step of a text with the measurement, whether or not there is one now.
    fn parse_parameter_text(
        &self,
        index: usize,
        text: &str,
        _parameters: &Parameters,
    ) -> Option<f64> {
        (index == FINE.index())
            .then(|| text.strip_suffix(MEASURED_TEXT)?.parse().ok())
            .flatten()
    }

    fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
        let lookahead = if parameters.value(LOW_LATENCY) {
            0
        } else {
            LOOKAHEAD_SAMPLES[parameters.value(LOOKAHEAD)]
        };
        lookahead + self.measured.load(Ordering::Relaxed)
    }

    /// The lookahead, so that an AudioSuite render shows where a head starts the clip: the probe's sound starts at its
    /// input, so the clip starts with the lookahead's silence, the sound in place.
    fn head(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
        if parameters.value(LOW_LATENCY) {
            0
        } else {
            LOOKAHEAD_SAMPLES[parameters.value(LOOKAHEAD)]
        }
    }

    /// Echo's repeat, after the output's end.
    fn tail(&self, setup: &Setup, parameters: &Parameters) -> Tail {
        if parameters.value(ECHO) {
            Tail::Samples(echo_samples(setup.sample_rate) as u32)
        } else {
            Tail::None
        }
    }

    /// A project, and a duplicate, keeps the editor's zoom, then `SEEN_MARK` and the record of what the instance last
    /// saw, then the Name; a preset keeps nothing beside the parameters.
    fn save(&self, kind: StateKind) -> Vec<u8> {
        if kind == StateKind::Preset {
            return Vec::new();
        }
        let mut bytes = self.zoom.load(Ordering::Relaxed).to_le_bytes().to_vec();
        bytes.extend_from_slice(SEEN_MARK);
        let record = self.seen.record();
        // The record keeps its strings short, so its length fits two bytes; one that did not would read as cut short.
        bytes.extend_from_slice(
            &u16::try_from(record.len())
                .unwrap_or(u16::MAX)
                .to_le_bytes(),
        );
        bytes.extend_from_slice(&record);
        if let Ok(name) = self.name.lock() {
            bytes.extend_from_slice(name.as_bytes());
        }
        bytes
    }

    fn adopt_state(&self, bytes: &[u8], _kind: StateKind) -> Option<Saved> {
        let gain = f64::from_le_bytes(bytes.strip_prefix(OLD_STATE_MARK)?.try_into().ok()?);
        Some(Saved::new(vec![("gain".to_owned(), gain)], Vec::new()))
    }

    /// A state without a zoom, or a preset's, even in a project's bytes, leaves the zoom as it is; a zoom that is not a
    /// finite one above 0 is no state the probe saved. What follows the zoom, which the processor saw, is not taken
    /// back; the Name is, a preset's in a project's bytes too, and a state without one leaves it as it is.
    fn restore(&self, bytes: &[u8], kind: StateKind) -> Result<(), PluginError> {
        self.seen.restored(kind);
        if bytes.is_empty() {
            return Ok(());
        }
        let saved = saved_name(bytes);
        // A preset may bring a project's bytes (`Plugin::restore`): its Name is a setting the preset keeps, and its zoom
        // and what the processor saw are not.
        if kind == StateKind::Preset {
            self.restore_name(saved);
            return Ok(());
        }
        let (zoom, rest) = bytes.split_at_checked(4).ok_or(errors::ZOOM_UNSAVED)?;
        if !rest.is_empty() && saved.is_none() {
            return Err("the state's part after the zoom is not one the probe saves: the mark, the record's length and the record, then a UTF-8 Name".into());
        }
        let zoom = <[u8; 4]>::try_from(zoom)
            .ok()
            .map(f32::from_le_bytes)
            .filter(|zoom| zoom.is_finite() && *zoom > 0.0)
            .ok_or(errors::ZOOM_UNSAVED)?;
        self.zoom.store(zoom.to_bits(), Ordering::Relaxed);
        self.restore_name(saved);
        Ok(())
    }

    /// The Name is the one setting beside the parameters, in a project's state; the zoom and what the processor saw
    /// are none.
    fn state_matches(&self, saved: &[u8], kind: StateKind) -> bool {
        kind == StateKind::Preset
            || self
                .name
                .lock()
                .is_ok_and(|name| saved_name(saved).is_none_or(|saved| saved == name.as_str()))
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        Some(Box::new(editor::editor(
            Arc::clone(&self.last_peak),
            Arc::clone(&self.seen),
            Arc::clone(&self.zoom),
            Arc::clone(&self.name),
            Arc::clone(&self.notifier),
            Arc::clone(&self.work),
        )))
    }

    fn analysis(&self) -> Option<Box<dyn Analysis>> {
        Some(Box::new(ClipPeak::new(
            Arc::clone(&self.last_peak),
            self.id,
        )))
    }

    /// Kept on the main thread, where it is given, for the analysis to set the gain through as a run ends.
    fn host_context(&self, context: EditorContext) {
        log::info!(
            "context outside the editor given on thread {:?}",
            std::thread::current().id()
        );
        analysis::keep_context(self.id, context);
    }

    /// The measurement changed, or Show Editor was turned on, which has the host asked for the editor: counted, which
    /// the editor shows and a project's state keeps, and logged.
    fn on_main_thread(&self, context: &EditorContext) {
        self.seen.called_on_main_thread();
        log::info!(
            "called on thread {:?}, {} samples measured",
            std::thread::current().id(),
            self.measured.load(Ordering::Relaxed)
        );
        if self.asks_for_editor.swap(false, Ordering::Relaxed) {
            let taken = context.request_open_editor();
            log::info!("editor asked of the host, taken: {taken}");
        }
    }
}

impl Vst3Plugin for Probe {
    const CLASS_ID: [u32; 4] = [0x5046_5052, 0x4F42_0001, 0x6E19_C4A7, 0x3B58_92D0];
    const SUBCATEGORIES: &'static str = "Fx|Tools";
    const REPLACES: &'static [Replaced] =
        &[Replaced::new(OLD_CLASS).with_parameters(&[(7, "gain"), (3, "bypass")])];
}

impl ClapPlugin for Probe {
    const ID: &'static str = "dev.plugframe.probe";
    const DESCRIPTION: &'static str = "A gain with a lookahead that changes the latency";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::UTILITY];
    /// A page of the sound and one of the checks, its second knob left empty, in a section of their own.
    const REMOTE_CONTROLS: &'static [RemoteControls] = &[
        RemoteControls::new(
            "Main",
            &["gain", "lookahead", "low_latency", "key", "solo", "echo"],
        ),
        RemoteControls::new(
            "Checks",
            &["frequency", "", "fine_steps", "threshold", "measure"],
        )
        .in_section("Checks"),
    ];
}

/// How long the gain takes to move to a new value.
pub const RAMP_SECONDS: f64 = 0.01;

/// The correlation of `left` and `right`, from -1 to 1; not a number where either is silent.
fn correlation(left: &[f32], right: &[f32]) -> f32 {
    let product = |one: &[f32], other: &[f32]| -> f32 {
        one.iter().zip(other).map(|(one, other)| one * other).sum()
    };
    product(left, right) / (product(left, left) * product(right, right)).sqrt()
}

/// The gain, ramped, through a delay line as long as the latency it was made with, then Echo, then Solo.
pub struct GainProcessor {
    gain: Smoothed,
    lines: Vec<Vec<f32>>,
    /// Send's delay lines, as long as the main channels'.
    sends: Vec<Vec<f32>>,
    /// Each channel's output of `ECHO_SECONDS` before, which Echo repeats.
    echoes: Vec<Vec<f32>>,
    echo_position: usize,
    /// The speaker each channel feeds.
    speakers: &'static [Speaker],
    position: usize,
    seen: Arc<Seen>,
    /// How far below 0 dB the gain went in the last block, in decibels.
    reduction: f32,
    /// The input's peak in the last block, as the delay line took it, and the output's.
    input_peak: f32,
    output_peak: f32,
    /// How far from 0 dB the gain went in the last block, up or down, in decibels.
    gain_change: f32,
    /// The correlation of the output's first two channels in the last block: 1 for one channel, and not a number for
    /// silence.
    correlation: f32,
    /// The latency measured beside the lookahead's, which Measure sets.
    measured: Arc<AtomicU32>,
    /// Show Editor as the processor last saw it, and what tells the call on the main thread that it was turned on.
    show_editor: bool,
    asks_for_editor: Arc<AtomicBool>,
    notifier: Option<HostNotifier>,
    edits: ParameterEdits,
    /// Macro and Fine Steps as the processor last saw or set them.
    moved: (f64, i32),
    /// Drive Kind as the processor last saw it, which names Drive: from its default, which hosts read the names at as
    /// they load the probe, so that a first block at another, as a host set before processing started, tells the host.
    drive_kind: usize,
    /// Hiss as the processor last saw it: from off, at which hosts are told no noise floor.
    hisses: bool,
    /// The frames of the clip an AudioSuite render scanned and its peak, until the render's first block logs them.
    scanned: Option<(usize, f32)>,
    /// Offline Wait had an offline block of this processor wait.
    waited: bool,
}

impl Processor for GainProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        self.seen.see(block);
        // Only offline, where a block may wait and log: the host renders as fast as the plugin goes.
        if !self.waited && block.mode() == ProcessMode::Offline && block.value(OFFLINE_WAIT) {
            self.waited = true;
            #[expect(
                clippy::disallowed_methods,
                reason = "Offline Wait is to hold the host's render up"
            )]
            std::thread::sleep(std::time::Duration::from_secs(OFFLINE_WAIT_SECONDS));
            log::info!("offline block waited {OFFLINE_WAIT_SECONDS} s");
        }
        if block.mode() == ProcessMode::Offline && block.value(OFFLINE_FAIL) {
            block.fail();
        }
        // Only after an AudioSuite render's scan, on its thread, which is not a real-time one.
        if let Some((frames, peak)) = self.scanned.take() {
            log::info!(
                "clip scanned: {frames} frames, peak {:.1} dBFS",
                units::gain_to_db(f64::from(peak))
            );
        }
        // The measurement is the processor's own: it tells the host as it changes, and the next processor has it.
        let measured = if block.value(MEASURE) {
            MEASURED_SAMPLES
        } else {
            0
        };
        if self.measured.swap(measured, Ordering::Relaxed) != measured
            && let Some(notifier) = &self.notifier
        {
            notifier.notify(Notice::Latency);
            notifier.notify(Notice::ParameterTexts);
            notifier.call_on_main_thread();
        }
        let show_editor = block.value(SHOW_EDITOR);
        if show_editor && !self.show_editor {
            self.asks_for_editor.store(true, Ordering::Relaxed);
            if let Some(notifier) = &self.notifier {
                notifier.call_on_main_thread();
            }
        }
        self.show_editor = show_editor;
        let drive_kind = block.value(DRIVE_KIND);
        if drive_kind != self.drive_kind {
            self.drive_kind = drive_kind;
            if let Some(notifier) = &self.notifier {
                notifier.notify(Notice::ParameterNames);
                notifier.notify(Notice::AuxNames);
            }
        }
        let hisses = block.value(HISS);
        if hisses != self.hisses {
            self.hisses = hisses;
            if let Some(notifier) = &self.notifier {
                notifier.notify(Notice::NoiseFloor);
            }
        }
        // Where Fine Steps changed too, as where a state or a preset set both, it stays as it was set.
        let (macro_, fine) = (block.value(MACRO), block.value(FINE));
        let moves = macro_ != self.moved.0 && fine == self.moved.1;
        self.moved = (macro_, fine);
        if moves {
            let step = (macro_ / 100.0 * f64::from(FINE_STEPS)).round() as i32;
            self.edits.set_value(FINE, step);
            self.moved.1 = step;
        }
        let echo = block.value(ECHO);
        let echo_slots = self.echoes.first().map_or(1, Vec::len);
        self.gain
            .set_target(units::db_to_gain(block.plain(GAIN)) as f32);
        let slots = self.lines.first().map_or(1, Vec::len);
        let frames = block.frames();
        // Listening, the key in place of the input: each channel its key channel, the key's last where the key has fewer
        // (a mono key on every channel), and no key silence.
        let listen = (block.value(KEY) == KEY_LISTEN).then(|| block.key().unwrap_or(&[]));
        let solo = block
            .value(SOLO)
            .checked_sub(1)
            .map(|choice| SPEAKERS[choice]);
        // Send, from the input before the block is processed in place: Return where the host gives it, and each main
        // channel otherwise, the input's last where it has fewer.
        let returned = block.aux_input(0);
        let (channels, sends) = block.channels_and_aux_outputs();
        let mut send = sends.get_mut(SEND).and_then(|send| send.as_deref_mut());
        let mut position = self.position;
        for frame in 0..frames {
            let next = (position + 1) % slots;
            for (index, line) in self.sends.iter_mut().enumerate() {
                line[position] = match returned {
                    Some(returned) => returned[index][frame],
                    None => channels
                        .get(index)
                        .or(channels.last())
                        .map_or(0.0, |channel| channel[frame]),
                };
                if let Some(send) = send.as_deref_mut() {
                    send[index][frame] = line[next];
                }
            }
            position = next;
        }
        let (channels, sends) = block.channels_and_aux_outputs();
        let mut voltage = sends
            .get_mut(CV_OUTPUT)
            .and_then(|sends| sends.as_deref_mut()?.first_mut());
        let (mut lowest, mut highest) = (1.0f32, 1.0f32);
        let (mut input_peak, mut output_peak) = (0.0f32, 0.0f32);
        for frame in 0..frames {
            let gain = self.gain.advance();
            lowest = lowest.min(gain);
            highest = highest.max(gain);
            if let Some(voltage) = voltage.as_deref_mut() {
                voltage[frame] = if drive_kind == DRIVE_KIND_DEFAULT {
                    gain
                } else {
                    1.0 - gain
                };
            }
            let next = (self.position + 1) % slots;
            for (index, (line, channel)) in
                self.lines.iter_mut().zip(channels.iter_mut()).enumerate()
            {
                line[self.position] = match listen {
                    Some(key) => key.get(index).or(key.last()).map_or(0.0, |key| key[frame]),
                    None => channel[frame],
                };
                input_peak = input_peak.max(line[self.position].abs());
                let soloed = solo.is_none_or(|solo| self.speakers.get(index) == Some(&solo));
                let dry = line[next] * gain;
                let repeat = &mut self.echoes[index][self.echo_position];
                let wet = if echo { dry + *repeat * 0.5 } else { dry };
                *repeat = dry;
                channel[frame] = if soloed { wet } else { 0.0 };
                if hisses {
                    channel[frame] += if frame % 2 == 0 {
                        HISS_LEVEL
                    } else {
                        -HISS_LEVEL
                    };
                }
                output_peak = output_peak.max(channel[frame].abs());
            }
            self.position = next;
            self.echo_position = (self.echo_position + 1) % echo_slots;
        }
        self.reduction = -units::gain_to_db(f64::from(lowest)) as f32;
        let raised = units::gain_to_db(f64::from(highest)) as f32;
        self.gain_change = if raised > self.reduction {
            raised
        } else {
            -self.reduction
        };
        self.correlation = match channels {
            [left, right, ..] => correlation(left, right),
            _ => 1.0,
        };
        (self.input_peak, self.output_peak) = (input_peak, output_peak);
        if block.value(SHOW_LEVELS) {
            // Silence's decibels are none; its peak is the least.
            let peak = f64::from(output_peak.max(f32::MIN_POSITIVE));
            block.show(PEAK, units::gain_to_db(peak));
            let reduction = if input_peak > 0.0 {
                self.reduction
            } else {
                0.0
            };
            block.show(GAIN_REDUCTION, -f64::from(reduction));
        }
    }

    fn gain_reduction(&self) -> f32 {
        self.reduction
    }

    fn meters(&self, values: &mut [f32]) {
        values.copy_from_slice(&[
            self.input_peak,
            self.output_peak,
            self.gain_change,
            self.correlation,
            self.output_peak,
        ]);
    }

    fn scan_clip(&mut self, channels: &[&[f32]], _key: Option<&[&[f32]]>) {
        let (frames, peak) = self.scanned.get_or_insert((0, 0.0));
        *frames += channels.first().map_or(0, |channel| channel.len());
        for &sample in channels.iter().copied().flatten() {
            *peak = peak.max(sample.abs());
        }
    }

    fn reset(&mut self) {
        for line in self
            .lines
            .iter_mut()
            .chain(&mut self.sends)
            .chain(&mut self.echoes)
        {
            line.fill(0.0);
        }
        self.position = 0;
        self.echo_position = 0;
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        analysis::drop_context(self.id);
        #[cfg(target_os = "macos")]
        dropped::tell();
    }
}

/// The notification an instance posts as it drops, which observers take on the thread that dropped it: the AU test,
/// which cannot reach the statics of the bundle it loads, sees by it where the bundle drops its instances.
#[cfg(target_os = "macos")]
mod dropped {
    use std::ffi::{c_char, c_void};

    /// The notification's name.
    const NAME: &std::ffi::CStr = c"plugframe Probe dropped";

    const UTF8: u32 = 0x0800_0100;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFNotificationCenterGetLocalCenter() -> *const c_void;
        fn CFNotificationCenterPostNotification(
            center: *const c_void,
            name: *const c_void,
            object: *const c_void,
            user_info: *const c_void,
            deliver_immediately: u8,
        );
        fn CFStringCreateWithCString(
            allocator: *const c_void,
            text: *const c_char,
            encoding: u32,
        ) -> *const c_void;
        fn CFRelease(object: *const c_void);
    }

    /// Posts the notification to the process's local center, which tells its observers on this thread.
    pub fn tell() {
        // SAFETY: the name is nul-terminated, and the string made of it is released once, after the post.
        unsafe {
            let name = CFStringCreateWithCString(std::ptr::null(), NAME.as_ptr(), UTF8);
            if name.is_null() {
                return;
            }
            CFNotificationCenterPostNotification(
                CFNotificationCenterGetLocalCenter(),
                name,
                std::ptr::null(),
                std::ptr::null(),
                1,
            );
            CFRelease(name);
        }
    }
}

plugframe_vst3::export!(Probe);
plugframe_clap::export!(Probe);
plugframe_glue::export!(Probe);

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use plugframe::testing::{HostEdit, RecordingHost, TestHost};
    use plugframe::{
        HostEdits, Layout, ProcessMode, ProjectElement, ProjectElementKind, Transport,
    };

    use super::*;

    #[test]
    fn saved_solo_choices_18_through_42_keep_their_ambisonic_channels() {
        let host = TestHost::<Probe>::new().with_layout(Layout::Ambisonics4);
        host.activate(48_000.0, 1, ProcessMode::Realtime).unwrap();
        for acn in 0..25 {
            host.parameters().set_value(SOLO, 18 + acn);
            let mut channels = [[1.0]; 25];
            host.process(
                &mut channels.each_mut().map(|c| c.as_mut_slice()),
                Transport::default(),
            );
            for (index, channel) in channels.iter().enumerate() {
                assert_eq!(
                    channel[0],
                    if index == acn { 1.0 } else { 0.0 },
                    "ACN {acn}, channel {index}"
                );
            }
        }
    }

    #[test]
    fn the_meters_read_the_gain_either_way_and_the_correlation_of_the_output() {
        let host = TestHost::<Probe>::new();
        host.activate(48_000.0, 64, ProcessMode::Realtime).unwrap();
        let play = |gain: f64, right: f32| {
            host.parameters().set_value(GAIN, gain);
            for _ in 0..100 {
                host.process(
                    &mut [&mut [0.5; 64], &mut [0.5 * right; 64]],
                    Transport::default(),
                );
            }
            let meters = host.meters();
            assert_eq!(meters[1], meters[4], "the output's, twice");
            (meters[2], meters[3])
        };
        let near = |(change, correlation): (f32, f32), expected: (f32, f32)| {
            assert!((change - expected.0).abs() < 0.01, "{change}");
            assert!((correlation - expected.1).abs() < 0.01, "{correlation}");
        };
        near(play(6.0, 1.0), (6.0, 1.0));
        near(play(-6.0, -1.0), (-6.0, -1.0));
    }

    #[test]
    fn a_run_s_end_sets_the_gain_through_the_context_outside_the_editor() {
        let host = TestHost::<Probe>::new();
        host.give_host_context();
        let mut analysis = host.plugin().analysis().expect("the probe has an analysis");
        assert!(analysis.begin_clip(48_000.0, Layout::Mono));
        analysis.add(&[&[0.5, -0.25]]);
        analysis.end_clip();
        analysis.end_run();
        // A peak of 0.5, -6.02 dBFS, wants 0.02 dB more to be at -6 dBFS.
        assert!((host.parameters().value(GAIN) - 0.0206).abs() < 0.001);
    }

    /// Plays `frames` frames of `input` then silence, on one channel, in blocks of 64; the output.
    fn played(host: &TestHost<Probe>, input: &[f32], frames: usize) -> Vec<f32> {
        let mut output = Vec::with_capacity(frames);
        for start in (0..frames).step_by(64) {
            let mut block: Vec<f32> = (start..(start + 64).min(frames))
                .map(|frame| input.get(frame).copied().unwrap_or(0.0))
                .collect();
            host.process(&mut [&mut block], Transport::default());
            output.extend(block);
        }
        output
    }

    #[test]
    fn a_drive_kind_set_before_processing_starts_tells_the_host_the_names_it_gives() {
        let host = TestHost::<Probe>::new().with_layout(Layout::Mono);
        host.parameters().set_value(DRIVE_KIND, 1);
        assert_eq!(
            host.activate(48_000.0, 64, ProcessMode::Realtime).ok(),
            Some(0)
        );
        played(&host, &[], 64);
        assert_eq!(
            host.take_notices(),
            [Notice::ParameterNames, Notice::AuxNames]
        );
    }

    #[test]
    fn show_editor_turned_on_asks_the_host_for_the_editor_once() {
        let recording = Rc::new(RecordingHost::default());
        let host = TestHost::<Probe>::new()
            .with_layout(Layout::Mono)
            .with_host(Rc::clone(&recording) as Rc<dyn HostEdits>);
        assert!(host.activate(48_000.0, 64, ProcessMode::Realtime).is_ok());
        for (on, asked) in [(true, true), (true, false), (false, false), (true, true)] {
            host.parameters().set_value(SHOW_EDITOR, on);
            played(&host, &[], 64);
            host.call_main_thread();
            let expected: &[HostEdit] = if asked { &[HostEdit::OpenEditor] } else { &[] };
            assert_eq!(recording.take(), expected);
        }
    }

    #[test]
    fn a_project_s_state_cut_short_or_with_a_name_not_utf_8_is_refused_and_leaves_the_zoom() {
        let host = TestHost::<Probe>::new();
        let mut cut = 2f32.to_le_bytes().to_vec();
        cut.extend_from_slice(SEEN_MARK);
        cut.extend_from_slice(&10u16.to_le_bytes());
        cut.extend_from_slice(&[0; 9]);
        let mut garbled = 2f32.to_le_bytes().to_vec();
        garbled.extend_from_slice(SEEN_MARK);
        garbled.extend_from_slice(&10u16.to_le_bytes());
        garbled.extend_from_slice(&[0; 10]);
        garbled.push(0xff);
        for bytes in [cut, garbled] {
            assert!(host.plugin().restore(&bytes, StateKind::Project).is_err());
            assert_eq!(
                f32::from_bits(host.plugin().zoom.load(Ordering::Relaxed)),
                1.0
            );
        }
    }

    #[test]
    fn the_name_is_a_setting_a_project_keeps() {
        let host = TestHost::<Probe>::new();
        let earlier = host.save(StateKind::Project);
        if let Ok(mut name) = host.plugin().name.lock() {
            "프로브".clone_into(&mut name);
        }
        let named = host.save(StateKind::Project);
        assert!(!host.state_matches(&earlier, StateKind::Project));
        assert!(host.state_matches(&named, StateKind::Project));
        assert!(
            host.state_matches(&earlier, StateKind::Preset),
            "a preset keeps no name"
        );
        assert!(host.restore(&earlier, StateKind::Project).is_ok());
        assert!(host.state_matches(&earlier, StateKind::Project));
        assert!(host.restore(&named, StateKind::Project).is_ok());
        assert_eq!(
            host.plugin()
                .name
                .lock()
                .map(|name| name.clone())
                .ok()
                .as_deref(),
            Some("프로브")
        );
        // A state of the zoom alone leaves the Name, and so matches whatever it is.
        let zoom_alone = 1f32.to_le_bytes();
        assert!(
            host.plugin()
                .restore(&zoom_alone, StateKind::Project)
                .is_ok()
        );
        assert!(host.state_matches(&named, StateKind::Project));
        assert!(host.plugin().state_matches(&zoom_alone, StateKind::Project));
        // A preset in a project's bytes, as a .tfx is, brings its Name.
        let project = host.plugin().save(StateKind::Project);
        if let Ok(mut name) = host.plugin().name.lock() {
            "other".clone_into(&mut name);
        }
        assert!(host.plugin().restore(&project, StateKind::Preset).is_ok());
        assert!(host.plugin().state_matches(&project, StateKind::Project));
    }

    #[test]
    fn a_project_keeps_the_blocks_that_started_over_and_an_offline_edit() {
        let host = TestHost::<Probe>::new()
            .with_layout(Layout::Mono)
            .with_offline_edit(true);
        assert!(host.activate(48_000.0, 64, ProcessMode::Realtime).is_ok());
        // The first block after the processor is made starts over, the next follows on.
        played(&host, &[], 128);
        let seen = seen_in(&host.plugin().save(StateKind::Project))
            .expect("a project's state keeps the record of what the probe saw");
        assert_eq!(seen.starts_over, 1);
        assert!(seen.offline_edit);
    }

    #[test]
    fn a_project_keeps_what_the_host_told_of_itself_and_of_the_project() {
        let mut told = Host::default();
        told.language = Some("ko-KR".to_owned());
        told.middle_c_octave = Some(-1);
        let mut track = ProjectElement::new(ProjectElementKind::Track);
        track.name = Some("Vocals".to_owned());
        let mut project = Project::default();
        project.path = Some("/Songs/One.ptx".to_owned());
        project.location = vec![track, ProjectElement::new(ProjectElementKind::Device)];
        let host = TestHost::<Probe>::new()
            .with_host_info(&told)
            .with_project(&project);
        let seen = seen_in(&host.plugin().save(StateKind::Project))
            .expect("a project's state keeps the record of what the probe saw");
        assert_eq!(seen.host, Some(told));
        assert_eq!(seen.project_path, project.path);
        assert_eq!(seen.location, "Track Vocals / Device");
    }

    /// A host that checks its plugins' states, as clap-validator does, saves a project, takes it back into a new
    /// instance and saves again: the record keeps nothing the restore itself changes.
    #[test]
    fn a_project_taken_back_saves_the_same_bytes() {
        let saved = Probe::new();
        saved.set_track(&Track::default());
        let project = saved.save(StateKind::Project);
        let taken_back = Probe::new();
        taken_back.set_track(&Track::default());
        assert!(taken_back.restore(&project, StateKind::Project).is_ok());
        assert_eq!(taken_back.save(StateKind::Project), project);
    }

    #[test]
    fn a_zoom_the_probe_never_saves_is_refused() {
        for zoom in [0f32, f32::NAN] {
            assert!(
                Probe::new()
                    .restore(&zoom.to_le_bytes(), StateKind::Project)
                    .is_err()
            );
        }
    }
}
