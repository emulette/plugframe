//! One instance as the C++ glue holds it, with the plugin's type erased, so that the C functions and the AU view need
//! not know it: only `plugframe_new`, which `export!` defines in the plugin's crate, does.

use std::borrow::Cow;
use std::cell::{RefCell, RefMut};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};

use plugframe::wrapper::{
    self, AudioSlot, HostBuffers, Instance, MAX_CHANNELS, MAX_METERS, Notices, Outcome,
    PacketReader, PacketWriter, Processing, Restored, Shape, ValueText, to_midi,
};
use plugframe::{
    Analysis, AuxBus, AuxDirection, Buses, Curve, CurveKind, Editor, EditorContext, EqualizerBand,
    Event, Host, HostEdits, Layout, Message, MeterKind, Parameters, Plugin, Preset, ProcessMode,
    Processor, Project, Role, StateKind, Tail, Track, Transport, units,
};

use crate::midi_maps::MidiMaps;
use crate::note_ids::NoteIds;

/// What the glue does with an instance, whatever its plugin. The glue calls it from its host's threads through a raw
/// pointer, as the host calls the format's interfaces: the audio thread's side alone from the audio thread.
pub(crate) trait Glued {
    /// The instance's parameters.
    fn parameters(&self) -> &Arc<Parameters>;
    /// Before processing is set up: turns the host bypass off and has it stay off, whatever sets it
    /// (`Parameters::refuse_bypass`).
    fn refuse_bypass(&self);
    /// Sets up processing for the main input and output in `buses`, and the key in `key`, `None` keeping the key's;
    /// whether the plugin takes the layouts and can run so.
    fn prepare(
        &self,
        sample_rate: f64,
        buses: Buses,
        key: Option<Layout>,
        max_frames: usize,
    ) -> bool;
    /// Sets up processing for `channels` channels, 2 or more, each with a processor of its own made for mono in and
    /// out, and the key in `key`, `None` keeping the key's; whether the plugin allows it
    /// (`Plugin::PROCESSOR_PER_CHANNEL`) and can run so. Until processing is set up again or ends, `process` and
    /// `process_host` give each channel, in and out, to its processor, and the changes, the events, the key and the
    /// auxiliary inputs to each one.
    fn prepare_per_channel(
        &self,
        sample_rate: f64,
        channels: usize,
        key: Option<Layout>,
        max_frames: usize,
    ) -> bool;
    /// Whether the plugin has a key input (`Plugin::SIDECHAIN`).
    fn sidechain(&self) -> bool;
    /// The main output's layout, mono for a plugin without audio: the plugin's default until processing is set up in
    /// another.
    fn layout(&self) -> Layout;
    /// The main input's and output's layouts: the plugin's default pair until processing is set up in another.
    fn buses(&self) -> Buses;
    /// Whether the main input set up has another layout than the output, or there is none: the processor then reads it
    /// apart from the channels it processes in place. It never waits, for the audio thread asks.
    fn input_apart(&self) -> bool;
    /// Whether the plugin has an audio output, as each of its pairs does or none does. It never waits, for the audio
    /// thread asks.
    fn has_output(&self) -> bool;
    /// The plugin's auxiliary inputs, where `input`, or its auxiliary outputs.
    fn aux_buses(&self, input: bool) -> &'static [AuxBus];
    /// Ends processing until it is set up again.
    fn stop(&self);
    /// Clears what the processor holds of the audio, keeping its set-up; on any thread.
    fn reset(&self);
    /// Makes the processor again for the processing set up, as at a new AudioSuite pass or once the host took a new
    /// latency, in place of the one there; whether it could. One that cannot be made leaves the one there.
    fn restart(&self) -> bool;
    /// Processes offline from now, or in real time again.
    fn set_offline(&self, offline: bool);
    /// On the host's main thread, for an insert's instance, which the host switches to offline processing and back
    /// without setting it up again: processes offline from now, or in real time again, and sets the processing up again
    /// in that mode with the same buses and blocks, so that the set-up's latency is the mode's; whether it did. It does
    /// not for an AudioSuite instance, where the mode is already `offline`'s, or before processing is set up, which then
    /// takes the mode.
    fn switch_offline(&self, offline: bool) -> bool;
    /// Tells the plugin the track the host has the instance on.
    fn set_track(&self, track: &Track);
    /// Tells the plugin the host it runs in.
    fn set_host(&self, host: &Host);
    /// Tells the plugin the project the instance is in.
    fn set_project(&self, project: &Project);
    /// Tells the plugin what the instance is to its host; an AudioSuite one processes offline, without playback, from
    /// now.
    fn set_role(&self, role: Role);
    /// The host starts a preview, or ended it: the processors made from now on have it in their set-up, and with
    /// `analysis` the instance's analysis is told, where it is not as it was.
    fn set_preview(&self, previewing: bool, analysis: bool);
    /// Sets the parameter at `index` to `normalized` from `frame` of the next block on, as a host's automation within a
    /// block does.
    fn change_at(&self, index: usize, frame: usize, normalized: f64);
    /// On the audio thread: sets the parameters as the changes held for the next block say, at once, for a call that
    /// processes no block.
    fn apply_changes(&self);
    /// On the audio thread, before `process`: gives the block the host's `event`, at its offset from the block's first
    /// frame; whether it was taken.
    fn push_event(&self, event: Event<'_>) -> bool;
    /// The messages the host maps to parameters, which `push_event` sets them by, whether the event was taken or not.
    fn midi_maps(&self) -> &MidiMaps;
    /// The ids of the notes the host starts by a call that gives each one.
    fn note_ids(&self) -> &NoteIds;
    /// On the audio thread: whether `push_event` took an event since the last time, which it forgets.
    fn take_events_held(&self) -> bool;
    /// On the audio thread: processes a block of `frames` frames, `channels` in place; what became of it. It is not
    /// processed while the processing is not active, leaving `channels` as they are, or is being set up or reset, making
    /// them silence.
    fn process(&self, frames: usize, channels: &mut [&mut [f32]], transport: Transport) -> Outcome;
    /// Whether the plugin scans each clip an AudioSuite render renders first (`Plugin::SCANS_CLIPS`).
    fn scans_clips(&self) -> bool;
    /// On the render's thread: gives the processor the next frames of the clip it is about to render, as
    /// `AudioSlot::scan_clip` does; whether it did.
    fn scan_clip(&self, channels: &[&[f32]], key: Option<&[&[f32]]>) -> bool;
    /// On the audio thread: holds the key's channels `key` for the next `process`, as `AudioSlot::hold_key` does.
    fn hold_key(&self, key: Option<&[&[f32]]>);
    /// On the audio thread: processes a block of `frames` frames of the host's `buffers`, its key and an input apart
    /// from the outputs (`input_apart`) among them, in spans of up to the most frames processing was set up for, as
    /// `AudioSlot::process_host` does; what became of it. It is not processed while the processing is not active, the
    /// outputs starting as `HostBuffers` says, or is being set up or reset, making them silence.
    ///
    /// # Safety
    ///
    /// As `AudioSlot::process_host`'s.
    unsafe fn process_host(
        &self,
        frames: usize,
        buffers: HostBuffers<'_>,
        transport: Transport,
    ) -> Outcome;
    /// On the audio thread, after `process`: hands `send` each event the block sent through the MIDI output at `output`
    /// that MIDI can say, in order, with its offset from the block's first frame and its bytes, a whole system
    /// exclusive message as one.
    fn output_midi(&self, output: usize, send: &mut dyn FnMut(usize, &[u8]));
    /// On the audio thread, before `process`: gives the block the messages of the Universal MIDI Packet `words` hold,
    /// the ones past its length unread, at `offset` from the block's first frame.
    fn push_packet(&self, offset: usize, words: [u32; 4]);
    /// On the audio thread, after `process`: hands `send` each event the block sent through the MIDI output at `output`
    /// that MIDI can say, in order, with its offset from the block's first frame, in Universal MIDI Packets of MIDI
    /// 2.0's messages if `midi_2_0`, and else of MIDI 1.0's.
    fn output_packets(&self, output: usize, midi_2_0: bool, send: &mut dyn FnMut(usize, [u32; 4]));
    /// On the audio thread, after `process`: how far the processor lowered the gain over the block, as a host's
    /// meter takes it, from 0 to 1.
    fn gain_reduction_level(&self) -> f32;
    /// On the audio thread, after `process`: each of the plugin's meters over the block, as a host's meter takes it,
    /// from 0 to 1, into `levels`, as many as both have.
    fn meter_levels(&self, levels: &mut [f32]);
    /// The plugin's curve of `kind`, if it has one.
    fn curve(&self, kind: CurveKind) -> Option<&'static Curve>;
    /// Notes the normalized `value` the host has for the parameter at `index`, the host bypass's being the plugin's
    /// parameter count, which the curves are drawn and the equalizer's bands given for: the audio thread may take it
    /// later, or, while the host lets an idle insert rest, not until it plays.
    fn set_curve_parameter(&self, index: usize, value: f64);
    /// The plugin's curve of `kind` at each of `inputs`, into `values`, as many; whether the plugin has one.
    fn curve_values(&self, kind: CurveKind, inputs: &[f32], values: &mut [f32]) -> bool;
    /// The band of the plugin's equalizer the parameter at `index` is one of, if it is.
    fn equalizer_band(&self, index: usize) -> Option<EqualizerBand>;
    /// The latency the host was last told.
    fn latency(&self) -> u32;
    /// Notes the latency the parameters give now; whether it changed.
    fn update_latency(&self) -> bool;
    /// On the host's main thread, while processing is set up: where the parameters give another latency than the host
    /// was told, makes the processor with it in place of the one there, the latency then the one told; whether it
    /// changed. One that cannot be made leaves the processor and the latency as they are.
    fn restart_for_latency(&self) -> bool;
    /// Whether a change of the parameter at `index` changes the latency.
    fn changes_latency(&self, index: usize) -> bool;
    /// How long the plugin goes on sounding after its input falls silent, for the processing set up.
    fn tail(&self) -> Tail;
    /// On the host's main thread: the level of the noise the plugin makes by itself, as an amplitude from 0 to 1.
    fn noise_floor(&self) -> f64;
    /// The latency real-time processing set up at `sample_rate` in `buses` would have, before it is.
    fn latency_before_set_up(&self, sample_rate: f64, buses: Buses) -> u32;
    /// The tail offline processing set up at `sample_rate` in `layout` would have, before it is.
    fn tail_before_set_up(&self, sample_rate: f64, layout: Layout) -> Tail;
    /// The head offline processing set up at `sample_rate` in `layout` would have, at most its latency.
    fn head_before_set_up(&self, sample_rate: f64, layout: Layout) -> u32;
    /// On the host's main thread: notes the tail now as the one the host is told of; whether it changed.
    fn update_tail(&self) -> bool;
    /// On the host's main thread: the notices the plugin gave since the last time.
    fn take_notices(&self) -> Notices;
    /// The name and the short name hosts show for the parameter at `index` (`Instance::parameter_names`).
    fn parameter_names(&self, index: usize) -> Option<(Cow<'_, str>, Cow<'_, str>)>;
    /// The name hosts show for the auxiliary bus at `index` of `direction` (`Instance::aux_name`).
    fn aux_name(&self, direction: AuxDirection, index: usize) -> Option<Cow<'static, str>>;
    /// The text hosts show for the value `plain` of the parameter at `index` (`Instance::value_text`).
    fn value_text(&self, index: usize, plain: f64, with_unit: bool) -> Option<ValueText>;
    /// The plain value of `text`, typed in the host for the parameter at `index` (`Instance::parse_value`).
    fn parse_value(&self, index: usize, text: &str) -> Option<f64>;
    /// On the host's main thread: tells `host` the edits the plugin made through its `ParameterEdits` since the last
    /// time.
    fn take_edits(&self, host: &dyn HostEdits);
    /// On the host's main thread: the plugin's call there it asked for since the last time, its context's host made by
    /// `host` (`Instance::main_thread_call`).
    fn main_thread_call(&self, host: &dyn Fn() -> Rc<dyn HostEdits>) -> Option<Box<dyn FnOnce()>>;
    /// The instance's state for `kind`, with each parameter at the plain value `plain` gives for its index.
    fn save(&self, kind: StateKind, plain: &dyn Fn(usize) -> f64) -> Vec<u8>;
    /// Takes back a saved state: what it changed.
    fn restore(&self, bytes: &[u8], kind: StateKind) -> Restored;
    /// As `restore`, but `None`, not logged, for bytes that are neither plugframe's state nor one the plugin adopts.
    fn restore_known(&self, bytes: &[u8], kind: StateKind) -> Option<Restored>;
    /// Whether taking back a project's state as a preset would leave the instance's settings as they are, with each
    /// parameter at the plain value `plain` gives for its index.
    fn matches_as_preset(&self, bytes: &[u8], plain: &dyn Fn(usize) -> f64) -> bool;
    /// The ids of the parameters that say most of the plugin.
    fn overview(&self) -> &'static [&'static str];
    /// The plugin's factory presets.
    fn presets(&self) -> &'static [Preset];
    /// Sets the parameters to the factory preset at `index`; whether it did, which it does not where there is none or the
    /// plugin refuses its bytes.
    fn apply_preset(&self, index: usize) -> bool;
    /// The plugin's editor; `None` for a plugin without one.
    fn editor(&self) -> Option<Box<dyn Editor>>;
    /// The context the editor reads and changes the instance through, its edits reaching the host through `host`.
    fn editor_context(&self, host: Rc<dyn HostEdits>) -> EditorContext;
    /// Gives the plugin its context outside the editor, its edits reaching the host through `host`.
    fn host_context(&self, host: Rc<dyn HostEdits>);
    /// The instance's analysis, made the first time; `None` for a plugin without one.
    fn analysis(&self) -> RefMut<'_, Option<Box<dyn Analysis>>>;
    /// A run of the analysis begins (`begin` true) or ends: the analysis is yet to be told its analysis ended from the
    /// one until the run's first render, or until the run ends.
    fn analysis_run(&self, begin: bool);
    /// A clip of the run was analysed: the analysis is yet to be told its analysis ended, before the run's next render.
    fn clip_analysed(&self);
    /// The run's analysis ended where it is yet to be told so in the run: before its first render, and before a render
    /// that follows a clip analysed since the last.
    fn end_analysis(&self);
    /// The layout of a clip of `channels` channels: the first of the plugin's with as many; `None` where none has.
    fn layout_of(&self, channels: usize) -> Option<Layout>;
}

/// What processes the channels past the first where each has a processor of its own
/// (`Plugin::PROCESSOR_PER_CHANNEL`).
struct FurtherChannels<T: Processor> {
    /// Each channel's, from the second on.
    slots: Vec<AudioSlot<T>>,
    /// The parameters' values as the block starts, before the first channel's processing takes them through the block's
    /// changes.
    before: Parameters,
    /// The parameters a further channel is processed with, which its own changes take through the block.
    own: Parameters,
}

/// An instance of `P` and its audio thread's side.
pub(crate) struct Glue<P: Plugin> {
    instance: Instance<P>,
    /// The processor, the first channel's where each has its own.
    audio: AudioSlot<P::Processor>,
    /// The further channels', where each has a processor of its own; none in the plugin's own layouts. For a plugin
    /// that allows it, whoever changes or runs the processors holds it, `audio`'s among them, so that a block, a
    /// change and an event reach every channel or none; the audio thread takes it without waiting.
    further: Mutex<Option<FurtherChannels<P::Processor>>>,
    offline: AtomicBool,
    /// The instance is an AudioSuite plugin's, whose clips are processed without playback.
    audiosuite: AtomicBool,
    /// The main input set up is apart from the channels processed in place.
    apart: AtomicBool,
    /// An event was pushed for the next block.
    events_held: AtomicBool,
    note_ids: NoteIds,
    /// The messages mapped to parameters; for no parameter where the plugin takes no notes and MIDI.
    midi_maps: MidiMaps,
    /// The last call on the audio thread processed a block, whose events are the ones sent: one that processed none
    /// sent none, though the processor still holds the last block's.
    processed: AtomicBool,
    /// What reads the host's packets and writes those of each of the plugin's MIDI outputs, which the audio thread
    /// takes without waiting: a reset clears it. The reader is a plugin's that takes notes and MIDI.
    packets: Mutex<(Option<PacketReader>, Box<[PacketWriter]>)>,
    /// The analysis, once a run asked for it.
    analysis: RefCell<Option<Box<dyn Analysis>>>,
    /// The analysis was told of a preview, and not of its end.
    analysis_previews: AtomicBool,
    /// A run of the analysis is under way.
    analysis_running: AtomicBool,
    /// A run of the analysis is under way that has rendered nothing since it began or since a clip was last analysed.
    analysis_unended: AtomicBool,
    /// The parameters as the host has them, which the curves are drawn and the equalizer's bands given for.
    curved: Parameters,
}

impl<P: Plugin> Glue<P> {
    pub(crate) fn new() -> Self {
        let glue = Self {
            instance: Instance::new(),
            audio: AudioSlot::default(),
            further: Mutex::new(None),
            offline: AtomicBool::new(false),
            audiosuite: AtomicBool::new(false),
            apart: AtomicBool::new(false),
            events_held: AtomicBool::new(false),
            note_ids: NoteIds::default(),
            midi_maps: MidiMaps::new(if P::MIDI_INPUT {
                P::PARAMETERS.len()
            } else {
                0
            }),
            processed: AtomicBool::new(false),
            packets: Mutex::new((
                P::MIDI_INPUT.then(PacketReader::new),
                wrapper::midi_outputs::<P>()
                    .iter()
                    .map(|_| PacketWriter::default())
                    .collect(),
            )),
            analysis: RefCell::new(None),
            analysis_previews: AtomicBool::new(false),
            analysis_running: AtomicBool::new(false),
            analysis_unended: AtomicBool::new(false),
            curved: Parameters::new(P::PARAMETERS),
        };
        glue.follow_instance();
        glue
    }

    /// Has the curves drawn for the parameters as the instance has them.
    fn follow_instance(&self) {
        for index in 0..self.curved.count() {
            self.curved
                .set_normalized(index, self.instance.parameters.normalized(index));
        }
    }

    /// `curved`, with the hidden parameters, of which a host has none to give (`set_curve_parameter`), as the instance
    /// has them now.
    fn as_the_host_has_them(&self) -> &Parameters {
        for (index, parameter) in P::PARAMETERS.iter().enumerate() {
            if parameter.is_hidden() {
                self.curved
                    .set_normalized(index, self.instance.parameters.normalized(index));
            }
        }
        &self.curved
    }

    /// The further channels', once no block runs; off the audio thread.
    fn further(&self) -> MutexGuard<'_, Option<FurtherChannels<P::Processor>>> {
        self.further.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `with` on the further channels' processors, none where the channels do not each have one, without waiting:
    /// `None`, `with` not run, while another thread holds them, as it sets processing up or resets it.
    fn try_further<R>(
        &self,
        with: impl FnOnce(Option<&FurtherChannels<P::Processor>>) -> R,
    ) -> Option<R> {
        if !P::PROCESSOR_PER_CHANNEL {
            return Some(with(None));
        }
        let further = match self.further.try_lock() {
            Ok(further) => further,
            // A processor that panicked left the slots as they were.
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        Some(with(further.as_ref()))
    }

    /// On the audio thread: processes a block with `process`, given the processor and the parameters to run it with,
    /// and the channel it is of where each has its own, which it is called for in turn. Every channel starts from the
    /// values the parameters have before the block, and takes the block's changes through it on its own: the first the
    /// instance's parameters, and the others a copy. What became of the block, failed where any channel's processor
    /// failed; `None`, nothing processed, while another thread holds the processors. Allocates nothing.
    fn process_each(
        &self,
        mut process: impl FnMut(&AudioSlot<P::Processor>, &Parameters, Option<usize>) -> Outcome,
    ) -> Option<Outcome> {
        let parameters = &self.instance.parameters;
        self.try_further(|further| {
            let Some(further) = further else {
                return process(&self.audio, parameters, None);
            };
            further.before.copy_from(parameters);
            let mut outcome = process(&self.audio, parameters, Some(0));
            for (index, slot) in further.slots.iter().enumerate() {
                further.own.copy_from(&further.before);
                if process(slot, &further.own, Some(index + 1)) == Outcome::Failed {
                    outcome = Outcome::Failed;
                }
            }
            outcome
        })
    }

    /// Ends processing, notes the buses, the key and the processing to set up, and whether the plugin takes them.
    fn note_set_up(
        &self,
        sample_rate: f64,
        buses: Buses,
        key: Option<Layout>,
        max_frames: usize,
    ) -> bool {
        self.stop();
        if !(sample_rate >= 1.0 && sample_rate.is_finite())
            || !self.instance.set_buses(buses)
            || key.is_some_and(|key| !self.instance.set_key(key))
        {
            return false;
        }
        self.apart
            .store(buses.input() != buses.output(), Ordering::Release);
        self.instance.set_up(Processing {
            sample_rate,
            max_frames: max_frames.max(1),
            mode: self.mode(),
        });
        true
    }

    fn mode(&self) -> ProcessMode {
        if self.offline.load(Ordering::Acquire) {
            ProcessMode::Offline
        } else {
            ProcessMode::Realtime
        }
    }

    /// On the audio thread: sets the parameters the host maps to `event`'s message from its frame of the next block on,
    /// as its automation does, but one that changes the latency at once. Allocates nothing.
    fn move_mapped(&self, event: &Event<'_>) {
        let parameters = &self.instance.parameters;
        self.midi_maps
            .hear(&event.message, parameters, |index, normalized| {
                let frame = if self.changes_latency(index) {
                    0
                } else {
                    event.offset
                };
                self.change_at(index, frame, normalized);
            });
    }

    /// Notes what became of a call that processes a block.
    fn note_processed(&self, outcome: Outcome) {
        let processed = outcome != Outcome::NotProcessed;
        self.processed.store(processed, Ordering::Relaxed);
        if processed {
            self.midi_maps.settle();
        }
    }

    /// The transport a block is processed with, where the host gives `transport`. Pro Tools says an AudioSuite clip
    /// plays from a position that does not move, which is not where the clip is: a clip is processed without playback or
    /// a scrub, and starts over only as its pass does.
    fn block_transport(&self, transport: Transport) -> Transport {
        if self.audiosuite.load(Ordering::Acquire) {
            transport
                .with_playing(false)
                .with_scrubbing(false)
                .with_position(None)
                .with_beats(None)
                .with_bar_start(None)
                .with_bar_number(None)
                .with_scale(None)
        } else {
            transport
        }
    }
}

impl<P: Plugin> Glued for Glue<P> {
    fn parameters(&self) -> &Arc<Parameters> {
        &self.instance.parameters
    }

    fn refuse_bypass(&self) {
        self.instance.parameters.refuse_bypass();
        self.curved.refuse_bypass();
    }

    fn prepare(
        &self,
        sample_rate: f64,
        buses: Buses,
        key: Option<Layout>,
        max_frames: usize,
    ) -> bool {
        self.note_set_up(sample_rate, buses, key, max_frames) && self.restart()
    }

    fn prepare_per_channel(
        &self,
        sample_rate: f64,
        channels: usize,
        key: Option<Layout>,
        max_frames: usize,
    ) -> bool {
        if !P::PROCESSOR_PER_CHANNEL
            || !(2..=MAX_CHANNELS).contains(&channels)
            || !self.note_set_up(sample_rate, Buses::effect(Layout::Mono), key, max_frames)
        {
            return false;
        }
        *self.further() = Some(FurtherChannels {
            slots: (1..channels).map(|_| AudioSlot::default()).collect(),
            before: self.instance.parameters.snapshot(),
            own: self.instance.parameters.snapshot(),
        });
        let prepared = self.restart();
        if prepared {
            log::info!("each of the {channels} channels has a processor of its own");
        } else {
            self.stop();
        }
        prepared
    }

    fn restart(&self) -> bool {
        let count = self
            .further()
            .as_ref()
            .map_or(0, |further| further.slots.len());
        match self.instance.activate_channels(count) {
            Ok((first, others, _latency)) => {
                // Dropped once the audio thread may process again.
                let mut old = Vec::new();
                let mut held = self.further();
                self.audio.replace(first);
                if let Some(further) = held.as_mut() {
                    old = std::mem::replace(
                        &mut further.slots,
                        others
                            .into_iter()
                            .map(|active| {
                                let slot = AudioSlot::default();
                                slot.set(Some(active));
                                slot
                            })
                            .collect(),
                    );
                }
                drop(held);
                drop(old);
                true
            }
            Err(error) => {
                log::error!("{error}");
                false
            }
        }
    }

    fn stop(&self) {
        let mut further = self.further();
        self.audio.set(None);
        *further = None;
    }

    fn reset(&self) {
        let further = self.further();
        self.audio.reset();
        for slot in further.iter().flat_map(|further| &further.slots) {
            slot.reset();
        }
        drop(further);
        let (reader, writers) = &mut *self.packets.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(reader) = reader {
            reader.clear();
        }
        for writer in writers {
            writer.clear();
        }
    }

    fn set_offline(&self, offline: bool) {
        self.offline.store(offline, Ordering::Release);
    }

    fn switch_offline(&self, offline: bool) -> bool {
        if self.audiosuite.load(Ordering::Acquire)
            || self.offline.swap(offline, Ordering::AcqRel) == offline
        {
            return false;
        }
        let Some(processing) = self.instance.prepared().processing else {
            return false;
        };
        self.instance.set_up(Processing {
            mode: self.mode(),
            ..processing
        });
        self.restart()
    }

    fn set_track(&self, track: &Track) {
        self.instance.plugin.set_track(track);
    }

    fn set_host(&self, host: &Host) {
        self.instance.plugin.set_host(host);
    }

    fn set_project(&self, project: &Project) {
        self.instance.plugin.set_project(project);
    }

    fn set_role(&self, role: Role) {
        log::info!("the host made an instance of role {role:?}");
        if wrapper::renders_offline(role) {
            self.audiosuite.store(true, Ordering::Release);
            self.set_offline(true);
        }
        self.instance.set_role(role);
    }

    fn set_preview(&self, previewing: bool, analysis: bool) {
        self.instance.set_preview(previewing);
        if analysis
            && self.analysis_previews.swap(previewing, Ordering::AcqRel) != previewing
            && let Some(analysis) = self.analysis().as_mut()
        {
            analysis.set_preview(previewing);
        }
    }

    fn change_at(&self, index: usize, frame: usize, normalized: f64) {
        let parameters = &self.instance.parameters;
        // At once, the change is among the values every channel starts the next block from, and leaves the processors
        // alone, so that one on another thread never keeps a block from being processed.
        let held = (frame > 0)
            .then(|| {
                self.try_further(|further| {
                    self.audio.change_at(parameters, index, frame, normalized);
                    if let Some(further) = further {
                        for slot in &further.slots {
                            slot.change_at(&further.own, index, frame, normalized);
                        }
                    }
                })
            })
            .flatten();
        if held.is_none() {
            wrapper::set_by_host(parameters, index, normalized);
        }
    }

    fn apply_changes(&self) {
        self.processed.store(false, Ordering::Relaxed);
        self.try_further(|further| {
            self.audio.apply_changes(&self.instance.parameters);
            if let Some(further) = further {
                for slot in &further.slots {
                    slot.apply_changes(&further.own);
                }
            }
        });
        self.midi_maps.settle();
    }

    fn push_event(&self, event: Event<'_>) -> bool {
        self.move_mapped(&event);
        let taken = self
            .try_further(|further| {
                let taken = self.audio.push_event(event);
                for slot in further.iter().flat_map(|further| &further.slots) {
                    slot.push_event(event);
                }
                taken
            })
            .unwrap_or(false);
        if taken {
            self.events_held.store(true, Ordering::Relaxed);
        }
        taken
    }

    fn midi_maps(&self) -> &MidiMaps {
        &self.midi_maps
    }

    fn note_ids(&self) -> &NoteIds {
        &self.note_ids
    }

    fn take_events_held(&self) -> bool {
        self.events_held.swap(false, Ordering::Relaxed)
    }

    fn sidechain(&self) -> bool {
        P::SIDECHAIN
    }

    fn hold_key(&self, key: Option<&[&[f32]]>) {
        self.audio.hold_key(key);
    }

    fn process(&self, frames: usize, channels: &mut [&mut [f32]], transport: Transport) -> Outcome {
        let (transport, mode) = (self.block_transport(transport), self.mode());
        let outcome = self.process_each(|slot, parameters, channel| {
            let channels = match channel {
                Some(channel) => channels.get_mut(channel..=channel).unwrap_or_default(),
                None => &mut *channels,
            };
            slot.process_frames(frames, channels, parameters, transport, mode)
        });
        let outcome = outcome.unwrap_or_else(|| {
            for channel in channels {
                channel.fill(0.0);
            }
            Outcome::NotProcessed
        });
        self.note_processed(outcome);
        outcome
    }

    fn scans_clips(&self) -> bool {
        P::SCANS_CLIPS
    }

    fn scan_clip(&self, channels: &[&[f32]], key: Option<&[&[f32]]>) -> bool {
        self.audio.scan_clip(channels, key)
    }

    unsafe fn process_host(
        &self,
        frames: usize,
        buffers: HostBuffers<'_>,
        transport: Transport,
    ) -> Outcome {
        let (transport, mode) = (self.block_transport(transport), self.mode());
        let outcome = self.process_each(|slot, parameters, channel| {
            let buffers = match channel {
                Some(channel) => HostBuffers {
                    inputs: buffers.inputs.get(channel..=channel).unwrap_or_default(),
                    outputs: buffers.outputs.get(channel..=channel).unwrap_or_default(),
                    ..buffers
                },
                None => buffers,
            };
            // SAFETY: the caller passes buffers as `AudioSlot::process_host` takes them, and a channel's are of them.
            unsafe { slot.process_host(frames, buffers, parameters, transport, mode) }
        });
        let outcome = outcome.unwrap_or_else(|| {
            for output in buffers
                .outputs
                .iter()
                .take_while(|output| !output.is_null())
            {
                // SAFETY: the caller passes `frames` writable samples in each output up to the first null one. A plugin
                // whose processors another thread may hold here has no auxiliary outputs.
                unsafe { output.write_bytes(0, frames) };
            }
            Outcome::NotProcessed
        });
        self.note_processed(outcome);
        outcome
    }

    fn output_midi(&self, output: usize, send: &mut dyn FnMut(usize, &[u8])) {
        if !self.processed.load(Ordering::Relaxed) {
            return;
        }
        self.audio.output_events(|events| {
            for event in events {
                if usize::from(event.output) != output {
                    continue;
                }
                match event.message {
                    Message::SysEx(bytes) => send(event.offset, bytes),
                    message => {
                        if let Some(bytes) = to_midi(&message) {
                            send(event.offset, &bytes[..midi_length(bytes[0])]);
                        }
                    }
                }
            }
        });
    }

    fn push_packet(&self, offset: usize, words: [u32; 4]) {
        if let Ok(mut packets) = self.packets.try_lock()
            && let (Some(reader), _) = &mut *packets
        {
            reader.read(words, |message| {
                self.push_event(Event::new(offset, message));
            });
        }
    }

    fn output_packets(&self, output: usize, midi_2_0: bool, send: &mut dyn FnMut(usize, [u32; 4])) {
        if !self.processed.load(Ordering::Relaxed) {
            return;
        }
        let Ok(mut packets) = self.packets.try_lock() else {
            return;
        };
        let Some(writer) = packets.1.get_mut(output) else {
            return;
        };
        self.audio.output_events(|events| {
            for event in events {
                if usize::from(event.output) != output {
                    continue;
                }
                let give = |words| send(event.offset, words);
                if midi_2_0 {
                    writer.write(&event.message, give);
                } else {
                    wrapper::write_midi_1_0(&event.message, give);
                }
            }
        });
    }

    fn gain_reduction_level(&self) -> f32 {
        let reduction = self
            .try_further(|further| {
                further
                    .iter()
                    .flat_map(|further| &further.slots)
                    .map(AudioSlot::gain_reduction)
                    .fold(self.audio.gain_reduction(), f32::max)
            })
            .unwrap_or(0.0);
        wrapper::meter_level(MeterKind::CompressorReduction, reduction)
    }

    fn meter_levels(&self, levels: &mut [f32]) {
        let count = levels.len().min(P::METERS.len());
        let levels = &mut levels[..count];
        wrapper::rest_meters(P::METERS, levels);
        self.try_further(|further| {
            self.audio.meters(levels);
            for slot in further.iter().flat_map(|further| &further.slots) {
                let mut own = [0.0; MAX_METERS];
                wrapper::rest_meters(P::METERS, &mut own);
                slot.meters(&mut own);
                wrapper::join_meters(P::METERS, levels, &own);
            }
        });
        for (level, meter) in levels.iter_mut().zip(P::METERS) {
            *level = wrapper::meter_level(meter.kind(), *level);
        }
    }

    fn curve(&self, kind: CurveKind) -> Option<&'static Curve> {
        P::CURVES.iter().find(|curve| curve.kind() == kind)
    }

    fn set_curve_parameter(&self, index: usize, value: f64) {
        self.curved.set_normalized(index, value);
    }

    fn curve_values(&self, kind: CurveKind, inputs: &[f32], values: &mut [f32]) -> bool {
        self.instance
            .curve_values(kind, self.as_the_host_has_them(), inputs, values)
    }

    fn equalizer_band(&self, index: usize) -> Option<EqualizerBand> {
        self.instance
            .plugin
            .equalizer_band(index, self.as_the_host_has_them())
    }

    fn latency(&self) -> u32 {
        self.instance.latency()
    }

    fn update_latency(&self) -> bool {
        self.instance.update_latency()
    }

    fn restart_for_latency(&self) -> bool {
        if !self.instance.latency_changes() {
            return false;
        }
        let told = self.instance.latency();
        self.restart() && self.instance.latency() != told
    }

    fn changes_latency(&self, index: usize) -> bool {
        self.instance.changes_latency(index)
    }

    fn tail(&self) -> Tail {
        self.instance.tail()
    }

    fn noise_floor(&self) -> f64 {
        let level = self.instance.plugin.noise_floor(self.parameters());
        debug_assert!(
            level <= 0.0,
            "Plugin::noise_floor gave a level that is not one of at most 0 dBFS: {level}"
        );
        if level.is_nan() {
            return 0.0;
        }
        units::db_to_gain(f64::from(level.min(0.0)))
    }

    fn latency_before_set_up(&self, sample_rate: f64, buses: Buses) -> u32 {
        self.instance.latency_before_set_up(sample_rate, buses)
    }

    fn tail_before_set_up(&self, sample_rate: f64, layout: Layout) -> Tail {
        self.instance.tail_before_set_up(sample_rate, layout)
    }

    fn head_before_set_up(&self, sample_rate: f64, layout: Layout) -> u32 {
        self.instance.head_before_set_up(sample_rate, layout)
    }

    fn update_tail(&self) -> bool {
        self.instance.update_tail()
    }

    fn take_notices(&self) -> Notices {
        self.instance.take_notices()
    }

    fn parameter_names(&self, index: usize) -> Option<(Cow<'_, str>, Cow<'_, str>)> {
        self.instance.parameter_names(index)
    }

    fn aux_name(&self, direction: AuxDirection, index: usize) -> Option<Cow<'static, str>> {
        self.instance.aux_name(direction, index)
    }

    fn value_text(&self, index: usize, plain: f64, with_unit: bool) -> Option<ValueText> {
        self.instance.value_text(index, plain, with_unit)
    }

    fn parse_value(&self, index: usize, text: &str) -> Option<f64> {
        self.instance.parse_value(index, text)
    }

    fn take_edits(&self, host: &dyn HostEdits) {
        self.instance.take_edits(host);
    }

    fn main_thread_call(&self, host: &dyn Fn() -> Rc<dyn HostEdits>) -> Option<Box<dyn FnOnce()>> {
        self.instance.main_thread_call(host)
    }

    fn save(&self, kind: StateKind, plain: &dyn Fn(usize) -> f64) -> Vec<u8> {
        self.instance.save_at(kind, plain)
    }

    fn restore(&self, bytes: &[u8], kind: StateKind) -> Restored {
        let restored = self.instance.take_back(bytes, kind);
        if matches!(restored, Restored::Parameters(_)) {
            self.follow_instance();
        }
        restored
    }

    fn restore_known(&self, bytes: &[u8], kind: StateKind) -> Option<Restored> {
        let restored = self.instance.take_back_known(bytes, kind);
        if matches!(restored, Some(Restored::Parameters(_))) {
            self.follow_instance();
        }
        restored
    }

    fn matches_as_preset(&self, bytes: &[u8], plain: &dyn Fn(usize) -> f64) -> bool {
        self.instance.matches_as_preset_at(bytes, plain)
    }

    fn overview(&self) -> &'static [&'static str] {
        P::OVERVIEW
    }

    fn presets(&self) -> &'static [Preset] {
        P::PRESETS
    }

    fn apply_preset(&self, index: usize) -> bool {
        self.instance.apply_preset(index)
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        self.instance.plugin.editor()
    }

    fn editor_context(&self, host: Rc<dyn HostEdits>) -> EditorContext {
        self.instance.editor_context(host)
    }

    fn host_context(&self, host: Rc<dyn HostEdits>) {
        self.instance
            .plugin
            .host_context(self.instance.editor_context(host));
    }

    fn analysis_run(&self, begin: bool) {
        self.analysis_running.store(begin, Ordering::Release);
        self.analysis_unended.store(begin, Ordering::Release);
    }

    fn clip_analysed(&self) {
        // A host may analyse and render by turns within a run, each render after its own analysis: each such render
        // follows the analysis it renders with.
        if self.analysis_running.load(Ordering::Acquire) {
            self.analysis_unended.store(true, Ordering::Release);
        }
    }

    fn end_analysis(&self) {
        if self.analysis_unended.swap(false, Ordering::AcqRel)
            && let Some(analysis) = self.analysis().as_mut()
        {
            analysis.end_analysis();
        }
    }

    fn analysis(&self) -> RefMut<'_, Option<Box<dyn Analysis>>> {
        let mut analysis = self.analysis.borrow_mut();
        if analysis.is_none() {
            *analysis = self.instance.plugin.analysis();
        }
        analysis
    }

    fn layout_of(&self, channels: usize) -> Option<Layout> {
        self.instance.layout_of(channels)
    }

    fn layout(&self) -> Layout {
        self.instance.prepared().bus.layout
    }

    fn buses(&self) -> Buses {
        self.instance.prepared().bus.buses
    }

    fn input_apart(&self) -> bool {
        self.apart.load(Ordering::Acquire)
    }

    fn has_output(&self) -> bool {
        Shape::of::<P>().output
    }

    fn aux_buses(&self, input: bool) -> &'static [AuxBus] {
        if input { P::AUX_INPUTS } else { P::AUX_OUTPUTS }
    }
}

/// How many bytes the MIDI channel message of `status` has: two for a program change and a channel pressure, three for
/// the others.
fn midi_length(status: u8) -> usize {
    match status & 0xF0 {
        0xC0 | 0xD0 => 2,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use plugframe::{Block, Note, Parameter, PluginError, Range, Setup};

    use super::*;

    /// Leaves each block as it came, for each channel on its own.
    struct Apart;

    impl Processor for Apart {
        fn process(&mut self, _block: &mut Block<'_, '_>) {}

        fn reset(&mut self) {}
    }

    impl Plugin for Apart {
        const NAME: &'static str = "Apart";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[Parameter::new("on", "On", Range::Toggle, 0.0)];
        const LAYOUTS: &'static [Layout] = &[Layout::Mono];
        const PROCESSOR_PER_CHANNEL: bool = true;
        const MIDI_INPUT: bool = true;
        type Processor = Apart;

        fn new() -> Self {
            Apart
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Apart, PluginError> {
            Ok(Apart)
        }
    }

    #[test]
    fn while_another_thread_holds_the_processors_a_block_is_silence_and_a_change_is_taken_at_once()
    {
        let glue = Glue::<Apart>::new();
        assert!(glue.prepare_per_channel(48_000.0, 2, None, 4));
        let note = Event::new(0, Message::NoteOn(Note::new(0, 60, 1.0)));
        let play = || {
            let (mut left, mut right) = ([1.0f32; 4], [2.0f32; 4]);
            let outputs = [left.as_mut_ptr(), right.as_mut_ptr()];
            let buffers = HostBuffers {
                inputs: &outputs.map(<*mut f32>::cast_const),
                outputs: &outputs,
                ..HostBuffers::default()
            };
            // SAFETY: each buffer holds the block's 4 frames, and each input is its output's.
            let outcome = unsafe { glue.process_host(4, buffers, Transport::default()) };
            (outcome, left, right)
        };
        let held = glue.further();
        assert_eq!(play(), (Outcome::NotProcessed, [0.0; 4], [0.0; 4]));
        glue.change_at(0, 2, 1.0);
        assert_eq!(glue.parameters().normalized(0_usize), 1.0);
        assert!(!glue.push_event(note));
        drop(held);
        assert_eq!(play(), (Outcome::Processed, [1.0; 4], [2.0; 4]));
        assert!(glue.push_event(note));
    }
}
