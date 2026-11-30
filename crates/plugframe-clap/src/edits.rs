//! The editor's edits on their way to the host. A CLAP plugin tells the host of an edit with events it sends from a
//! process or flush call; the editor queues them on the main thread in a lock-free queue, and whichever call comes next
//! sends them, never waiting for the queue. The host is asked for a flush after each edit, so that an inactive plugin's edits arrive too.

use std::sync::Mutex;

use clack_plugin::events::Pckn;
use clack_plugin::events::event_types::{
    ParamGestureBeginEvent, ParamGestureEndEvent, ParamValueEvent,
};
use clack_plugin::events::io::OutputEvents;
use clack_plugin::utils::ClapId;
use rtrb::{Consumer, Producer, RingBuffer};

/// The most edits the queue holds between two calls that send them.
const CAPACITY: usize = 1024;

/// One edit, by the parameter's numeric id.
#[derive(Clone, Copy)]
pub(crate) enum Edit {
    Begin(u32),
    /// The parameter's new plain value.
    Value(u32, f64),
    End(u32),
}

/// Both ends of the queue.
pub(crate) struct Edits {
    /// Taken on the main thread only.
    producer: Mutex<Producer<Edit>>,
    /// Tried, never waited for: the audio thread does not block.
    consumer: Mutex<Consumer<Edit>>,
}

impl Edits {
    pub(crate) fn new() -> Self {
        let (producer, consumer) = RingBuffer::new(CAPACITY);
        Self {
            producer: Mutex::new(producer),
            consumer: Mutex::new(consumer),
        }
    }

    /// On the main thread: queues `edit`; whether the queue had room.
    pub(crate) fn push(&self, edit: Edit) -> bool {
        match self.producer.lock() {
            Ok(mut producer) => producer.push(edit).is_ok(),
            Err(_) => false,
        }
    }

    /// Sends every edit queued to the host in `output`, as events at the start of the block. Allocates nothing.
    pub(crate) fn send(&self, output: &mut OutputEvents) {
        let Ok(mut consumer) = self.consumer.try_lock() else {
            return;
        };
        while let Ok(edit) = consumer.pop() {
            // An event the host has no room for is lost, as the host's own would be.
            let _ = match edit {
                Edit::Begin(id) => output.try_push(ParamGestureBeginEvent::new(0, ClapId::new(id))),
                Edit::Value(id, value) => output.try_push(ParamValueEvent::new(
                    0,
                    ClapId::new(id),
                    Pckn::match_all(),
                    value,
                )),
                Edit::End(id) => output.try_push(ParamGestureEndEvent::new(0, ClapId::new(id))),
            };
        }
    }
}
