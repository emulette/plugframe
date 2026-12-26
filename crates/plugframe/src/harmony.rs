//! Scales and chords as hosts give them, of their chord track or their key signatures: a root and the notes above it.

/// The bits of the twelve notes of an octave.
const TWELVE: u16 = 0x0FFF;

/// The bit of the MIDI key `key` among the notes counted up from `root`.
const fn bit(key: u8, root: u8) -> u16 {
    1 << ((key % 12 + 12 - root) % 12)
}

/// A scale: its root and which of the twelve notes from it up are in it. Its notes are 0xAB5 for a major scale:
///
/// ```
/// use plugframe::Scale;
///
/// const D_MAJOR: Scale = Scale::new(2, 0xAB5);
/// assert!(D_MAJOR.contains(61), "C sharp");
/// assert!(!D_MAJOR.contains(60), "C");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Scale {
    root: u8,
    notes: u16,
}

impl Scale {
    /// The scale of the root `root`, C 0 and a note past 11 the one of its name below, of the notes `notes`, a bit for
    /// each semitone above the root that is in it, the root's the lowest; bits past the twelfth are none of it.
    pub const fn new(root: u8, notes: u16) -> Self {
        Self {
            root: root % 12,
            notes: notes & TWELVE,
        }
    }

    /// Its root, 0 to 11, C 0.
    pub const fn root(&self) -> u8 {
        self.root
    }

    /// Its notes: a bit for each semitone above the root that is in the scale, the root's the lowest, as 0xAB5 for a
    /// major scale.
    pub const fn notes(&self) -> u16 {
        self.notes
    }

    /// Whether the MIDI key `key` is one of its notes, in any octave.
    pub const fn contains(&self, key: u8) -> bool {
        self.notes & bit(key, self.root) != 0
    }
}

/// A chord: its root, its lowest note, and which of the twelve notes from its root up are in it. One without notes is a
/// host's "no chord".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chord {
    root: u8,
    bass: u8,
    notes: u16,
}

impl Chord {
    /// The chord of the root `root` over the lowest note `bass`, C 0 and a note past 11 the one of its name below, of
    /// the notes `notes`, a bit for each semitone above the root that is in it, the root's the lowest; bits past the
    /// twelfth are none of it.
    pub const fn new(root: u8, bass: u8, notes: u16) -> Self {
        Self {
            root: root % 12,
            bass: bass % 12,
            notes: notes & TWELVE,
        }
    }

    /// Its root, 0 to 11, C 0.
    pub const fn root(&self) -> u8 {
        self.root
    }

    /// Its lowest note, 0 to 11, C 0: the root's, or another's, as E's of C/E.
    pub const fn bass(&self) -> u8 {
        self.bass
    }

    /// Its notes: a bit for each semitone above the root that is in the chord, the root's the lowest, as 0x91 for a
    /// major triad; 0 for a host's "no chord".
    pub const fn notes(&self) -> u16 {
        self.notes
    }

    /// Whether the MIDI key `key` is one of its notes or its lowest, in any octave; never of no chord.
    pub const fn contains(&self, key: u8) -> bool {
        self.notes != 0 && (self.notes & bit(key, self.root) != 0 || key % 12 == self.bass)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys of an octave from C on `contains` says yes to, those of MIDI's highest octave being the same.
    fn keys(contains: impl Fn(u8) -> bool) -> Vec<u8> {
        for key in 12..128 {
            assert_eq!(contains(key), contains(key % 12), "{key}");
        }
        (0..12).filter(|&key| contains(key)).collect()
    }

    #[test]
    fn a_scale_has_the_keys_of_its_notes_from_its_root() {
        for (root, notes, expected) in [
            (0, 0xAB5, &[0, 2, 4, 5, 7, 9, 11][..]),
            (2, 0xAB5, &[1, 2, 4, 6, 7, 9, 11]),
            (11, 0x001, &[11]),
            (0, 0, &[]),
        ] {
            let scale = Scale::new(root, notes);
            assert_eq!(keys(|key| scale.contains(key)), expected, "{scale:?}");
        }
    }

    #[test]
    fn a_chord_has_its_notes_and_its_bass_unless_it_is_none() {
        for (root, bass, notes, expected) in [
            (0, 0, 0x91, &[0, 4, 7][..]),
            (9, 9, 0x89, &[0, 4, 9]),
            (0, 2, 0x91, &[0, 2, 4, 7]),
            (0, 2, 0, &[]),
        ] {
            let chord = Chord::new(root, bass, notes);
            assert_eq!(keys(|key| chord.contains(key)), expected, "{chord:?}");
        }
    }

    #[test]
    fn a_root_past_an_octave_and_bits_past_twelve_are_taken_within_them() {
        assert_eq!(Scale::new(62, 0x5AB5), Scale::new(2, 0xAB5));
        assert_eq!(Chord::new(255, 127, 0xF091), Chord::new(3, 7, 0x91));
    }
}
