//! The track a host has an instance on, as the host tells it.

/// The track a host has the instance on, as far as the host tells it: what a format does not tell, or a host leaves
/// out, is `None`, or `TrackKind::Plain`. Two are equal, and hash alike, only where all they tell is: the same track
/// moved to another place in the host's order is another `Track`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Track {
    /// The track's name: from VST3, CLAP, AU and AAX hosts.
    pub name: Option<String>,
    /// The track's colour as red, green, blue and alpha, from 0 to 255: from VST3 and CLAP hosts.
    pub color: Option<[u8; 4]>,
    /// What the track is to the mix: from CLAP hosts.
    pub kind: TrackKind,
    /// The host's identifier of the track, as its text: from VST3 hosts. Hosts keep it as a project is saved and opened
    /// again, and give a duplicate of the track another, so that it tells apart tracks of the same name.
    pub uid: Option<String>,
    /// The track's place among the host's tracks of its kind (`index_namespace`), from 1: from VST3 hosts. A host that
    /// gives 0 or less, as Cubase does at first as it opens a project, gives none.
    pub index: Option<u32>,
    /// The kind of tracks `index` counts, as the host names it, "Channel" or "Input" in Cubase: from VST3 hosts.
    pub index_namespace: Option<String>,
    /// Where on the track the instance is: from VST3 hosts.
    pub slot: Option<TrackSlot>,
    /// The set of instances the host runs as one, a channel each, as Pro Tools' multi-mono: the same number for each
    /// instance of it, and for no other instance while they live. It is not one a session keeps: Pro Tools gives
    /// another after the plugin moves or the session opens again. From AAX hosts.
    pub instance_group: Option<u64>,
    /// The name the host gave this instance, by which the user tells several of the plugin apart, as a chain's: from AU
    /// hosts that name their units.
    pub instance_name: Option<String>,
}

/// Where on its track an instance is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TrackSlot {
    /// An insert before the track's fader.
    PreFader,
    /// An insert after the track's fader.
    PostFader,
    /// The track's panner.
    Panner,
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
