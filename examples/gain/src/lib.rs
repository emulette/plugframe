//! A gain: the output is the input times the gain, ramped over 10 ms as the gain changes, so that a change does not
//! click. It scales every channel alike, so it takes every speaker layout, from mono to 9.1.6. Its editor has a slider
//! for the gain and a check box for the host's bypass, which plugframe adds to every plugin.

use plugframe::{
    Block, Editor, Layout, Param, Parameter, Parameters, Plugin, PluginError, Processor, Range,
    Setup, Smoothed,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_ui::egui::{self, Ui, vec2};
use plugframe_ui::{Frame, widgets};
use plugframe_vst3::Vst3Plugin;

/// The parameters, in the order hosts list them.
const PARAMETERS: [Parameter; 1] = [Parameter::new(
    "gain",
    "Gain",
    Range::Linear {
        min: -24.0,
        max: 12.0,
    },
    0.0,
)
.with_unit("dB")];

/// The gain in dB.
pub const GAIN: Param<f64> = Param::new(&PARAMETERS, 0);
/// The host's bypass, which plugframe adds after the plugin's parameters.
pub const BYPASS: Param<bool> = Param::bypass(&PARAMETERS);

/// How long the gain takes to move to a new value.
pub const RAMP_SECONDS: f64 = 0.01;

pub struct Gain;

impl Plugin for Gain {
    const NAME: &'static str = "plugframe Gain";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;
    // Every layout: the host picks the track's. Without this, a plugin takes mono and stereo.
    const LAYOUTS: &'static [Layout] = &[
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
        Layout::Ambisonics2,
        Layout::Ambisonics3,
        Layout::Ambisonics4,
        Layout::Ambisonics5,
        Layout::Ambisonics6,
        Layout::Ambisonics7,
    ];

    type Processor = GainProcessor;

    fn new() -> Self {
        Gain
    }

    fn processor(
        &self,
        setup: &Setup,
        parameters: &Parameters,
    ) -> Result<GainProcessor, PluginError> {
        Ok(GainProcessor {
            gain: Smoothed::new(
                linear(parameters.value(GAIN)),
                RAMP_SECONDS,
                setup.sample_rate,
            ),
        })
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        Some(Box::new(plugframe_ui::editor(
            vec2(320.0, 120.0),
            (),
            update,
        )))
    }
}

/// The editor's layout, drawn each frame: the widgets bound to a parameter reach the host as edits.
fn update(ui: &mut Ui, _state: &mut (), frame: &mut Frame<'_, ()>) {
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("plugframe Gain");
        widgets::slider(ui, frame, GAIN);
        widgets::toggle(ui, frame, BYPASS);
    });
}

/// `db` as a linear gain.
fn linear(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

/// The gain, ramped to each new value. It allocates nothing as it processes.
pub struct GainProcessor {
    gain: Smoothed,
}

impl Processor for GainProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        self.gain.set_target(linear(block.value(GAIN)));
        let frames = block.frames();
        let channels = block.channels();
        for frame in 0..frames {
            let gain = self.gain.advance();
            for channel in channels.iter_mut() {
                channel[frame] *= gain;
            }
        }
    }

    /// A gain holds nothing of the audio it processed.
    fn reset(&mut self) {}
}

impl Vst3Plugin for Gain {
    const CLASS_ID: [u32; 4] = [0x5046_4741, 0x494E_0001, 0x8A2C_7E31, 0x1D0F_6B52];
    const SUBCATEGORIES: &'static str = "Fx|Tools";
}

impl ClapPlugin for Gain {
    const ID: &'static str = "dev.plugframe.example.gain";
    const DESCRIPTION: &'static str = "A gain";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::UTILITY];
}

plugframe_vst3::export!(Gain);
plugframe_clap::export!(Gain);
plugframe_glue::export!(Gain);
