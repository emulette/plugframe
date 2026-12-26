//! MIDI 1.0's registered and assignable parameter numbers, each set by the controllers of a channel: 101 and 100, or 99
//! and 98, choose one, then 6 and 38 set it.

/// The controllers that set the number chosen, and choose an assignable or a registered one.
pub(crate) const DATA_ENTRY: u8 = 6;
pub(crate) const DATA_ENTRY_FINE: u8 = 38;
pub(crate) const ASSIGNABLE_INDEX: u8 = 98;
pub(crate) const ASSIGNABLE_BANK: u8 = 99;
pub(crate) const REGISTERED_INDEX: u8 = 100;
pub(crate) const REGISTERED_BANK: u8 = 101;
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
            _ => Taken::Plain,
        }
    }
}
