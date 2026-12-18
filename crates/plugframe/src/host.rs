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
}
