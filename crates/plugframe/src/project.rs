//! The project a host has an instance in, as the host tells it.

/// The project a host has the instance in, as far as the host tells it: what a format does not tell, or a host leaves
/// out, is `None`, or empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Project {
    /// The project's file, as the host writes it: from Pro Tools, as a session opens or is saved under another name.
    pub path: Option<String>,
    /// Where in the project the instance is, from the project itself down to the instance: from CLAP hosts with the
    /// draft extension `project-location`.
    pub location: Vec<ProjectElement>,
}

/// A part of a project the instance is in, or the project or the instance itself, as the host tells it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ProjectElement {
    /// What it is.
    pub kind: ProjectElementKind,
    /// Its place in the one above it.
    pub index: Option<u32>,
    /// The host's identifier of it, not for the user to read.
    pub id: Option<String>,
    /// Its name.
    pub name: Option<String>,
    /// Its colour as red, green, blue and alpha, from 0 to 255.
    pub color: Option<[u8; 4]>,
    /// What a track holds; `None` for anything else.
    pub track: Option<ProjectTrackKind>,
}

impl ProjectElement {
    /// One of `kind` of which nothing more is told.
    pub const fn new(kind: ProjectElementKind) -> Self {
        Self {
            kind,
            index: None,
            id: None,
            name: None,
            color: None,
            track: None,
        }
    }
}

/// What a part of a project is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ProjectElementKind {
    /// The project itself.
    Project,
    /// A group of tracks, which may hold groups, tracks and devices of its own.
    TrackGroup,
    /// A track.
    Track,
    /// A device, as a plugin is: the instance itself, or one that holds it.
    Device,
    /// A chain of devices within a device.
    DeviceChain,
}

/// What a track of a project holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ProjectTrackKind {
    /// Notes, for an instrument.
    Instrument,
    /// Audio.
    Audio,
    /// Notes and audio.
    Hybrid,
    /// What other tracks send to it.
    Return,
    /// The sum of the project's tracks, or of a group's.
    Master,
}
