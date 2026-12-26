//! The bands of a plugin's equalizer, as a control surface's lamps show them.

/// A band of an equalizer: what it is and whether it is in, as `Plugin::equalizer_band` gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EqualizerBand {
    kind: BandKind,
    state: BandState,
}

impl EqualizerBand {
    /// A band of `kind`, which is on.
    pub const fn new(kind: BandKind) -> Self {
        Self {
            kind,
            state: BandState::On,
        }
    }

    /// The band, in `state`.
    #[must_use]
    pub const fn with_state(self, state: BandState) -> Self {
        Self { state, ..self }
    }

    /// What it does to the sound around its frequency.
    pub const fn kind(&self) -> BandKind {
        self.kind
    }

    /// Whether it is in.
    pub const fn state(&self) -> BandState {
        self.state
    }
}

/// What a band of an equalizer does to the sound around its frequency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BandKind {
    /// Cuts what lies below it.
    HighPass,
    /// Raises or lowers what lies below it.
    LowShelf,
    /// Raises or lowers what lies around it.
    Bell,
    /// Raises or lowers what lies above it.
    HighShelf,
    /// Cuts what lies above it.
    LowPass,
    /// Cuts a narrow range out.
    Notch,
}

/// Whether a band of an equalizer is in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BandState {
    /// It shapes the sound.
    #[default]
    On,
    /// It has its place among the bands and changes nothing, as while its own switch or the equalizer's has it off.
    Bypassed,
    /// The sound does not go through it at all, as a band the user has not added, or has taken away.
    Removed,
}
