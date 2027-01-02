//! A gain to start a plugin from: the output is the input times the gain, ramped over 10 ms as the gain changes, so
//! that a change does not click. Its editor has a slider for the gain and a check box for the host's bypass, which
//! plugframe adds to every plugin.
//!
//! Make the plugin yours first: its names, ids and codes, here and in the package's manifest, which must agree. Then
//! put your processing in place of the gain's, and your parameters and widgets beside it.

use plugframe::{
    Block, Editor, Param, Parameter, Parameters, Plugin, PluginError, Processor, Range, Setup,
    Smoothed, units,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_ui::egui::{self, Ui, vec2};
use plugframe_ui::{Frame, widgets};
use plugframe_vst3::Vst3Plugin;

/// The parameters, in the order hosts list them. A parameter's id is what sessions save: choose yours before the
/// plugin's first release and never change it after.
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

/// The plugin. Name it as yours.
pub struct MyEffect;

impl Plugin for MyEffect {
    /// The plugin's name in hosts: the same as the manifest's `name`.
    const NAME: &'static str = "My Effect";
    /// The vendor's name in hosts: the same as the manifest's `vendor`.
    const VENDOR: &'static str = "Example";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;
    /// The crate whose lines the log keeps: this one, named so that the binaries do not hold the type's full name for it.
    const LOG_CRATE: Option<&'static str> = Some(env!("CARGO_CRATE_NAME"));

    type Processor = MyEffectProcessor;

    fn new() -> Self {
        MyEffect
    }

    /// Makes the processor on the host's main thread, before processing starts: allocate what your processing holds
    /// here.
    fn processor(
        &self,
        setup: &Setup,
        parameters: &Parameters,
    ) -> Result<MyEffectProcessor, PluginError> {
        Ok(MyEffectProcessor {
            gain: Smoothed::new(
                units::db_to_gain(parameters.value(GAIN)) as f32,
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
        ui.heading("My Effect");
        widgets::slider(ui, frame, GAIN);
        widgets::toggle(ui, frame, BYPASS);
    });
}

/// The gain, ramped to each new value. It allocates nothing as it processes.
pub struct MyEffectProcessor {
    gain: Smoothed,
}

impl Processor for MyEffectProcessor {
    /// Processes a block in place on the audio thread, where nothing may allocate, lock, block or log: your
    /// processing goes here.
    fn process(&mut self, block: &mut Block<'_, '_>) {
        self.gain
            .set_target(units::db_to_gain(block.value(GAIN)) as f32);
        let frames = block.frames();
        let channels = block.channels();
        for frame in 0..frames {
            let gain = self.gain.advance();
            for channel in channels.iter_mut() {
                channel[frame] *= gain;
            }
        }
    }

    /// Clears what the processor holds of the audio, as the host asks; a gain holds nothing.
    fn reset(&mut self) {}
}

impl Vst3Plugin for MyEffect {
    /// The id VST3 hosts know the plugin by: four numbers of your own, made at random once and never changed. Do not
    /// keep this one, which every plugin made from the template would share.
    const CLASS_ID: [u32; 4] = [0x4D59_4658, 0x0000_0001, 0x1F2E_3D4C, 0x5B6A_7988];
    /// Where VST3 hosts list the plugin, in Steinberg's subcategories, such as `Fx|Dynamics` or `Fx|Reverb`.
    const SUBCATEGORIES: &'static str = "Fx|Tools";
}

impl ClapPlugin for MyEffect {
    /// The id CLAP hosts know the plugin by: a reverse domain name of your own, never changed.
    const ID: &'static str = "com.example.my-effect";
    /// The line CLAP hosts show beside the name.
    const DESCRIPTION: &'static str = "A gain to start a plugin from";
    /// What the plugin is, for hosts that sort by it.
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::UTILITY];
}

plugframe_vst3::export!(MyEffect);
plugframe_clap::export!(MyEffect);
plugframe_glue::export!(MyEffect);
