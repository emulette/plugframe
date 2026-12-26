//! The editor's edits, and the plugin's own through its `ParameterEdits`, on their way to the host. A CLAP plugin tells
//! the host of an edit with events it sends from a process or flush call; the main thread queues them in a lock-free
//! queue, the editor's as it makes them and the plugin's as the host calls the plugin back there, and whichever call
//! comes next sends them, never waiting for the queue. The host is asked for a flush after each edit, so that an
//! inactive plugin's edits arrive too.

use std::rc::Weak;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use clack_extensions::gui::HostGui;
use clack_extensions::params::HostParams;
use clack_plugin::events::Pckn;
use clack_plugin::events::event_types::{
    ParamGestureBeginEvent, ParamGestureEndEvent, ParamValueEvent,
};
use clack_plugin::events::io::OutputEvents;
use clack_plugin::host::HostSharedHandle;
use clack_plugin::utils::ClapId;
use plugframe::{HostEdits, Parameters, TransportRequest, wrapper};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::transport_control::HostTransportControl;

/// The room for the editor's edits between two calls that send them, beside one telling of the plugin's. Chosen past
/// what an editor makes between two of the host's calls, which come at each block or flush: a drag's value in each
/// frame, or a begin, a value and an end for each of some 340 parameters, as a preset the editor loads sets them.
const CAPACITY: usize = 1024;

/// One edit, by the parameter's numeric id.
#[derive(Clone, Copy)]
pub(crate) enum Edit {
    Begin(u32),
    /// The parameter's new plain value.
    Value(u32, f64),
    End(u32),
}

/// What tells the host of edits, on its main thread, through the queue: the editor's, and the plugin's own.
pub(crate) struct Queued<'a> {
    pub(crate) parameters: &'a Parameters,
    pub(crate) edits: &'a Edits,
    /// The host's params extension, asked for a flush after each edit.
    pub(crate) params: Option<HostParams>,
    pub(crate) host: HostSharedHandle<'a>,
}

impl Queued<'_> {
    /// Queues `edit` and asks the host to take it.
    fn send(&self, edit: Edit) {
        if !self.edits.push(edit) {
            log::warn!(
                "the editor's or the plugin's edits came faster than the host took them; one was lost"
            );
        }
        if let Some(params) = &self.params {
            params.request_flush(&self.host);
        }
    }
}

impl HostEdits for Queued<'_> {
    fn begin(&self, index: usize) {
        if let Some(parameter) = self.parameters.info(index) {
            self.send(Edit::Begin(parameter.numeric_id()));
        }
    }

    /// CLAP hosts take plain values.
    fn perform(&self, index: usize, normalized: f64) {
        let Some(parameter) = self.parameters.info(index) else {
            return;
        };
        self.send(Edit::Value(
            parameter.numeric_id(),
            wrapper::host_plain(parameter, parameter.plain(normalized)),
        ));
        // The main thread's call sees whether the plugin is active and its latency changed, before it asks to be
        // restarted.
        if parameter.changes_latency() {
            self.host.request_callback();
        }
    }

    fn end(&self, index: usize) {
        if let Some(parameter) = self.parameters.info(index) {
            self.send(Edit::End(parameter.numeric_id()));
        }
    }

    fn resize(&self, _width: f64, _height: f64) -> bool {
        false
    }
}

/// The host for a context the plugin gets outside its editor (`Plugin::on_main_thread`), which it may keep past the
/// instance: its edits are queued as the editor's are, while the instance's main-thread part lives.
pub(crate) struct Outside {
    /// The main-thread part's: gone with it, before the host it names is released.
    pub(crate) lives: Weak<()>,
    pub(crate) parameters: Arc<Parameters>,
    pub(crate) edits: Arc<Edits>,
    pub(crate) params: Option<HostParams>,
    pub(crate) transport: Option<HostTransportControl>,
    pub(crate) gui: Option<HostGui>,
    /// Whether the plugin has an editor, asked while `lives` does.
    pub(crate) has_editor: Box<dyn Fn() -> bool>,
    /// Reached only while `lives` does.
    pub(crate) host: HostSharedHandle<'static>,
}

impl Outside {
    /// What queues the edits, while the instance lives.
    fn queued(&self) -> Option<Queued<'_>> {
        (self.lives.strong_count() > 0).then_some(Queued {
            parameters: &self.parameters,
            edits: &self.edits,
            params: self.params,
            host: self.host,
        })
    }
}

impl HostEdits for Outside {
    fn begin(&self, index: usize) {
        if let Some(queued) = self.queued() {
            queued.begin(index);
        }
    }

    fn perform(&self, index: usize, normalized: f64) {
        if let Some(queued) = self.queued() {
            queued.perform(index, normalized);
        }
    }

    fn end(&self, index: usize) {
        if let Some(queued) = self.queued() {
            queued.end(index);
        }
    }

    fn resize(&self, _width: f64, _height: f64) -> bool {
        false
    }

    fn request_transport(&self, request: TransportRequest) -> bool {
        self.lives.strong_count() > 0
            && self
                .transport
                .is_some_and(|transport| transport.request(&self.host, request))
    }

    fn open_editor(&self) -> bool {
        self.lives.strong_count() > 0
            && self
                .gui
                .is_some_and(|gui| (self.has_editor)() && gui.request_show(&self.host).is_ok())
    }
}

/// Both ends of the queue.
pub(crate) struct Edits {
    /// Taken on the main thread only.
    producer: Mutex<Producer<Edit>>,
    /// Tried, never waited for: the audio thread does not block.
    consumer: Mutex<Consumer<Edit>>,
    /// The most edits one telling of the plugin's queues: a begin, a value and an end for each parameter.
    telling: usize,
    /// A telling of the plugin's edits waited for room, which the next send makes.
    waiting: AtomicBool,
}

impl Edits {
    /// The queue of a plugin of `count` parameters, with room for the editor's edits and for one telling of the
    /// plugin's beside.
    pub(crate) fn new(count: usize) -> Self {
        let telling = count.saturating_mul(3);
        let (producer, consumer) = RingBuffer::new(CAPACITY.saturating_add(telling));
        let consumer = Mutex::new(consumer);
        // A std mutex makes its lock on its first use, which allocates where it is a pthread mutex, as on macOS: made
        // here, it is not made on the audio thread, in its first `send`.
        drop(consumer.lock());
        Self {
            producer: Mutex::new(producer),
            consumer,
            telling,
            waiting: AtomicBool::new(false),
        }
    }

    /// On the main thread: whether the queue has room for a whole telling of the plugin's edits, so that none is split.
    /// Where it has not, the edits wait, and the next send asks the host for the main thread's call again.
    pub(crate) fn room_to_tell(&self) -> bool {
        let room = self
            .producer
            .lock()
            .is_ok_and(|producer| producer.slots() >= self.telling);
        if !room {
            self.waiting.store(true, Ordering::Release);
        }
        room
    }

    /// On the main thread: queues `edit`; whether the queue had room.
    pub(crate) fn push(&self, edit: Edit) -> bool {
        match self.producer.lock() {
            Ok(mut producer) => producer.push(edit).is_ok(),
            Err(_) => false,
        }
    }

    /// Sends every edit queued to the host in `output`, as events at the start of the block, and asks `host` for the
    /// main thread's call where a telling of the plugin's edits waited for the room this makes. Allocates nothing.
    pub(crate) fn send(&self, output: &mut OutputEvents, host: HostSharedHandle<'_>) {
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
        if self.waiting.swap(false, Ordering::AcqRel) {
            host.request_callback();
        }
    }
}

#[cfg(test)]
mod tests {
    use clack_plugin::events::UnknownEvent;
    use clack_plugin::events::io::EventBuffer;
    use clack_plugin::events::spaces::CoreEventSpace;
    use clack_plugin::plugin::PluginMainThread;
    use plugframe::Param;

    use crate::testing::{CONTEXT, GAIN, Remote, with_main_thread};

    /// The edits sent, as their kind, their parameter's id and a value.
    fn sent(buffer: &EventBuffer) -> Vec<(&'static str, u32, f64)> {
        buffer
            .iter()
            .filter_map(UnknownEvent::as_core_event)
            .filter_map(|event| match event {
                CoreEventSpace::ParamGestureBegin(begin) => {
                    Some(("begin", begin.param_id()?.get(), 0.0))
                }
                CoreEventSpace::ParamValue(value) => {
                    Some(("value", value.param_id()?.get(), value.value()))
                }
                CoreEventSpace::ParamGestureEnd(end) => Some(("end", end.param_id()?.get(), 0.0)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_plugin_s_edits_are_queued_as_the_host_calls_it_back_without_an_editor() {
        with_main_thread::<Remote, _>(|main_thread| {
            let edits = main_thread
                .shared
                .instance
                .plugin
                .edits
                .get()
                .cloned()
                .expect("the test panics");
            edits.edit(0usize, 0.5);
            let mut buffer = EventBuffer::new();
            main_thread
                .shared
                .edits
                .send(&mut buffer.as_output(), main_thread.shared.host);
            assert!(sent(&buffer).is_empty(), "not before the host's call");
            main_thread.on_main_thread();
            main_thread
                .shared
                .edits
                .send(&mut buffer.as_output(), main_thread.shared.host);
            let id = GAIN[0].numeric_id();
            assert_eq!(
                sent(&buffer),
                [("begin", id, 0.0), ("value", id, 0.5), ("end", id, 0.0)]
            );
        });
    }

    #[test]
    fn a_context_of_the_plugin_s_call_on_the_main_thread_edits_while_the_instance_lives() {
        let edits = with_main_thread::<Remote, _>(|main_thread| {
            let shared = main_thread.shared;
            main_thread.on_main_thread();
            assert!(CONTEXT.take().is_none(), "none was asked for");
            let notifier = shared.instance.plugin.notifier.get();
            notifier.expect("the test panics").call_on_main_thread();
            main_thread.on_main_thread();
            let context = CONTEXT.take().expect("the test panics");
            context.edit(Param::new(&GAIN, 0), 0.5);
            assert!(!context.request_resize(100.0, 100.0));
            let mut buffer = EventBuffer::new();
            shared.edits.send(&mut buffer.as_output(), shared.host);
            let id = GAIN[0].numeric_id();
            assert_eq!(
                sent(&buffer),
                [("begin", id, 0.0), ("value", id, 0.5), ("end", id, 0.0)]
            );
            main_thread.on_main_thread();
            assert!(CONTEXT.take().is_none(), "called once");
            CONTEXT.replace(Some(context));
            std::sync::Arc::clone(&shared.edits)
        });
        let context = CONTEXT.take().expect("the test panics");
        context.edit(Param::new(&GAIN, 0), 0.25);
        let host = std::ptr::NonNull::from(&crate::testing::HOST);
        let mut buffer = EventBuffer::new();
        // SAFETY: the host is a static, valid for the test.
        let host = unsafe { clack_plugin::host::HostSharedHandle::from_raw(host) };
        edits.send(&mut buffer.as_output(), host);
        assert!(sent(&buffer).is_empty(), "the instance is gone");
    }

    #[test]
    fn the_plugin_s_edits_wait_whole_for_room_in_the_queue() {
        with_main_thread::<Remote, _>(|main_thread| {
            let shared = main_thread.shared;
            let id = GAIN[0].numeric_id();
            // The editor's edits leave room for two edits of the three a telling may queue.
            for _ in 0..=super::CAPACITY {
                assert!(shared.edits.push(super::Edit::Begin(id + 1)));
            }
            let edits = shared
                .instance
                .plugin
                .edits
                .get()
                .cloned()
                .expect("the test panics");
            edits.edit(0usize, 0.5);
            main_thread.on_main_thread();
            let mut buffer = EventBuffer::new();
            shared.edits.send(&mut buffer.as_output(), shared.host);
            assert!(
                sent(&buffer).iter().all(|&(_, sent, _)| sent == id + 1),
                "the editor's alone"
            );
            main_thread.on_main_thread();
            let mut buffer = EventBuffer::new();
            shared.edits.send(&mut buffer.as_output(), shared.host);
            assert_eq!(
                sent(&buffer),
                [("begin", id, 0.0), ("value", id, 0.5), ("end", id, 0.0)]
            );
        });
    }
}
