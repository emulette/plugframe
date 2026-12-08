//! plugframe's probe: a plugin with every feature plugframe has, to check plugframe in hosts and in its bundle tests,
//! not to learn from (the examples are for that). It is a gain with a lookahead: the output is the input times the
//! gain, ramped over 10 ms as it changes, delayed by the lookahead, which is the plugin's latency. The lookahead is not
//! automatable, and changing it tells the host the new latency. Each parameter is in a group of its own. It has factory
//! presets, one AudioSuite plugin that both processes the clips and notes the peak of each, and an editor that shows what the processor
//! last saw of the host, to check a host against. It takes a key input: its Key parameter set to Listen, the output is
//! the key, a mono key on every channel, in place of the input, and no key is silence. It takes every layout plugframe
//! has, and its Solo parameter silences every channel but the one that feeds the speaker chosen. A project's state keeps
//! the editor's zoom, which the editor opens at.
//! An AAX instance keeps its context outside the editor on the main thread, through which its analysis, as a run of
//! clips ends, sets the gain that would bring the last clip's peak to -6 dBFS; the log says on which threads.
mod analysis;
mod editor;
mod errors;
mod popup_menu;
mod seen;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use analysis::{ClipPeak, LastPeak};
use seen::Seen;

use plugframe::{
    Analysis, Automation, Block, Editor, EditorContext, Layout, Param, Parameter, Parameters,
    Plugin, PluginError, Preset, Processor, Range, Setup, Smoothed, Speaker, StateKind,
};
use plugframe_clap::ClapPlugin;
use plugframe_clap::features;
use plugframe_vst3::Vst3Plugin;

/// The lookahead choices, in samples.
pub const LOOKAHEAD_SAMPLES: [u32; 3] = [0, 64, 256];

/// The layouts the probe takes: every one plugframe has.
pub const LAYOUTS: [Layout; 13] = [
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
];

/// The speakers Solo keeps, in the order of its choices after Off.
pub const SPEAKERS: [Speaker; 17] = [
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
];

/// Solo's choices: Off, then each of `SPEAKERS` by its abbreviation.
const SOLO_CHOICES: [&str; 18] = [
    "Off", "M", "L", "R", "C", "LFE", "Ls", "Rs", "Lss", "Rss", "Ltf", "Rtf", "Ltm", "Rtm", "Ltr",
    "Rtr", "Lw", "Rw",
];

/// The abbreviation of `speaker`, as Solo lists it.
pub(crate) fn abbreviation(speaker: Speaker) -> &'static str {
    SPEAKERS
        .iter()
        .position(|&each| each == speaker)
        .map_or("?", |index| SOLO_CHOICES[index + 1])
}

const PARAMETERS: [Parameter; 6] = [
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
];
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
/// The host's bypass, which plugframe adds after the plugin's parameters.
pub const BYPASS: Param<bool> = Param::bypass(&PARAMETERS);
/// The factory presets: the editor's menu and VST3, CLAP and AU hosts' preset menus list them.
pub const PRESETS: [Preset; 2] = [
    Preset::new("Quiet", &[("gain", -12.0)]),
    Preset::new("Look ahead", &[("lookahead", 2.0)]),
];

pub struct Probe {
    /// The peak of the last clip analysed.
    last_peak: Arc<LastPeak>,
    /// What the processor last saw of the host.
    seen: Arc<Seen>,
    /// The editor's zoom, as the bits of an `f32`: the editor keeps it, and a project's state saves it.
    zoom: Arc<AtomicU32>,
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
}

impl Plugin for Probe {
    const NAME: &'static str = "plugframe Probe";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;
    const PRESETS: &'static [Preset] = &PRESETS;
    /// The gain below 0 dB shows in Pro Tools' gain reduction meter.
    const GAIN_REDUCTION_METER: bool = true;
    const SIDECHAIN: bool = true;
    const LAYOUTS: &'static [Layout] = &LAYOUTS;

    type Processor = GainProcessor;

    fn new() -> Self {
        Probe {
            last_peak: Arc::default(),
            seen: Arc::default(),
            zoom: Arc::new(AtomicU32::new(1f32.to_bits())),
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        }
    }

    fn processor(
        &self,
        setup: &Setup,
        parameters: &Parameters,
    ) -> Result<GainProcessor, PluginError> {
        let latency = self.latency(setup, parameters);
        self.seen
            .made(setup.sample_rate, latency, setup.layout, setup.key);
        let latency = latency as usize;
        Ok(GainProcessor {
            gain: Smoothed::new(
                linear(parameters.value(GAIN)),
                RAMP_SECONDS,
                setup.sample_rate,
            ),
            lines: vec![vec![0.0; latency + 1]; setup.layout.channels()],
            speakers: setup.layout.speakers(),
            position: 0,
            seen: Arc::clone(&self.seen),
            reduction: 0.0,
        })
    }

    fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
        LOOKAHEAD_SAMPLES[parameters.value(LOOKAHEAD)]
    }

    /// A project keeps the editor's zoom; a preset keeps nothing beside the parameters.
    fn save(&self, kind: StateKind) -> Vec<u8> {
        match kind {
            StateKind::Project => self.zoom.load(Ordering::Relaxed).to_le_bytes().to_vec(),
            StateKind::Preset => Vec::new(),
        }
    }

    /// A state without a zoom, as 0.1.0's, or a preset's, even in a project's bytes as an AAX .tfx preset brings them,
    /// leaves the zoom as it is; a zoom that is not a finite one above 0 is no state the probe saved.
    fn restore(&self, bytes: &[u8], kind: StateKind) -> Result<(), PluginError> {
        if kind == StateKind::Preset || bytes.is_empty() {
            return Ok(());
        }
        let zoom = <[u8; 4]>::try_from(bytes)
            .map(f32::from_le_bytes)
            .ok()
            .filter(|zoom| zoom.is_finite() && *zoom > 0.0)
            .ok_or(errors::ZOOM_UNSAVED)?;
        self.zoom.store(zoom.to_bits(), Ordering::Relaxed);
        Ok(())
    }

    /// The zoom is no setting: Pro Tools' Compare looks at the parameters alone.
    fn state_matches(&self, _saved: &[u8], _kind: StateKind) -> bool {
        true
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        Some(Box::new(editor::editor(
            Arc::clone(&self.last_peak),
            Arc::clone(&self.seen),
            Arc::clone(&self.zoom),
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
}

impl Vst3Plugin for Probe {
    const CLASS_ID: [u32; 4] = [0x5046_5052, 0x4F42_0001, 0x6E19_C4A7, 0x3B58_92D0];
    const SUBCATEGORIES: &'static str = "Fx|Tools";
}

impl ClapPlugin for Probe {
    const ID: &'static str = "dev.plugframe.probe";
    const DESCRIPTION: &'static str = "A gain with a lookahead that changes the latency";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::UTILITY];
}

/// How long the gain takes to move to a new value.
pub const RAMP_SECONDS: f64 = 0.01;

/// `db` as a linear gain.
fn linear(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

/// The gain, ramped, through a delay line as long as the lookahead it was made with, then Solo.
pub struct GainProcessor {
    gain: Smoothed,
    lines: Vec<Vec<f32>>,
    /// The speaker each channel feeds.
    speakers: &'static [Speaker],
    position: usize,
    seen: Arc<Seen>,
    /// How far below 0 dB the gain went in the last block, in decibels.
    reduction: f32,
}

impl Processor for GainProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        self.seen.see(block);
        self.gain.set_target(linear(block.plain(GAIN)));
        let slots = self.lines.first().map_or(1, Vec::len);
        let frames = block.frames();
        // Listening, the key in place of the input: each channel its key channel, the key's last where the key has fewer
        // (a mono key on every channel), and no key silence.
        let listen = (block.value(KEY) == KEY_LISTEN).then(|| block.key().unwrap_or(&[]));
        let solo = block
            .value(SOLO)
            .checked_sub(1)
            .map(|choice| SPEAKERS[choice]);
        let channels = block.channels();
        let mut lowest = 1.0f32;
        for frame in 0..frames {
            let gain = self.gain.advance();
            lowest = lowest.min(gain);
            let next = (self.position + 1) % slots;
            for (index, (line, channel)) in
                self.lines.iter_mut().zip(channels.iter_mut()).enumerate()
            {
                line[self.position] = match listen {
                    Some(key) => key.get(index).or(key.last()).map_or(0.0, |key| key[frame]),
                    None => channel[frame],
                };
                let soloed = solo.is_none_or(|solo| self.speakers.get(index) == Some(&solo));
                channel[frame] = if soloed { line[next] * gain } else { 0.0 };
            }
            self.position = next;
        }
        self.reduction = -20.0 * lowest.log10();
    }

    fn gain_reduction(&self) -> f32 {
        self.reduction
    }

    fn reset(&mut self) {
        for line in &mut self.lines {
            line.fill(0.0);
        }
        self.position = 0;
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        analysis::drop_context(self.id);
    }
}

plugframe_vst3::export!(Probe);
plugframe_clap::export!(Probe);
plugframe_glue::export!(Probe);

#[cfg(test)]
mod tests {
    use plugframe::Layout;
    use plugframe::testing::TestHost;

    use super::*;

    #[test]
    fn a_run_s_end_sets_the_gain_through_the_context_outside_the_editor() {
        let host = TestHost::<Probe>::new();
        host.give_host_context();
        let mut analysis = host.plugin().analysis().expect(errors::TEST_ANALYSIS);
        assert!(analysis.begin_clip(48_000.0, Layout::Mono));
        analysis.add(&[&[0.5, -0.25]]);
        analysis.end_clip();
        analysis.end_run();
        // A peak of 0.5, -6.02 dBFS, wants 0.02 dB more to be at -6 dBFS.
        assert!((host.parameters().value(GAIN) - 0.0206).abs() < 0.001);
    }

    #[test]
    fn a_project_keeps_the_editor_s_zoom_and_the_editor_opens_at_it() {
        let saved = Probe::new();
        saved.zoom.store(1.5f32.to_bits(), Ordering::Relaxed);
        let project = saved.save(StateKind::Project);
        assert!(saved.save(StateKind::Preset).is_empty());
        let reopened = Probe::new();
        assert!(reopened.restore(&project, StateKind::Project).is_ok());
        let editor = reopened.editor().map(|editor| editor.size());
        assert_eq!(editor, Some((540.0, 780.0)));
        // A state without a zoom, as 0.1.0 saved, opens at 100%; a zoom the probe never saves is refused.
        assert!(
            reopened
                .restore(&0f32.to_le_bytes(), StateKind::Project)
                .is_err()
        );
        assert!(
            reopened
                .restore(&f32::NAN.to_le_bytes(), StateKind::Project)
                .is_err()
        );
        let earlier = Probe::new();
        assert!(earlier.restore(&[], StateKind::Project).is_ok());
        assert!(
            earlier.restore(&project, StateKind::Preset).is_ok(),
            "a .tfx preset's project bytes leave the zoom"
        );
        assert_eq!(
            earlier.editor().map(|editor| editor.size()),
            Some((360.0, 520.0))
        );
    }
}
