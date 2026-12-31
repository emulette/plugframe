//! A level meter: the audio passes through unchanged while the processor measures each block's peak and hands it to a
//! worker thread, which keeps the level, falling off between peaks, and the highest peak since it was cleared, for the
//! editor to show. The highest peak is a measurement: a project's state keeps it, a preset's does not, and Pro Tools'
//! Compare ignores it.

mod editor;
mod levels;

use std::sync::Arc;
use std::time::Duration;

use plugframe::ring::{self, QueueWriter};
use plugframe::{
    Block, Editor, Param, Parameter, Parameters, Plugin, PluginError, Processor, Range, Setup,
    StateKind, Worker,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_vst3::Vst3Plugin;

pub use levels::Levels;
use levels::Reading;

/// The parameters, in the order hosts list them.
const PARAMETERS: [Parameter; 1] = [Parameter::new(
    "falloff",
    "Fall-off",
    Range::Linear {
        min: 5.0,
        max: 60.0,
    },
    20.0,
)
.with_unit("dB/s")
.with_decimals(0)];

/// How fast the level falls after a peak, in dB a second.
pub const FALLOFF: Param<f64> = Param::new(&PARAMETERS, 0);

/// How often the worker looks for readings while it is taking them.
const BUSY: Duration = Duration::from_millis(1);
/// How often the worker looks for readings while there are none.
const IDLE: Duration = Duration::from_millis(5);
/// How many readings the queue holds: far more than the blocks a host plays while the worker waits.
const QUEUE_READINGS: usize = 1_024;

/// The meter. The levels are shared with the worker, which writes them, and with the editor, which shows them.
pub struct Meter {
    levels: Arc<Levels>,
}

impl Meter {
    /// The level and the highest peak the worker keeps.
    pub fn levels(&self) -> &Levels {
        &self.levels
    }
}

impl Plugin for Meter {
    const NAME: &'static str = "plugframe Meter";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;

    type Processor = MeterProcessor;

    fn new() -> Self {
        Meter {
            levels: Arc::default(),
        }
    }

    /// Makes the queue and the worker that empties it, on the main thread, where allocating and starting a thread are
    /// allowed.
    fn processor(
        &self,
        setup: &Setup,
        _parameters: &Parameters,
    ) -> Result<MeterProcessor, PluginError> {
        let (readings, mut taken) = ring::queue::<Reading>(QUEUE_READINGS);
        let levels = Arc::clone(&self.levels);
        let worker = Worker::spawn("plugframe meter", BUSY, IDLE, move || {
            let mut busy = false;
            while let Some(reading) = taken.pop() {
                levels.take(reading);
                busy = true;
            }
            busy
        })?;
        Ok(MeterProcessor {
            readings,
            seconds_per_frame: (1.0 / setup.sample_rate) as f32,
            _worker: worker,
        })
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        Some(Box::new(editor::editor(Arc::clone(&self.levels))))
    }

    /// The highest peak, which a project keeps, and a duplicate: a preset is what makes the sound, and a peak does not.
    fn save(&self, kind: StateKind) -> Vec<u8> {
        if kind == StateKind::Preset {
            Vec::new()
        } else {
            self.levels.highest().to_le_bytes().to_vec()
        }
    }

    /// Takes back the highest peak a project or a duplicate saved; a preset holds none, and leaves the peak as it is.
    fn restore(&self, bytes: &[u8], kind: StateKind) -> Result<(), PluginError> {
        if kind != StateKind::Preset {
            let peak: [u8; 4] = bytes
                .try_into()
                .map_err(|_| "the saved highest peak is not four bytes")?;
            let peak = f32::from_le_bytes(peak);
            // No peak is higher than NaN, so it would stay.
            if peak.is_nan() {
                return Err("the saved highest peak is not a number".into());
            }
            self.levels.set_highest(peak);
        }
        Ok(())
    }

    /// Whether restoring would leave the settings as they are. What the plugin saves is a measurement and no setting,
    /// so any state matches; the fall-off is a parameter, which plugframe compares itself.
    fn state_matches(&self, _saved: &[u8], _kind: StateKind) -> bool {
        true
    }
}

/// The measuring on the audio thread. It owns the worker, whose thread stops as the processor is dropped.
pub struct MeterProcessor {
    readings: QueueWriter<Reading>,
    seconds_per_frame: f32,
    _worker: Worker,
}

impl Processor for MeterProcessor {
    /// Leaves the audio as it is, and hands the block's reading to the worker. It allocates and waits for nothing.
    fn process(&mut self, block: &mut Block<'_, '_>) {
        let seconds = block.frames() as f32 * self.seconds_per_frame;
        let falloff = block.value(FALLOFF) as f32;
        let peak = block
            .channels()
            .iter()
            .flat_map(|channel| channel.iter())
            // The level would never fall from an infinite peak.
            .filter(|sample| sample.is_finite())
            .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
        // A full queue drops the reading: the meter misses a block rather than make the audio wait.
        self.readings.push(Reading {
            peak,
            seconds,
            falloff,
        });
    }

    /// A meter holds nothing of the audio: the level is the worker's, and falls by itself.
    fn reset(&mut self) {}
}

impl Vst3Plugin for Meter {
    const CLASS_ID: [u32; 4] = [0x5046_4D54, 0x5245_0001, 0x2B7D_91C3, 0x64E0_A58F];
    const SUBCATEGORIES: &'static str = "Fx|Analyzer";
}

impl ClapPlugin for Meter {
    const ID: &'static str = "dev.plugframe.example.meter";
    const DESCRIPTION: &'static str = "A level meter";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::ANALYZER];
}

plugframe_vst3::export!(Meter);
plugframe_clap::export!(Meter);
plugframe_glue::export!(Meter);
