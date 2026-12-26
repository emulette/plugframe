//! How a note is to be played, as MIDI 2.0 tags it: a violin's sustained or plucked, a drum's stroke of the left hand.
//!
//! The tags are those of the MIDI Association's profile "Note On Selection of Orchestral Articulation" (M2-123-UM),
//! which gives each note an [`Articulation`] of its own (`Note::articulation`): a class of sounds, a kind within it and
//! one of several variations of that kind, and which stroke and which string play it. The profile's document, which the
//! MIDI Association offers on its site, lists the kinds of each class by their numbers; a plugin's manual says which of
//! them its sounds are. A note off says in the same way how its note ends.
//!
//! A note takes no articulation from the note before it, and one without is played as the plugin chooses. A plugin
//! lists what it has as [`Articulations`], which VST3 hosts ask for (`Plugin::articulations`) and whose
//! [`nearest`](Articulations::nearest) gives what to play in place of what it has not.
//!
//! ```
//! use plugframe::articulation::{Articulation, ArticulationClass, Articulations};
//!
//! // Two sustained sounds and a short one.
//! let sounds = Articulations::new()
//!     .with(ArticulationClass::Core, 0, 2)
//!     .with(ArticulationClass::Short, 0, 1);
//! // A trill is played sustained, and the short sound's fifth variation as its only one.
//! let trill = Articulation::new(ArticulationClass::Trill, 3);
//! assert_eq!(sounds.nearest(trill), Articulation::new(ArticulationClass::Core, 0));
//! let short = Articulation::new(ArticulationClass::Short, 0);
//! assert_eq!(sounds.nearest(short.with_variation(4)), short);
//! ```

/// How many classes the tags number, the two reserved ones among them, and how many kinds each has.
const CLASSES: usize = 16;
const KINDS: usize = 16;
/// The most the four bits of a kind and of a variation hold.
const MOST: u8 = 15;
/// The number of the first class that is a library's own, and how many there are.
const FIRST_OWN: u8 = 10;
const OWN_CLASSES: u8 = 6;
/// The most the three bits of a string hold.
const MOST_STRING: u8 = 7;

/// `value`, or `most` where it is more.
const fn at_most(value: u8, most: u8) -> u8 {
    if value > most { most } else { value }
}

/// Which group of sounds an articulation is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ArticulationClass {
    /// The instrument's main sounds, sustained or struck.
    Core,
    /// Short notes.
    Short,
    /// One note repeated or rolled.
    Repeat,
    /// Two notes in turn.
    Trill,
    /// Other colours of a sustained note.
    Color,
    /// A note whose pitch or loudness moves as it sounds.
    Gesture,
    /// Several notes for one key: scales, runs and arpeggios.
    Run,
    /// Effects and noises.
    Effect,
    /// One of the six classes left to each library, 0 to 5; a larger number is 5.
    Own(u8),
}

impl ArticulationClass {
    /// Its number among the classes, 0 to 15, in the order the tags number them.
    pub(crate) const fn number(self) -> u8 {
        match self {
            Self::Core => 0,
            Self::Short => 1,
            Self::Repeat => 2,
            Self::Trill => 3,
            Self::Color => 4,
            Self::Gesture => 5,
            Self::Run => 6,
            Self::Effect => 7,
            Self::Own(own) => FIRST_OWN + at_most(own, OWN_CLASSES - 1),
        }
    }

    /// The class numbered `number`; `None` for the two reserved ones and past the last.
    pub(crate) const fn of_number(number: u8) -> Option<Self> {
        Some(match number {
            0 => Self::Core,
            1 => Self::Short,
            2 => Self::Repeat,
            3 => Self::Trill,
            4 => Self::Color,
            5 => Self::Gesture,
            6 => Self::Run,
            7 => Self::Effect,
            FIRST_OWN..=MOST => Self::Own(number - FIRST_OWN),
            _ => return None,
        })
    }
}

/// Which way a bow or a pick moves, or which hand strikes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stroke {
    /// Down, or the right hand.
    Down,
    /// Up, or the left hand.
    Up,
}

/// How a note is to be played, or, of a note off, how it ends (`Note::articulation`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Articulation {
    class: ArticulationClass,
    kind: u8,
    variation: u8,
    stroke: Option<Stroke>,
    /// 0 for none named.
    string: u8,
    restarts: bool,
}

impl Articulation {
    /// The kind `kind` of `class`, 0 to 15, a larger number being 15: its first variation, the stroke and the string
    /// left to the plugin. Kind 0 is the class's plainest.
    pub const fn new(class: ArticulationClass, kind: u8) -> Self {
        let class = match class {
            ArticulationClass::Own(own) => ArticulationClass::Own(at_most(own, OWN_CLASSES - 1)),
            class => class,
        };
        Self {
            class,
            kind: at_most(kind, MOST),
            variation: 0,
            stroke: None,
            string: 0,
            restarts: false,
        }
    }

    /// The variation `variation` of the kind, 0 to 15, a larger number being 15: one of several sounds of it.
    pub const fn with_variation(mut self, variation: u8) -> Self {
        self.variation = at_most(variation, MOST);
        self
    }

    /// Played with `stroke`. A note off says none.
    pub const fn with_stroke(mut self, stroke: Stroke) -> Self {
        self.stroke = Some(stroke);
        self
    }

    /// Played on the string `string`: 1, the highest-pitched, to 6, and 7, as any larger number, for another one; 0
    /// leaves it to the plugin.
    pub const fn on_string(mut self, string: u8) -> Self {
        self.string = at_most(string, MOST_STRING);
        self
    }

    /// Starting the plugin's round robin over, its turn through recordings of one sound. A note off says none.
    pub const fn restarting_round_robin(mut self) -> Self {
        self.restarts = true;
        self
    }

    /// The class of sounds.
    pub const fn class(self) -> ArticulationClass {
        self.class
    }

    /// The kind within the class, 0 to 15.
    pub const fn kind(self) -> u8 {
        self.kind
    }

    /// The variation of the kind, 0 to 15.
    pub const fn variation(self) -> u8 {
        self.variation
    }

    /// The stroke; `None` where it is the plugin's choice.
    pub const fn stroke(self) -> Option<Stroke> {
        self.stroke
    }

    /// The string, 1 to 7, as `on_string` numbers them; `None` where it is the plugin's choice.
    pub const fn string(self) -> Option<u8> {
        if self.string == 0 {
            None
        } else {
            Some(self.string)
        }
    }

    /// Whether the plugin's round robin starts over with the note.
    pub const fn restarts_round_robin(self) -> bool {
        self.restarts
    }

    /// The articulation of `class` that a note on's 16 bits of data say; `None` for a reserved stroke.
    pub(crate) const fn from_bits(class: ArticulationClass, bits: u16) -> Option<Self> {
        let [high, low] = bits.to_be_bytes();
        let mut articulation = Self::new(class, high >> 4)
            .with_variation(high & 0x0F)
            .on_string(low & 0x07);
        articulation.stroke = match low >> 6 {
            0 => None,
            1 => Some(Stroke::Down),
            2 => Some(Stroke::Up),
            _ => return None,
        };
        articulation.restarts = low & 0x08 != 0;
        Some(articulation)
    }

    /// The 16 bits of data a note on says the articulation by, beside its class: from the highest the kind and the
    /// variation, 4 bits each, the stroke, 2, 2 reserved, the round robin's 1, and the string, 3.
    pub(crate) const fn bits(self) -> u16 {
        let stroke = match self.stroke {
            None => 0,
            Some(Stroke::Down) => 1,
            Some(Stroke::Up) => 2,
        };
        u16::from_be_bytes([
            self.kind << 4 | self.variation,
            stroke << 6 | (self.restarts as u8) << 3 | self.string,
        ])
    }
}

/// The articulations a plugin has: how many variations of each kind (`Plugin::articulations`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Articulations {
    /// The variations of each kind, by its class's number.
    variations: [[u8; KINDS]; CLASSES],
}

impl Articulations {
    /// None.
    pub const fn new() -> Self {
        Self {
            variations: [[0; KINDS]; CLASSES],
        }
    }

    /// These, with `variations` variations of the kind `kind` of `class`, at most 16, a larger number being 16, in
    /// place of those it had; 0 for none. A kind past 15 is 15.
    pub const fn with(mut self, class: ArticulationClass, kind: u8, variations: u8) -> Self {
        self.variations[class.number() as usize][at_most(kind, MOST) as usize] =
            at_most(variations, MOST + 1);
        self
    }

    /// How many variations there are of the kind `kind` of `class`: 0 for a kind there is none of.
    pub fn variations(&self, class: ArticulationClass, kind: u8) -> u8 {
        self.variations[usize::from(class.number())]
            .get(usize::from(kind))
            .copied()
            .unwrap_or_default()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.variations.as_flattened().iter().all(|&each| each == 0)
    }

    /// What to play for `articulation`, by the profile's rule: itself, where it is among these; the kind's first
    /// variation for a variation that is not; kind 0 of its class for a kind that is not; and kind 0 of
    /// `ArticulationClass::Core` where the class has none, whether or not that is among these, as every plugin gives it
    /// some sound. The stroke, the string and the round robin stay as they are.
    pub fn nearest(&self, articulation: Articulation) -> Articulation {
        let has = |class, kind| self.variations(class, kind) > 0;
        let class = articulation.class;
        let of = |class, kind| Articulation {
            class,
            kind,
            variation: 0,
            ..articulation
        };
        if articulation.variation < self.variations(class, articulation.kind) {
            articulation
        } else if has(class, articulation.kind) {
            of(class, articulation.kind)
        } else if has(class, 0) {
            of(class, 0)
        } else {
            of(ArticulationClass::Core, 0)
        }
    }

    /// The variations of each kind, a row for each class by its number, the two reserved ones among them.
    pub(crate) fn rows(&self) -> [[u8; KINDS]; CLASSES] {
        self.variations
    }
}

impl Default for Articulations {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::ArticulationClass::{Core, Effect, Own, Short, Trill};
    use super::*;

    #[test]
    fn an_articulation_is_the_same_both_ways() {
        let cases = [
            (0x0000, Articulation::new(Core, 0)),
            (0xF000, Articulation::new(Short, 15)),
            (0x0F00, Articulation::new(Trill, 0).with_variation(15)),
            (
                0x0040,
                Articulation::new(Effect, 0).with_stroke(Stroke::Down),
            ),
            (0x0080, Articulation::new(Core, 0).with_stroke(Stroke::Up)),
            (0x0008, Articulation::new(Core, 0).restarting_round_robin()),
            (0x0007, Articulation::new(Core, 0).on_string(7)),
            (
                0x218B,
                Articulation::new(Own(5), 2)
                    .with_variation(1)
                    .with_stroke(Stroke::Up)
                    .restarting_round_robin()
                    .on_string(3),
            ),
        ];
        for (bits, articulation) in cases {
            assert_eq!(articulation.bits(), bits);
            assert_eq!(
                Articulation::from_bits(articulation.class(), bits),
                Some(articulation)
            );
        }
        // The reserved bits say nothing, and the reserved stroke is none.
        assert_eq!(
            Articulation::from_bits(Core, 0x0030),
            Some(Articulation::new(Core, 0))
        );
        assert_eq!(Articulation::from_bits(Core, 0x00C0), None);
        for number in 0..=u8::MAX {
            let class = ArticulationClass::of_number(number);
            assert_eq!(class.is_none(), matches!(number, 8 | 9 | 16..));
            assert!(class.is_none_or(|class| class.number() == number));
        }
    }

    #[test]
    fn a_number_past_its_field_is_the_most() {
        let most = Articulation::new(Own(9), 200)
            .with_variation(200)
            .on_string(200);
        assert_eq!(
            most,
            Articulation::new(Own(5), 15)
                .with_variation(15)
                .on_string(7)
        );
        assert_eq!(most.string(), Some(7));
        assert_eq!(most.on_string(0).string(), None);
        let sounds = Articulations::new().with(Own(9), 200, 200);
        assert_eq!(sounds.variations(Own(5), 15), 16);
        assert_eq!(sounds.variations(Own(5), 16), 0);
    }

    #[test]
    fn what_a_plugin_has_not_is_played_as_the_nearest_it_has() {
        let sounds = Articulations::new()
            .with(Core, 0, 2)
            .with(Core, 4, 1)
            .with(Short, 0, 1)
            .with(Short, 2, 3)
            .with(Trill, 1, 1);
        let of = |class, kind, variation| {
            Articulation::new(class, kind)
                .with_variation(variation)
                .with_stroke(Stroke::Up)
                .on_string(2)
                .restarting_round_robin()
        };
        for (asked, played) in [
            (of(Short, 2, 2), of(Short, 2, 2)),
            // Another variation of the kind, the class's kind 0, and the core's.
            (of(Short, 2, 3), of(Short, 2, 0)),
            (of(Short, 5, 1), of(Short, 0, 0)),
            (of(Core, 5, 1), of(Core, 0, 0)),
            (of(Trill, 2, 0), of(Core, 0, 0)),
            (of(Effect, 0, 1), of(Core, 0, 0)),
        ] {
            assert_eq!(sounds.nearest(asked), played, "{asked:?}");
        }
        // A plugin without the core's kind 0 is asked for it all the same.
        let none = Articulations::new();
        assert!(none.is_empty() && !sounds.is_empty());
        assert_eq!(none.nearest(of(Core, 0, 1)), of(Core, 0, 0));
    }
}
