//! The host an instance runs in, as its format tells it.

/// The host an instance runs in, as far as its format tells it, its own text as it gives it; what it does not tell is
/// `None`. plugframe does not read the text: a plugin that treats hosts apart matches what each gives.
///
/// - VST3: the host application's name, and no version: "Cubase", "REAPER".
/// - CLAP: the host's name and version: "Bitwig Studio" and "6.1.10".
/// - AU: the host's bundle identifier as its name, and its version as numbers joined by dots, where the host tells
///   them, as Logic does ("com.apple.logic.pro" and "13.0.1") and not every host does.
/// - AAX: the host's name with its version in it, and no version apart: "Pro Tools Ultimate 26.4.0.175".
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Host {
    /// The host's name, or what stands for it.
    pub name: Option<String>,
    /// The host's version, where the format tells it apart from the name.
    pub version: Option<String>,
    /// The language the host shows itself in, as a BCP 47 tag, as `ko-KR`: from Pro Tools 2024.3 on. The other formats
    /// tell none, and a plugin asks the system.
    pub language: Option<String>,
    /// The octave number the host writes middle C with, MIDI key 60: 3 for C3, 4 for C4, for a plugin's own texts
    /// (`text::note_with_octave`). From CLAP hosts with the draft extension `octave-number`.
    pub middle_c_octave: Option<i8>,
}
