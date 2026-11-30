//! A lookahead peak limiter: it holds the audio back by the lookahead, so that it knows the peaks ahead and has the
//! gain down before they arrive, and nothing comes out above the ceiling. The lookahead, up to 85 ms, is the plugin's
//! latency, which is what the example shows: the user changes it and the host is told, the audio is delayed by exactly
//! it, the processor starts over where playback does, the release is the tail, and a delta takes the delayed input.
//! The manifest makes it a processing AudioSuite plugin in Pro Tools too.

mod limiter;

use limiter::Limiter;
use plugframe::{
    Automation, Block, Editor, Param, Parameter, Parameters, Plugin, PluginError, Processor, Range,
    Setup, Tail,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_ui::egui::{self, Ui, vec2};
use plugframe_ui::{Frame, widgets};
use plugframe_vst3::Vst3Plugin;

/// The lookahead's choices in ms, in the order of the parameter's labels.
pub const LOOKAHEAD_MS: [f64; 4] = [1.0, 5.0, 20.0, 85.0];

/// The parameters, in the order hosts list them.
const PARAMETERS: [Parameter; 4] = [
    Parameter::new(
        "ceiling",
        "Ceiling",
        Range::Linear {
            min: -24.0,
            max: 0.0,
        },
        -1.0,
    )
    .with_unit("dB"),
    Parameter::new(
        "release",
        "Release",
        Range::Logarithmic {
            min: 10.0,
            max: 1_000.0,
        },
        100.0,
    )
    .with_unit("ms")
    .with_decimals(0),
    Parameter::new(
        "lookahead",
        "Lookahead",
        Range::Choice(&["1 ms", "5 ms", "20 ms", "85 ms"]),
        2.0,
    )
    .with_short_name("Look")
    .with_automation(Automation::ChangesLatency),
    Parameter::new("delta", "Delta", Range::Toggle, 0.0),
];

/// The most the output may reach, in dB.
pub const CEILING: Param<f64> = Param::new(&PARAMETERS, 0);
/// How long the gain takes to come back up after a peak, in ms.
pub const RELEASE: Param<f64> = Param::new(&PARAMETERS, 1);
/// How far ahead the limiter looks: an index into `LOOKAHEAD_MS`, and the plugin's latency.
pub const LOOKAHEAD: Param<usize> = Param::new(&PARAMETERS, 2);
/// Whether the output is what the limiter takes away rather than what it leaves.
pub const DELTA: Param<bool> = Param::new(&PARAMETERS, 3);
/// The host's bypass, which plugframe adds after the plugin's parameters.
pub const BYPASS: Param<bool> = Param::bypass(&PARAMETERS);

/// The limiter plugin.
pub struct Lookahead;

impl Plugin for Lookahead {
    const NAME: &'static str = "plugframe Lookahead";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;

    type Processor = LimiterProcessor;

    fn new() -> Self {
        Lookahead
    }

    fn processor(
        &self,
        setup: &Setup,
        parameters: &Parameters,
    ) -> Result<LimiterProcessor, PluginError> {
        Ok(LimiterProcessor {
            limiter: Limiter::new(
                self.latency(setup, parameters) as usize,
                setup.sample_rate,
                linear(parameters.value(CEILING)),
                parameters.value(RELEASE),
            ),
        })
    }

    /// The lookahead, which is how late the audio comes out.
    fn latency(&self, setup: &Setup, parameters: &Parameters) -> u32 {
        samples(LOOKAHEAD_MS[parameters.value(LOOKAHEAD)], setup.sample_rate)
    }

    /// The release: the gain is still coming back up from the last peak for about that long.
    fn tail(&self, setup: &Setup, parameters: &Parameters) -> Tail {
        Tail::Samples(samples(parameters.value(RELEASE), setup.sample_rate))
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        Some(Box::new(plugframe_ui::editor(
            vec2(320.0, 180.0),
            (),
            update,
        )))
    }
}

/// The editor's layout, drawn each frame: the widgets bound to a parameter reach the host as edits.
fn update(ui: &mut Ui, _state: &mut (), frame: &mut Frame<'_, ()>) {
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("plugframe Lookahead");
        widgets::slider(ui, frame, CEILING);
        widgets::slider(ui, frame, RELEASE);
        widgets::choice(ui, frame, LOOKAHEAD);
        widgets::toggle(ui, frame, DELTA);
        widgets::toggle(ui, frame, BYPASS);
    });
}

/// `db` as an amplitude.
fn linear(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// `milliseconds` as samples at `sample_rate`.
fn samples(milliseconds: f64, sample_rate: f64) -> u32 {
    (milliseconds * 0.001 * sample_rate).round() as u32
}

/// The limiter's processing. It allocates nothing as it processes: the rings of its gain were made with it.
pub struct LimiterProcessor {
    limiter: Limiter,
}

impl Processor for LimiterProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        // The block does not follow on from the last: the limiter forgets what it saw, as plugframe's delayed input
        // starts over from silence.
        if block.starts_over() {
            self.limiter.clear();
        }
        self.limiter
            .set(linear(block.value(CEILING)), block.value(RELEASE));
        let delta = block.value(DELTA);
        let channels = block.channels().len();
        for frame in 0..block.frames() {
            // The gain is made from the input as it arrives, and applied to the input delayed by the latency.
            let peak = (0..channels)
                .map(|channel| block.channels()[channel][frame].abs())
                .fold(0.0, f32::max);
            let gain = self.limiter.gain(peak);
            for channel in 0..channels {
                let delayed = block.delayed_input(channel)[frame];
                let limited = delayed * gain;
                block.channels()[channel][frame] = if delta { limited - delayed } else { limited };
            }
        }
    }

    /// Forgets the audio the limiter saw, as the host's reset asks.
    fn reset(&mut self) {
        self.limiter.clear();
    }
}

impl Vst3Plugin for Lookahead {
    const CLASS_ID: [u32; 4] = [0x5046_4C4B, 0x4144_0001, 0x9C41_07E2, 0x3FA6_5D18];
    const SUBCATEGORIES: &'static str = "Fx|Dynamics";
}

impl ClapPlugin for Lookahead {
    const ID: &'static str = "dev.plugframe.example.lookahead";
    const DESCRIPTION: &'static str = "A lookahead peak limiter";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::LIMITER];
}

plugframe_vst3::export!(Lookahead);
plugframe_clap::export!(Lookahead);
plugframe_glue::export!(Lookahead);
