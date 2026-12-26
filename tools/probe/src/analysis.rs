//! The gain's analysis: the peak of each clip analysed, the last of which its editor shows; as a run ends, the gain
//! that would bring the last clip's peak to -6 dBFS, set through the instance's context outside the editor where the
//! host gave one, as a plugin hands an analysis's results to its parameters.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use plugframe::{Analysis, EditorContext, Layout, units};

use crate::GAIN;

/// The level a run's last clip is brought to, in dBFS.
const TARGET_DB: f64 = -6.0;

thread_local! {
    /// Each instance's context outside the editor, by its id, on the main thread the host gave them on.
    static CONTEXTS: RefCell<HashMap<u64, EditorContext>> = RefCell::new(HashMap::new());
}

/// Keeps the context of the instance `id`.
pub fn keep_context(id: u64, context: EditorContext) {
    CONTEXTS.with(|contexts| contexts.borrow_mut().insert(id, context));
}

/// Lets go of the context of the instance `id`, as it is dropped on this thread.
pub fn drop_context(id: u64) {
    let _ = CONTEXTS.try_with(|contexts| contexts.borrow_mut().remove(&id));
}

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
    /// The instance's id, by which its context is kept.
    instance: u64,
    /// The clip's peak so far, as a sample's magnitude.
    peak: f32,
}

impl ClipPeak {
    pub fn new(last: Arc<LastPeak>, instance: u64) -> Self {
        Self {
            last,
            instance,
            peak: 0.0,
        }
    }
}

impl Analysis for ClipPeak {
    fn set_preview(&mut self, previewing: bool) {
        log::info!("the analysis told of a preview: {previewing}");
    }

    fn begin_clip(&mut self, _sample_rate: f64, layout: Layout) -> bool {
        log::info!("analysis clip begun in {layout:?}");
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
        let db = units::gain_to_db(f64::from(self.peak));
        log::info!("analysis clip ended, peak {db:.1} dBFS");
        self.last.set(db);
    }

    fn end_analysis(&mut self) {
        log::info!("analysis ended, the run rendering next");
    }

    fn end_run(&mut self) {
        log::info!(
            "analysis run ended on thread {:?}",
            std::thread::current().id()
        );
        let Some(peak) = self.last.db() else {
            return;
        };
        CONTEXTS.with(|contexts| {
            if let Some(context) = contexts.borrow().get(&self.instance) {
                context.edit(GAIN, (TARGET_DB - peak).clamp(-24.0, 12.0));
            }
        });
    }
}
