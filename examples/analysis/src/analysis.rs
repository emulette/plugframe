//! The clip analysis: each clip's peak, RMS level and length, measured as the host hands the clip over block by block,
//! and the clips of the last run, which the editor reads while the analysis writes them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use plugframe::{Analysis, Layout};

use crate::errors;

/// What was measured of one clip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measurement {
    /// The largest magnitude of any sample, in dBFS; negative infinity for silence.
    pub peak_db: f64,
    /// The root mean square of every sample of every channel, in dBFS; negative infinity for silence.
    pub rms_db: f64,
    /// The clip's length in seconds.
    pub seconds: f64,
}

/// What the analysis found, shared by the analysis, which the host runs off the audio thread, and the editor, which
/// reads it on the host's main thread.
#[derive(Default)]
pub struct Results {
    /// Whether the host made this instance as its analysis AudioSuite plugin.
    analysing: AtomicBool,
    /// The clips of the last run, in the order the host gave them, each once it ended.
    clips: Mutex<Vec<Measurement>>,
}

impl Results {
    /// Whether the host made this instance as its analysis AudioSuite plugin.
    pub fn analysing(&self) -> bool {
        self.analysing.load(Ordering::Relaxed)
    }

    /// The clips of the last run, in the order the host gave them; none before a run.
    pub fn clips(&self) -> Vec<Measurement> {
        self.clips.lock().expect(errors::RESULTS_LOCK).clone()
    }

    /// Notes whether the host made this instance as its analysis AudioSuite plugin.
    pub(crate) fn set_analysing(&self, analysing: bool) {
        self.analysing.store(analysing, Ordering::Relaxed);
    }

    /// Forgets the last run's clips.
    fn start_run(&self) {
        self.clips.lock().expect(errors::RESULTS_LOCK).clear();
    }

    /// Adds a clip to the run.
    fn keep(&self, clip: Measurement) {
        self.clips.lock().expect(errors::RESULTS_LOCK).push(clip);
    }
}

/// The sums over a clip's samples so far.
#[derive(Default)]
struct Tally {
    sample_rate: f64,
    channels: usize,
    /// The samples counted, over every channel.
    samples: u64,
    /// The largest sample magnitude.
    peak: f32,
    /// The sum of the samples' squares.
    squares: f64,
}

impl Tally {
    /// Counts the clip's next frames, one slice per channel.
    fn add(&mut self, channels: &[&[f32]]) {
        for channel in channels {
            self.samples += channel.len() as u64;
            for &sample in channel.iter() {
                self.peak = self.peak.max(sample.abs());
                self.squares += f64::from(sample) * f64::from(sample);
            }
        }
    }

    /// What the clip counted so far measures.
    fn measurement(&self) -> Measurement {
        Measurement {
            peak_db: db(f64::from(self.peak)),
            rms_db: db((self.squares / self.samples as f64).sqrt()),
            seconds: self.samples as f64 / (self.channels as f64 * self.sample_rate),
        }
    }
}

/// `level`, a fraction of full scale, in dBFS.
fn db(level: f64) -> f64 {
    20.0 * level.log10()
}

/// Measures each clip of a run, and gives each to the results as it ends.
pub struct ClipMeasure {
    results: Arc<Results>,
    /// The clip being measured.
    tally: Tally,
}

impl ClipMeasure {
    /// An analysis that keeps its clips in `results`.
    pub fn new(results: Arc<Results>) -> Self {
        Self {
            results,
            tally: Tally::default(),
        }
    }
}

impl Analysis for ClipMeasure {
    fn begin_run(&mut self) {
        self.results.start_run();
    }

    fn begin_clip(&mut self, sample_rate: f64, layout: Layout) -> bool {
        self.tally = Tally {
            sample_rate,
            channels: layout.channels(),
            ..Tally::default()
        };
        true
    }

    fn add(&mut self, channels: &[&[f32]]) {
        self.tally.add(channels);
    }

    fn end_clip(&mut self) {
        self.results.keep(self.tally.measurement());
    }
}
