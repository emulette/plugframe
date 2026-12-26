//! The source's side of a drag and drop between X11 windows (XDND, version 5), apart from the display: what it tells the
//! windows the pointer is over, from where the pointer is and from what they answer. It is of numbers alone, so that its
//! tests run on every system.

/// The version of the protocol the source speaks, and the least of a target it speaks to, as other sources have it.
const VERSION: u32 = 5;
const LEAST_VERSION: u32 = 3;

/// The bit of a target's status that says it takes a drop.
const ACCEPTS: u32 = 1;

/// The numbers the source's messages carry.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ids {
    /// The source's window.
    pub(crate) window: u32,
    /// The type of what is dragged, a list of files' URIs, and what is done with it, a copy, as atoms.
    pub(crate) uri_list: u32,
    pub(crate) copy: u32,
    /// When the drag began, in the display's time.
    pub(crate) time: u32,
}

/// A window that takes part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) window: u32,
    /// The window its messages go to: itself, or the one it names in its place.
    pub(crate) to: u32,
    /// The version the two speak.
    pub(crate) version: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Enter,
    Position,
    Leave,
    Drop,
}

/// A message of the source's to a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Message {
    pub(crate) to: u32,
    /// The window it is about.
    pub(crate) window: u32,
    pub(crate) kind: Kind,
    pub(crate) data: [u32; 5],
}

/// The version to speak with a window whose `XdndAware` property holds `aware`; none with one too old.
pub(crate) fn version(aware: &[u32]) -> Option<u32> {
    aware
        .first()
        .map(|&theirs| theirs.min(VERSION))
        .filter(|&version| version >= LEAST_VERSION)
}

/// The target the pointer is over, and how far the two are.
#[derive(Debug, Clone, Copy)]
struct Over {
    target: Target,
    /// Where the target was last told the pointer is.
    told: Option<(i16, i16)>,
    /// It has yet to answer that: it is told no more until it does.
    waiting: bool,
    accepts: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Dragging,
    /// The button is released, where the pointer last was: what follows hangs on the target's answer.
    Released,
    /// The target takes the drop.
    Dropped,
    Over,
}

/// A drag, from its start to its end.
#[derive(Debug)]
pub(crate) struct Source {
    ids: Ids,
    phase: Phase,
    at: (i16, i16),
    over: Option<Over>,
}

impl Source {
    pub(crate) fn new(ids: Ids) -> Self {
        Self {
            ids,
            phase: Phase::Dragging,
            at: (0, 0),
            over: None,
        }
    }

    /// Whether the drag is over, its last message given.
    pub(crate) fn is_over(&self) -> bool {
        self.phase == Phase::Over
    }

    /// Whether the user still holds the button, as the source last saw it.
    pub(crate) fn is_dragging(&self) -> bool {
        self.phase == Phase::Dragging
    }

    /// The pointer is at `at` on the screen, over `target`, its button `held`. Once it was released, the pointer is no
    /// longer the drag's.
    #[must_use]
    pub(crate) fn look(
        &mut self,
        at: (i16, i16),
        target: Option<Target>,
        held: bool,
    ) -> Vec<Message> {
        let mut messages = Vec::new();
        if self.phase != Phase::Dragging {
            return messages;
        }
        self.at = at;
        if self.over.map(|over| over.target) != target {
            messages.extend(self.leave());
            self.over = target.map(|target| Over {
                target,
                told: None,
                waiting: false,
                accepts: false,
            });
            if let Some(target) = target {
                // One type alone, which the message itself has room for.
                let data = [
                    self.ids.window,
                    target.version << 24,
                    self.ids.uri_list,
                    0,
                    0,
                ];
                messages.push(message(target, Kind::Enter, data));
            }
        }
        if !held {
            self.phase = Phase::Released;
        }
        messages.extend(self.go_on());
        messages
    }

    /// `window` answers with the `flags` of its status.
    #[must_use]
    pub(crate) fn status(&mut self, window: u32, flags: u32) -> Vec<Message> {
        // One the pointer has left may still answer.
        let Some(over) = self
            .over
            .as_mut()
            .filter(|over| over.target.window == window)
        else {
            return Vec::new();
        };
        over.waiting = false;
        over.accepts = flags & ACCEPTS != 0;
        self.go_on()
    }

    /// `window` has what was dropped on it.
    pub(crate) fn finished(&mut self, window: u32) {
        if self.phase == Phase::Dropped
            && self.over.is_some_and(|over| over.target.window == window)
        {
            self.phase = Phase::Over;
        }
    }

    /// Ends the drag, telling the target so unless it has the drop already.
    #[must_use]
    pub(crate) fn give_up(&mut self) -> Vec<Message> {
        let last = match self.phase {
            Phase::Dragging | Phase::Released => self.leave(),
            Phase::Dropped | Phase::Over => None,
        };
        self.phase = Phase::Over;
        last.into_iter().collect()
    }

    fn leave(&mut self) -> Option<Message> {
        let over = self.over.take()?;
        Some(message(
            over.target,
            Kind::Leave,
            [self.ids.window, 0, 0, 0, 0],
        ))
    }

    /// What the target is told next, if it is told anything now: where the pointer is, if it moved, and once that is
    /// answered after the release, the drop, or the end where it takes none.
    fn go_on(&mut self) -> Vec<Message> {
        let ids = self.ids;
        let Some(over) = self.over.as_mut() else {
            if self.phase == Phase::Released {
                self.phase = Phase::Over;
            }
            return Vec::new();
        };
        if over.waiting {
            return Vec::new();
        }
        if matches!(self.phase, Phase::Dragging | Phase::Released) && over.told != Some(self.at) {
            over.told = Some(self.at);
            over.waiting = true;
            let half = |coordinate: i16| u32::from(coordinate.cast_unsigned());
            let at = half(self.at.0) << 16 | half(self.at.1);
            let data = [ids.window, 0, at, ids.time, ids.copy];
            return vec![message(over.target, Kind::Position, data)];
        }
        if self.phase != Phase::Released {
            return Vec::new();
        }
        if over.accepts {
            self.phase = Phase::Dropped;
            let data = [ids.window, 0, ids.time, 0, 0];
            return vec![message(over.target, Kind::Drop, data)];
        }
        self.give_up()
    }
}

fn message(target: Target, kind: Kind, data: [u32; 5]) -> Message {
    Message {
        to: target.to,
        window: target.window,
        kind,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDS: Ids = Ids {
        window: 7,
        uri_list: 100,
        copy: 101,
        time: 5000,
    };
    const HOST: Target = Target {
        window: 20,
        to: 20,
        version: 5,
    };
    /// A window that has another take its messages.
    const DESKTOP: Target = Target {
        window: 30,
        to: 31,
        version: 4,
    };

    fn kinds(messages: &[Message]) -> Vec<(u32, Kind)> {
        messages
            .iter()
            .map(|message| (message.window, message.kind))
            .collect()
    }

    #[test]
    fn a_window_takes_part_in_the_lesser_of_both_versions_from_the_third_on() {
        for (aware, spoken) in [
            (&[5][..], Some(5)),
            (&[3], Some(3)),
            (&[9], Some(5)),
            (&[2], None),
            (&[], None),
        ] {
            assert_eq!(version(aware), spoken, "{aware:?}");
        }
    }

    #[test]
    fn a_target_that_accepts_gets_the_drop_and_ends_the_drag_as_it_has_it() {
        let mut source = Source::new(IDS);
        let entered = source.look((-2, 3), Some(DESKTOP), true);
        let told = |kind, data| Message {
            to: 31,
            window: 30,
            kind,
            data,
        };
        assert_eq!(
            entered,
            [
                told(Kind::Enter, [7, 4 << 24, 100, 0, 0]),
                told(Kind::Position, [7, 0, 0xFFFE_0003, 5000, 101]),
            ]
        );
        assert_eq!(source.status(30, 1), []);
        assert_eq!(
            source.look((-2, 3), Some(DESKTOP), false),
            [told(Kind::Drop, [7, 0, 5000, 0, 0])]
        );
        source.finished(20);
        assert!(!source.is_over(), "another window's end");
        source.finished(30);
        assert!(source.is_over());
        assert_eq!(source.give_up(), []);
    }

    #[test]
    fn a_target_is_told_the_newest_place_once_it_answered_the_one_before() {
        let mut source = Source::new(IDS);
        let _ = source.look((0, 0), Some(HOST), true);
        assert_eq!(source.look((1, 0), Some(HOST), true), []);
        assert_eq!(source.look((2, 0), Some(HOST), true), []);
        let told = source.status(20, 1);
        assert_eq!(kinds(&told), [(20, Kind::Position)]);
        assert_eq!(told[0].data[2], 2 << 16);
        assert_eq!(source.status(20, 1), []);
        assert_eq!(source.look((2, 0), Some(HOST), true), []);
    }

    #[test]
    fn a_release_waits_for_the_answer_to_where_it_was_and_drops_only_where_it_is_taken() {
        for (accepts, last) in [(1, Kind::Drop), (0, Kind::Leave)] {
            let mut source = Source::new(IDS);
            let _ = source.look((0, 0), Some(HOST), true);
            assert_eq!(source.look((9, 9), Some(HOST), false), []);
            assert!(!source.is_dragging());
            // The pointer goes on without the drag.
            assert_eq!(source.look((50, 50), None, false), []);
            // The answer to the first place is not to the last.
            let told = source.status(20, 1 - accepts);
            assert_eq!(kinds(&told), [(20, Kind::Position)]);
            assert_eq!(told[0].data[2], 9 << 16 | 9);
            assert_eq!(kinds(&source.status(20, accepts)), [(20, last)]);
            assert_eq!(source.is_over(), last == Kind::Leave);
        }
    }

    #[test]
    fn a_pointer_that_goes_to_another_window_leaves_the_first_whose_answers_count_no_more() {
        let mut source = Source::new(IDS);
        let _ = source.look((0, 0), Some(HOST), true);
        assert_eq!(
            kinds(&source.look((1, 1), Some(DESKTOP), true)),
            [(20, Kind::Leave), (30, Kind::Enter), (30, Kind::Position)]
        );
        assert_eq!(source.status(20, 1), []);
        assert_eq!(source.look((1, 1), Some(DESKTOP), false), []);
        assert_eq!(kinds(&source.status(30, 0)), [(30, Kind::Leave)]);
        assert!(source.is_over());
    }

    #[test]
    fn a_drag_ends_over_nothing_and_as_it_is_given_up() {
        let mut source = Source::new(IDS);
        assert_eq!(source.look((0, 0), None, false), []);
        assert!(source.is_over());

        let mut source = Source::new(IDS);
        let _ = source.look((0, 0), Some(HOST), false);
        assert!(!source.is_over(), "the target has yet to answer");
        assert_eq!(kinds(&source.give_up()), [(20, Kind::Leave)]);
        assert!(source.is_over());
    }
}
