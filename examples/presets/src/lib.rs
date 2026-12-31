//! A saturator that shows presets of every kind: the factory presets of `Plugin::PRESETS`, the user's default, which a
//! new instance starts from, the user's own presets and an A/B comparison, which the editor keeps as `Settings`, and a
//! setting of the view that presets leave as it is.
//!
//! The sound is the input driven into a `tanh`, low-passed by a one-pole filter at the tone, blended with the input by
//! the mix and scaled to the output level.

mod editor;

use std::fs;
use std::io;
use std::path::PathBuf;

use plugframe::{
    Block, Editor, Param, Parameter, Parameters, Plugin, PluginError, Preset, PresetTag, Processor,
    Range, Settings, Setup, Smoothed, Tail, support_folder, text, units,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_vst3::Vst3Plugin;

/// The parameters, in the order hosts list them.
const PARAMETERS: [Parameter; 5] = [
    Parameter::new(
        "drive",
        "Drive",
        Range::Linear {
            min: 0.0,
            max: 36.0,
        },
        12.0,
    )
    .with_unit("dB"),
    Parameter::new(
        "tone",
        "Tone",
        Range::Logarithmic {
            min: 200.0,
            max: 20_000.0,
        },
        8_000.0,
    )
    .with_text(text::hertz, text::parse_hertz),
    Parameter::new(
        "mix",
        "Mix",
        Range::Linear {
            min: 0.0,
            max: 100.0,
        },
        100.0,
    )
    .with_unit("%")
    .with_decimals(0),
    Parameter::new(
        "output",
        "Output",
        Range::Linear {
            min: -24.0,
            max: 12.0,
        },
        0.0,
    )
    .with_unit("dB"),
    Parameter::new("curve", "Curve", Range::Toggle, 0.0).excluded_from_presets(),
];

/// The drive into the saturation, in dB.
pub const DRIVE: Param<f64> = Param::new(&PARAMETERS, 0);
/// The cutoff of the low-pass after the saturation, in Hz.
pub const TONE: Param<f64> = Param::new(&PARAMETERS, 1);
/// How much of the saturated sound the output has beside the input, in percent.
pub const MIX: Param<f64> = Param::new(&PARAMETERS, 2);
/// The level of the output, in dB.
pub const OUTPUT: Param<f64> = Param::new(&PARAMETERS, 3);
/// Whether the editor draws the saturation's curve: a setting of the view, which presets leave as it is.
pub const CURVE: Param<bool> = Param::new(&PARAMETERS, 4);

/// The factory presets, by parameter id and plain value; a parameter a preset does not name takes its default. The
/// editor's menu offers them, and VST3, CLAP and AU hosts list them. What each says of itself, VST3 and CLAP hosts show
/// and find it by: the tags are of the names VST3 hosts know.
pub const FACTORY_PRESETS: [Preset; 4] = [
    Preset::new("subtle", "Subtle", &[("drive", 3.0), ("mix", 50.0)])
        .with_creator("plugframe")
        .with_description("A little weight, for a whole mix")
        .with_tags(&[PresetTag::Character("Clean"), PresetTag::Character("Soft")]),
    Preset::new(
        "warm",
        "Warm",
        &[
            ("drive", 9.0),
            ("tone", 3_500.0),
            ("mix", 80.0),
            ("output", -3.0),
        ],
    )
    .with_creator("plugframe")
    .with_description("Rounded highs, for a bass or a voice")
    .with_tags(&[
        PresetTag::Instrument("Bass|E. Bass"),
        PresetTag::Style("Jazz"),
        PresetTag::Character("Warm"),
    ]),
    Preset::new(
        "crunch",
        "Crunch",
        &[("drive", 24.0), ("tone", 6_000.0), ("output", -9.0)],
    )
    .with_creator("plugframe")
    .with_description("Driven hard, for a guitar")
    .with_tags(&[
        PresetTag::Instrument("Guitar/Plucked|E. Guitar"),
        PresetTag::Character("Distorted"),
    ]),
    Preset::new(
        "parallel-grit",
        "Parallel grit",
        &[
            ("drive", 30.0),
            ("tone", 2_500.0),
            ("mix", 35.0),
            ("output", -6.0),
        ],
    )
    .with_creator("plugframe")
    .with_description("Dirt beneath a clean sound, for drums")
    .with_tags(&[
        PresetTag::Instrument("Drum&Perc"),
        PresetTag::Character("Distorted"),
    ]),
];

/// The file in the plugin's folder that holds the user's default.
pub const DEFAULT_FILE: &str = "Default.preset";

/// How long a setting takes to move to a new value.
pub const RAMP_SECONDS: f64 = 0.01;

/// How far below full scale the low-pass's output counts as silent: 120 dB.
const SILENT: f64 = 1e-6;

/// The saturator.
pub struct Saturator;

impl Plugin for Saturator {
    const NAME: &'static str = "plugframe Presets";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;
    const PRESETS: &'static [Preset] = &FACTORY_PRESETS;

    type Processor = SaturatorProcessor;

    fn new() -> Self {
        Saturator
    }

    /// Starts a new instance from the user's default, where they saved one: the parameters presets hold take its
    /// values, those it does not name their defaults. Without a file the declared defaults stand.
    fn initial_values(&self, parameters: &Parameters) {
        let Some(settings) = user_default() else {
            return;
        };
        for (index, parameter) in PARAMETERS
            .iter()
            .enumerate()
            .filter(|(_, parameter)| parameter.in_presets())
        {
            parameters.set_plain(index, settings.value(parameter));
        }
    }

    fn processor(
        &self,
        setup: &Setup,
        parameters: &Parameters,
    ) -> Result<SaturatorProcessor, PluginError> {
        let ramp = |value: f32| Smoothed::new(value, RAMP_SECONDS, setup.sample_rate);
        Ok(SaturatorProcessor {
            sample_rate: setup.sample_rate,
            drive: ramp(units::db_to_gain(parameters.value(DRIVE)) as f32),
            coefficient: ramp(cutoff_coefficient(
                parameters.value(TONE),
                setup.sample_rate,
            )),
            mix: ramp((parameters.value(MIX) / 100.0) as f32),
            output: ramp(units::db_to_gain(parameters.value(OUTPUT)) as f32),
            low_pass: vec![0.0; setup.layout.channels()],
        })
    }

    /// The low-pass's last output dying away: it falls by a factor of e every `sample_rate / (2π · tone)` samples, and
    /// counts as silent 120 dB down.
    fn tail(&self, setup: &Setup, parameters: &Parameters) -> Tail {
        let per_sample = std::f64::consts::TAU * parameters.value(TONE) / setup.sample_rate;
        Tail::Samples((-SILENT.ln() / per_sample).ceil() as u32)
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        Some(Box::new(editor::editor()))
    }
}

/// The user's default, if they saved one; a missing or unreadable file gives none.
fn user_default() -> Option<Settings> {
    let text = fs::read_to_string(default_path().ok()?).ok()?;
    Some(Settings::from_text(&text))
}

/// Keeps `settings` as the user's default, for every instance made from now on. It does file I/O: call it on the main
/// thread, as the editor does.
///
/// # Errors
///
/// An `Err` when the environment does not name the user's application data, or the folder or the file cannot be
/// written.
pub fn save_default(settings: &Settings) -> io::Result<()> {
    let path = default_path()?;
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(path, settings.to_text())
}

/// Where the user's default is kept: the plugin's folder among the user's application data.
fn default_path() -> io::Result<PathBuf> {
    support_folder::path(Saturator::NAME, DEFAULT_FILE)
}

/// How much of the way to its input a one-pole low-pass at `hertz` goes each sample.
fn cutoff_coefficient(hertz: f64, sample_rate: f64) -> f32 {
    (1.0 - (-std::f64::consts::TAU * hertz / sample_rate).exp()) as f32
}

/// The saturation, its low-pass and the blend with the input, each setting ramped to its new value. It allocates
/// nothing as it processes.
pub struct SaturatorProcessor {
    sample_rate: f64,
    drive: Smoothed,
    /// The low-pass's coefficient, from the tone.
    coefficient: Smoothed,
    /// The mix as a fraction.
    mix: Smoothed,
    output: Smoothed,
    /// What the low-pass gave last, for each channel.
    low_pass: Vec<f32>,
}

impl Processor for SaturatorProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        self.drive
            .set_target(units::db_to_gain(block.value(DRIVE)) as f32);
        self.coefficient
            .set_target(cutoff_coefficient(block.value(TONE), self.sample_rate));
        self.mix.set_target((block.value(MIX) / 100.0) as f32);
        self.output
            .set_target(units::db_to_gain(block.value(OUTPUT)) as f32);
        let frames = block.frames();
        let channels = block.channels();
        for frame in 0..frames {
            let drive = self.drive.advance();
            let coefficient = self.coefficient.advance();
            let mix = self.mix.advance();
            let output = self.output.advance();
            for (low_pass, channel) in self.low_pass.iter_mut().zip(channels.iter_mut()) {
                let dry = channel[frame];
                *low_pass += coefficient * ((dry * drive).tanh() - *low_pass);
                channel[frame] = (dry + mix * (*low_pass - dry)) * output;
                // The low-pass would give NaN for ever after one in the input.
                if low_pass.is_nan() {
                    *low_pass = 0.0;
                }
            }
        }
    }

    fn reset(&mut self) {
        self.low_pass.fill(0.0);
    }
}

impl Vst3Plugin for Saturator {
    const CLASS_ID: [u32; 4] = [0x5046_5052, 0x4553_0001, 0xB4C8_2E76, 0x7A13_9D05];
    const SUBCATEGORIES: &'static str = "Fx|Distortion";
}

impl ClapPlugin for Saturator {
    const ID: &'static str = "dev.plugframe.example.presets";
    const DESCRIPTION: &'static str = "A saturator with presets of every kind";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::DISTORTION];
}

plugframe_vst3::export!(Saturator);
plugframe_clap::export!(Saturator);
plugframe_glue::export!(Saturator);
