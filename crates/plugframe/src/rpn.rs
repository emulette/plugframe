//! MIDI 1.0's registered and assignable parameter numbers (RPN and NRPN), each set by the controllers of a channel: 101
//! and 100, or 99 and 98, choose one, then 6 and 38 set it. `RpnReader` joins them for a plugin that takes one, as the
//! range of its pitch bend:
//!
//! ```
//! use plugframe::Message;
//! use plugframe::rpn::RpnReader;
//!
//! struct Synth {
//!     rpn: RpnReader,
//!     bend_range: f32,
//! }
//!
//! impl Synth {
//!     fn take(&mut self, message: Message<'_>) {
//!         if let Some((semitones, cents)) = self.rpn.read(&message).and_then(|rpn| rpn.bend_range()) {
//!             self.bend_range = f32::from(semitones) + f32::from(cents) / 100.0;
//!         }
//!     }
//! }
//!
//! let mut synth = Synth { rpn: RpnReader::new(), bend_range: 2.0 };
//! for (controller, value) in [(101, 0.0), (100, 0.0), (6, 12.0 / 127.0)] {
//!     synth.take(Message::ControlChange { channel: 0, controller, value });
//! }
//! assert_eq!(synth.bend_range, 12.0);
//! ```
//!
//! MIDI 2.0's messages of the same numbers come to a plugin as these controllers.

use crate::event::{Message, seven_bit};

/// The registered number of a channel's pitch bend range: its semitones in the value's coarse half, its cents in the
/// fine one (`Rpn::bend_range`).
pub const PITCH_BEND_RANGE: u16 = 0;
/// The registered number of a channel's fine tuning, in steps of 100/8192 cents: its value less 8192.
pub const FINE_TUNING: u16 = 1;
/// The registered number of a channel's coarse tuning, in semitones: its value's coarse half less 64.
pub const COARSE_TUNING: u16 = 2;
/// The registered number of MPE's configuration message, which sets a zone on its manager channel, 0 or 15, to as many
/// members as the value's coarse half says (`plugframe::mpe`).
pub const MPE_CONFIGURATION: u16 = 6;

/// A registered or assignable parameter number set on a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Rpn {
    /// The channel, 0 to 15.
    pub channel: u8,
    /// Whether the number is an assignable one (NRPN), whose use the plugin gives it, rather than a registered one
    /// (RPN), whose use MIDI's specification gives it.
    pub assignable: bool,
    /// The number, of 14 bits: controller 101's or 99's value over 100's or 98's.
    pub number: u16,
    /// Its value, of 14 bits: controller 6's value over 38's.
    pub value: u16,
}

impl Rpn {
    /// The semitones and cents a channel's pitch bend reaches each way, of a registered `PITCH_BEND_RANGE`; `None` of
    /// another number.
    pub const fn bend_range(&self) -> Option<(u8, u8)> {
        if self.assignable || self.number != PITCH_BEND_RANGE {
            return None;
        }
        Some(((self.value >> 7 & 0x7F) as u8, (self.value & 0x7F) as u8))
    }
}

/// Reads the parameter numbers the host's controllers set, on every channel. Allocates nothing.
#[derive(Debug, Clone, Default)]
pub struct RpnReader {
    channels: [Chosen; 16],
}

impl RpnReader {
    /// A reader that saw no controller yet, as a processor's reset makes it again.
    pub fn new() -> Self {
        Self::default()
    }

    /// The number `message` sets, if it is a controller that sets one. The value's coarse half, controller 6, sets it
    /// with a fine half of 0, as many senders give no fine half; the fine half, controller 38, sets it again, whole.
    /// None is set while none is chosen, or the null number, 127 and 127, nor after Reset All Controllers, 121, until one
    /// is chosen again.
    pub fn read(&mut self, message: &Message<'_>) -> Option<Rpn> {
        let &Message::ControlChange {
            channel,
            controller,
            value,
        } = message
        else {
            return None;
        };
        let chosen = self.channels.get_mut(usize::from(channel))?;
        match chosen.take(controller, seven_bit(value)) {
            Taken::Sets {
                assignable,
                bank,
                index,
                value,
            } => Some(Rpn {
                channel,
                assignable,
                number: u16::from(bank) << 7 | u16::from(index),
                value,
            }),
            Taken::Plain | Taken::Chooses => None,
        }
    }
}

/// The controllers that set the number chosen, and choose an assignable or a registered one.
pub(crate) const DATA_ENTRY: u8 = 6;
pub(crate) const DATA_ENTRY_FINE: u8 = 38;
pub(crate) const ASSIGNABLE_INDEX: u8 = 98;
pub(crate) const ASSIGNABLE_BANK: u8 = 99;
pub(crate) const REGISTERED_INDEX: u8 = 100;
pub(crate) const REGISTERED_BANK: u8 = 101;
/// The channel mode message that sets a channel's controllers back, by which it has no number chosen.
pub(crate) const RESET_ALL_CONTROLLERS: u8 = 121;
/// The bank and index that choose no number.
const NONE_CHOSEN: u8 = 127;

/// What a channel's controllers chose.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Chosen {
    /// Whether the number chosen is an assignable one.
    assignable: bool,
    /// Its bank and its index, each once it is given.
    controller: (Option<u8>, Option<u8>),
    /// The coarse half of the value last set for it.
    coarse: u8,
}

/// What a controller is to the numbers.
pub(crate) enum Taken {
    /// A controller of its own.
    Plain,
    /// The choice of what a later controller sets.
    Chooses,
    /// The value, of 14 bits, of the registered or assignable number chosen before.
    Sets {
        assignable: bool,
        bank: u8,
        index: u8,
        value: u16,
    },
}

impl Chosen {
    /// Takes `controller` at `value`, 0 to 127. Each half of a value sets the whole, the coarse one with the fine half
    /// 0, so that a sender of the coarse half alone is heard.
    pub(crate) fn take(&mut self, controller: u8, value: u8) -> Taken {
        match controller {
            ASSIGNABLE_INDEX..=REGISTERED_BANK => {
                let assignable = matches!(controller, ASSIGNABLE_INDEX | ASSIGNABLE_BANK);
                if assignable != self.assignable {
                    self.assignable = assignable;
                    self.controller = (None, None);
                }
                if matches!(controller, ASSIGNABLE_BANK | REGISTERED_BANK) {
                    self.controller.0 = Some(value);
                } else {
                    self.controller.1 = Some(value);
                }
                self.coarse = 0;
                Taken::Chooses
            }
            DATA_ENTRY | DATA_ENTRY_FINE => {
                let (Some(bank), Some(index)) = self.controller else {
                    return Taken::Plain;
                };
                if (bank, index) == (NONE_CHOSEN, NONE_CHOSEN) {
                    return Taken::Chooses;
                }
                let fine = if controller == DATA_ENTRY {
                    self.coarse = value;
                    0
                } else {
                    value
                };
                Taken::Sets {
                    assignable: self.assignable,
                    bank,
                    index,
                    value: u16::from(self.coarse) << 7 | u16::from(fine),
                }
            }
            RESET_ALL_CONTROLLERS => {
                self.controller = (None, None);
                Taken::Plain
            }
            _ => Taken::Plain,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a new reader reads of `controllers`, each a channel, a controller and its value of 7 bits.
    fn read(controllers: &[(u8, u8, u8)]) -> Vec<Rpn> {
        let mut reader = RpnReader::new();
        controllers
            .iter()
            .filter_map(|&(channel, controller, value)| {
                reader.read(&Message::ControlChange {
                    channel,
                    controller,
                    value: f32::from(value) / 127.0,
                })
            })
            .collect()
    }

    fn set(channel: u8, assignable: bool, number: u16, value: u16) -> Rpn {
        Rpn {
            channel,
            assignable,
            number,
            value,
        }
    }

    #[test]
    fn a_number_chosen_is_set_by_its_coarse_half_and_again_by_its_fine() {
        assert_eq!(
            read(&[(3, 101, 0), (3, 100, 0), (3, 6, 48), (3, 38, 50), (3, 6, 2)]),
            [
                set(3, false, 0, 48 << 7),
                set(3, false, 0, 48 << 7 | 50),
                set(3, false, 0, 2 << 7),
            ]
        );
        assert_eq!(
            read(&[(0, 98, 5), (0, 99, 1), (0, 6, 127), (0, 38, 127)]),
            [
                set(0, true, 1 << 7 | 5, 127 << 7),
                set(0, true, 1 << 7 | 5, 16_383),
            ],
            "an assignable one, its index first"
        );
    }

    #[test]
    fn without_a_number_chosen_nothing_is_set() {
        let null = [
            (0, 101, 0),
            (0, 100, 0),
            (0, 101, 127),
            (0, 100, 127),
            (0, 6, 1),
        ];
        for controllers in [
            &[(0, 6, 1), (0, 38, 1)][..],
            &[(0, 101, 0), (0, 6, 1)],
            &null,
            // Half a registered number and half an assignable one.
            &[(0, 101, 0), (0, 98, 0), (0, 6, 1)],
            // Chosen before Reset All Controllers.
            &[(0, 101, 0), (0, 100, 0), (0, 121, 0), (0, 6, 1), (0, 38, 1)],
            // Chosen on another channel, and on one there is not.
            &[(1, 101, 0), (1, 100, 0), (0, 6, 1)],
            &[(16, 101, 0), (16, 100, 0), (16, 6, 1)],
        ] {
            assert_eq!(read(controllers), [], "{controllers:?}");
        }
        assert!(RpnReader::new().read(&Message::SysEx(&[])).is_none());
    }

    #[test]
    fn a_registered_bend_range_has_semitones_and_cents() {
        assert_eq!(set(0, false, 0, 48 << 7 | 50).bend_range(), Some((48, 50)));
        assert_eq!(set(0, true, 0, 48 << 7).bend_range(), None, "assignable");
        assert_eq!(set(0, false, COARSE_TUNING, 64 << 7).bend_range(), None);
    }
}
