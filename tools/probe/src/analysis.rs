//! The gain's analysis: the peak of each clip analysed, the last of which its editor shows.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use plugframe::Analysis;

/// The peak of the last clip analysed, in dBFS, shared with the editor; NaN before one was.
pub struct LastPeak(AtomicU64);

impl Default for LastPeak {
    fn default() -> Self {
        Self(AtomicU64::new(f64::NAN.to_bits()))
    }
}

impl LastPeak {
    pub fn db(&self) -> Option<f64> {
        let db = f64::from_bits(self.0.load(Ordering::Relaxed));
        (!db.is_nan()).then_some(db)
    }

    fn set(&self, db: f64) {
        self.0.store(db.to_bits(), Ordering::Relaxed);
    }
}

/// Measures each clip's peak, and keeps the last.
pub struct ClipPeak {
    last: Arc<LastPeak>,
    /// The clip's peak so far, as a sample's magnitude.
    peak: f32,
}

impl ClipPeak {
    pub fn new(last: Arc<LastPeak>) -> Self {
        Self { last, peak: 0.0 }
    }
}

impl Analysis for ClipPeak {
    fn begin_clip(&mut self, _sample_rate: f64, _channels: usize) -> bool {
        self.peak = 0.0;
        true
    }

    fn add(&mut self, channels: &[&[f32]]) {
        for channel in channels {
            for sample in channel.iter() {
                self.peak = self.peak.max(sample.abs());
            }
        }
    }

    fn end_clip(&mut self) {
        self.last.set(20.0 * f64::from(self.peak).log10());
    }
}
