//! Which finger on a touchscreen moves the pointer: the first down while no other is, until it lifts. The others are
//! egui's to read as gestures, from the touches it is given of every finger.

use egui::TouchPhase;

/// What a finger does with the pointer, as a mouse's primary button would.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pointer {
    /// Moves it to where the finger landed, and presses.
    Press,
    /// Moves it, pressed.
    Drag,
    /// Releases it, and takes it away.
    Release,
}

/// The fingers down on a window, by the numbers the system gives them.
#[derive(Default)]
pub(crate) struct Touches {
    down: Vec<u32>,
    /// The one that moves the pointer.
    pointer: Option<u32>,
}

impl Touches {
    /// Takes what `finger` does, and gives what the pointer does with it, if it is the finger that moves it.
    pub(crate) fn take(&mut self, finger: u32, phase: TouchPhase) -> Option<Pointer> {
        match phase {
            TouchPhase::Start => {
                if self.holds(finger) {
                    return None;
                }
                let first = self.down.is_empty();
                self.down.push(finger);
                first.then(|| {
                    self.pointer = Some(finger);
                    Pointer::Press
                })
            }
            TouchPhase::Move => (self.pointer == Some(finger)).then_some(Pointer::Drag),
            TouchPhase::End | TouchPhase::Cancel => {
                self.down.retain(|down| *down != finger);
                self.pointer
                    .take_if(|pointer| *pointer == finger)
                    .map(|_| Pointer::Release)
            }
        }
    }

    /// Whether `finger` is down.
    pub(crate) fn holds(&self, finger: u32) -> bool {
        self.down.contains(&finger)
    }

    /// Whether a finger moves the pointer now.
    pub(crate) fn moves_pointer(&self) -> bool {
        self.pointer.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Pointer::{Drag, Press, Release};
    use TouchPhase::{Cancel, End, Move, Start};

    #[test]
    fn the_first_finger_down_moves_the_pointer_until_it_lifts_and_no_other_does() {
        /// What a finger does, and what the pointer does with it.
        type Step = (u32, TouchPhase, Option<Pointer>);
        let cases: [(&str, &[Step]); 5] = [
            (
                "one finger",
                &[
                    (7, Start, Some(Press)),
                    (7, Move, Some(Drag)),
                    (7, End, Some(Release)),
                    (7, Move, None),
                ],
            ),
            (
                "a second finger comes and goes",
                &[
                    (1, Start, Some(Press)),
                    (2, Start, None),
                    (2, Move, None),
                    (2, End, None),
                    (1, Move, Some(Drag)),
                    (1, End, Some(Release)),
                ],
            ),
            (
                "the first lifts before the second",
                &[
                    (1, Start, Some(Press)),
                    (2, Start, None),
                    (1, End, Some(Release)),
                    (2, Move, None),
                    (3, Start, None),
                    (2, End, None),
                    (3, End, None),
                    (4, Start, Some(Press)),
                ],
            ),
            (
                "the system takes the finger away",
                &[
                    (1, Start, Some(Press)),
                    (1, Cancel, Some(Release)),
                    (1, Cancel, None),
                    (2, Start, Some(Press)),
                ],
            ),
            (
                "a finger told of as landing twice",
                &[
                    (1, Start, Some(Press)),
                    (1, Start, None),
                    (1, End, Some(Release)),
                    (2, Start, Some(Press)),
                ],
            ),
        ];
        for (case, steps) in cases {
            let mut touches = Touches::default();
            for &(finger, phase, pointer) in steps {
                assert_eq!(
                    touches.take(finger, phase),
                    pointer,
                    "{case}: {finger} {phase:?}"
                );
                if let Some(pointer) = pointer {
                    assert_eq!(touches.moves_pointer(), pointer != Release, "{case}");
                }
            }
        }
    }
}
