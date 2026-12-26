//! What the worker keeps of the measurements: the level, which falls off between peaks, and the highest peak since it
//! was cleared. The editor shows both and a project's state holds the highest peak. Both are in dBFS, shared between
//! threads as the bits of an `f32`.

use std::sync::atomic::{AtomicU32, Ordering};

use plugframe::units;

/// Where the level stops falling, in dBFS: silence, as far as a 16-bit signal goes. A level at rest is a level that
/// does not change, which the editor does not draw again.
const FLOOR_DB: f32 = -96.0;

/// What the processor measured of one block, for the worker to take.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Reading {
    /// The largest absolute sample of the block, as a linear level.
    pub peak: f32,
    /// How long the block is, in seconds.
    pub seconds: f32,
    /// The fall-off setting the block was measured with, in dB a second.
    pub falloff: f32,
}

/// The level and the highest peak at one moment, in dBFS.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Values {
    pub level: f32,
    pub highest: f32,
}

/// A level in dBFS that threads share, held as the bits of an `f32`. A store releases and a load acquires, so that a
/// thread that sees a level sees what the writer stored before it.
struct Db(AtomicU32);

impl Db {
    fn new(db: f32) -> Self {
        Self(AtomicU32::new(db.to_bits()))
    }

    fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Acquire))
    }

    fn set(&self, db: f32) {
        self.0.store(db.to_bits(), Ordering::Release);
    }

    /// Raises the level to `db` if that is higher, whatever another thread sets meanwhile.
    fn raise(&self, db: f32) {
        let _ = self
            .0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |bits| {
                (db > f32::from_bits(bits)).then_some(db.to_bits())
            });
    }
}

/// The level and the highest peak, which the worker writes and the editor and the state read.
pub struct Levels {
    level: Db,
    highest: Db,
}

impl Default for Levels {
    fn default() -> Self {
        Self {
            level: Db::new(FLOOR_DB),
            highest: Db::new(f32::NEG_INFINITY),
        }
    }
}

impl Levels {
    /// The level in dBFS: the peak of the last block, falling at the fall-off setting while the blocks are quieter,
    /// down to silence.
    pub fn level(&self) -> f32 {
        self.level.get()
    }

    /// The highest peak in dBFS since it was cleared; negative infinity until a block had sound.
    pub fn highest(&self) -> f32 {
        self.highest.get()
    }

    /// Starts the highest peak over, as the editor's button does.
    pub fn clear_highest(&self) {
        self.highest.set(f32::NEG_INFINITY);
    }

    /// Both, as the editor shows them.
    pub(crate) fn values(&self) -> Values {
        Values {
            level: self.level(),
            highest: self.highest(),
        }
    }

    /// Sets the highest peak, as a project's state restores it.
    pub(crate) fn set_highest(&self, db: f32) {
        self.highest.set(db);
    }

    /// Takes the worker's next reading: the level falls from where it was by the fall-off over the block, unless the
    /// block's peak is higher, and the highest peak rises to the peak if that is higher. The highest peak is raised
    /// first, so that whoever sees the new level sees the new peak as well.
    pub(crate) fn take(&self, reading: Reading) {
        let peak = units::gain_to_db(f64::from(reading.peak)) as f32;
        self.highest.raise(peak);
        let fallen = self.level.get() - reading.falloff * reading.seconds;
        self.level.set(fallen.max(peak).max(FLOOR_DB));
    }
}
