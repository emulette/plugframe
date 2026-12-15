//! The track a host has an instance on, as the host tells it.

/// The track a host has the instance on, as far as the host tells it: what a format does not tell, or a host leaves
/// out, is `None`, or `TrackKind::Plain`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Track {
    /// The track's name: from VST3, CLAP, AU and AAX hosts.
    pub name: Option<String>,
    /// The track's colour as red, green, blue and alpha, from 0 to 255: from VST3 and CLAP hosts.
    pub color: Option<[u8; 4]>,
    /// What the track is to the mix: from CLAP hosts.
    pub kind: TrackKind,
}

/// What a track is to the mix.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TrackKind {
    /// A track of its own, or one the host does not say more of.
    #[default]
    Plain,
    /// A return track, which other tracks send to: a plugin may start fully wet there.
    Return,
    /// A bus, which other tracks are routed to.
    Bus,
    /// The master track.
    Master,
}
