//! A ducker: the output is the input, lowered by the depth while the key, another track's audio the host routes to the
//! plugin's key input, is above the threshold, and for a moment after. The gain ramps over 10 ms as it goes down and
//! comes back, so that it does not click. Without a key it lowers nothing. Its editor shows whether a key comes in, and
//! of how many channels.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use plugframe::{
    Block, Editor, Param, Parameter, Parameters, Plugin, PluginError, Processor, Range, Setup,
    Smoothed,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_ui::egui::{self, Ui, vec2};
use plugframe_ui::{EguiEditor, Frame, widgets};
use plugframe_vst3::Vst3Plugin;

/// The parameters, in the order hosts list them.
const PARAMETERS: [Parameter; 2] = [
    Parameter::new(
        "threshold",
        "Threshold",
        Range::Linear {
            min: -60.0,
            max: 0.0,
        },
        -30.0,
    )
    .with_unit("dB"),
    Parameter::new(
        "depth",
        "Depth",
        Range::Linear {
            min: 0.0,
            max: 24.0,
        },
        12.0,
    )
    .with_unit("dB"),
];

/// The key's level, in dBFS, above which the input is lowered.
pub const THRESHOLD: Param<f64> = Param::new(&PARAMETERS, 0);
/// How far the input is lowered, in dB.
pub const DEPTH: Param<f64> = Param::new(&PARAMETERS, 1);
/// The host's bypass, which plugframe adds after the plugin's parameters.
pub const BYPASS: Param<bool> = Param::bypass(&PARAMETERS);

/// How long the gain takes to go down or come back.
pub const RAMP_SECONDS: f64 = 0.01;
/// How long the input stays lowered after the key was last above the threshold.
pub const HOLD_SECONDS: f64 = 0.05;

/// What the processor saw of the key, for the editor: its channels in the last block, 0 for none.
#[derive(Default)]
pub struct Seen {
    key_channels: AtomicU32,
}

pub struct Ducker {
    seen: Arc<Seen>,
}

impl Plugin for Ducker {
    const NAME: &'static str = "plugframe Ducker";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;
    /// The plugin takes a key: hosts offer the user to route another track's audio to it.
    const SIDECHAIN: bool = true;

    type Processor = DuckerProcessor;

    fn new() -> Self {
        Ducker {
            seen: Arc::default(),
        }
    }

    fn processor(
        &self,
        setup: &Setup,
        _parameters: &Parameters,
    ) -> Result<DuckerProcessor, PluginError> {
        Ok(DuckerProcessor {
            gain: Smoothed::new(1.0, RAMP_SECONDS, setup.sample_rate),
            hold: (HOLD_SECONDS * setup.sample_rate) as u32,
            held: 0,
            sample_rate: setup.sample_rate,
            seen: Arc::clone(&self.seen),
        })
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        Some(Box::new(editor(Arc::clone(&self.seen))))
    }
}

/// `db` as a linear gain.
fn linear(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

/// The gain, lowered while the key is loud. It allocates nothing as it processes.
pub struct DuckerProcessor {
    gain: Smoothed,
    /// How many frames the input stays lowered after the key was above the threshold, and how many are left.
    hold: u32,
    held: u32,
    sample_rate: f64,
    seen: Arc<Seen>,
}

impl Processor for DuckerProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        let threshold = linear(block.value(THRESHOLD));
        let lowered = linear(-block.value(DEPTH));
        // The key is read-only and outlives the borrow of the block, so it is read while the channels are written.
        let key = block.key().unwrap_or(&[]);
        self.seen
            .key_channels
            .store(key.len() as u32, Ordering::Relaxed);
        let frames = block.frames();
        let channels = block.channels();
        for frame in 0..frames {
            if key.iter().any(|channel| channel[frame].abs() > threshold) {
                self.held = self.hold;
            } else {
                self.held = self.held.saturating_sub(1);
            }
            self.gain
                .set_target(if self.held > 0 { lowered } else { 1.0 });
            let gain = self.gain.advance();
            for channel in channels.iter_mut() {
                channel[frame] *= gain;
            }
        }
    }

    /// What comes next does not follow on: the gain is back up, and nothing holds it down.
    fn reset(&mut self) {
        self.gain = Smoothed::new(1.0, RAMP_SECONDS, self.sample_rate);
        self.held = 0;
    }
}

/// What the editor shows: the key's channels as it last drew them.
pub struct Shown {
    seen: Arc<Seen>,
    drawn: u32,
}

/// The editor: the threshold, the depth, the bypass, and whether a key comes in.
fn editor(seen: Arc<Seen>) -> EguiEditor<Shown> {
    plugframe_ui::editor(vec2(320.0, 150.0), Shown { seen, drawn: 0 }, update)
        .redraw_when(|shown| shown.seen.key_channels.load(Ordering::Relaxed) != shown.drawn)
}

fn update(ui: &mut Ui, shown: &mut Shown, frame: &mut Frame<'_, Shown>) {
    shown.drawn = shown.seen.key_channels.load(Ordering::Relaxed);
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("plugframe Ducker");
        widgets::slider(ui, frame, THRESHOLD);
        widgets::slider(ui, frame, DEPTH);
        widgets::toggle(ui, frame, BYPASS);
        ui.label(match shown.drawn {
            0 => "Key: none".to_owned(),
            1 => "Key: mono".to_owned(),
            channels => format!("Key: {channels} channels"),
        });
    });
}

impl Vst3Plugin for Ducker {
    const CLASS_ID: [u32; 4] = [0x5046_4455, 0x434B_0001, 0x7C3A_95E1, 0x2D8B_4F06];
    const SUBCATEGORIES: &'static str = "Fx|Dynamics";
}

impl ClapPlugin for Ducker {
    const ID: &'static str = "dev.plugframe.example.ducker";
    const DESCRIPTION: &'static str = "A ducker, keyed by another track";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::COMPRESSOR];
}

plugframe_vst3::export!(Ducker);
plugframe_clap::export!(Ducker);
plugframe_glue::export!(Ducker);
