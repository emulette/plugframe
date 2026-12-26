//! One instance as the C++ glue holds it, with the plugin's type erased, so that the C functions and the AU view need
//! not know it: only `plugframe_new`, which `export!` defines in the plugin's crate, does.

use std::borrow::Cow;
use std::cell::{RefCell, RefMut};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use plugframe::wrapper::{
    self, AudioSlot, HostBuffers, Instance, Notices, Outcome, PacketReader, PacketWriter,
    Processing, Restored, Shape, ValueText, to_midi,
};
use plugframe::{
    Analysis, AuxBus, Buses, Curve, CurveKind, Editor, EditorContext, Event, Host, HostEdits,
    Layout, Message, MeterKind, Parameters, Plugin, Preset, ProcessMode, Role, StateKind, Tail,
    Track, Transport,
};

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
    /// Tells the plugin what the instance is to its host; an AudioSuite one processes offline, without playback, from
    /// now.
    fn set_role(&self, role: Role);
    /// Sets the parameter at `index` to `normalized` from `frame` of the next block on, as a host's automation within a
    /// block does.
    fn change_at(&self, index: usize, frame: usize, normalized: f64);
    /// On the audio thread: sets the parameters as the changes held for the next block say, at once, for a call that
    /// processes no block.
    fn apply_changes(&self);
    /// On the audio thread, before `process`: gives the block the host's `event`, at its offset from the block's first
    /// frame; whether it was taken.
    fn push_event(&self, event: Event<'_>) -> bool;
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
    /// On the audio thread, after `process`: hands `send` each event the block sent that MIDI can say, in order, with
    /// its offset from the block's first frame and its bytes, a whole system exclusive message as one.
    fn output_midi(&self, send: &mut dyn FnMut(usize, &[u8]));
    /// On the audio thread, before `process`: gives the block the messages of the Universal MIDI Packet `words` hold,
    /// the ones past its length unread, at `offset` from the block's first frame.
    fn push_packet(&self, offset: usize, words: [u32; 4]);
    /// On the audio thread, after `process`: hands `send` each event the block sent that MIDI can say, in order, with
    /// its offset from the block's first frame, in Universal MIDI Packets of MIDI 2.0's messages if `midi_2_0`, and
    /// else of MIDI 1.0's.
    fn output_packets(&self, midi_2_0: bool, send: &mut dyn FnMut(usize, [u32; 4]));
    /// On the audio thread, after `process`: how far the processor lowered the gain over the block, as a host's
    /// meter takes it, from 0 to 1.
    fn gain_reduction_level(&self) -> f32;
    /// On the audio thread, after `process`: each of the plugin's meters over the block, as a host's meter takes it,
    /// from 0 to 1, into `levels`, as many as both have.
    fn meter_levels(&self, levels: &mut [f32]);
    /// The plugin's curve of `kind`, if it has one.
    fn curve(&self, kind: CurveKind) -> Option<&'static Curve>;
    /// Notes the normalized `value` the host has for the parameter at `index`, the host bypass's being the plugin's
    /// parameter count, which the curves are drawn for: the audio thread may take it later, or, while the host lets an
    /// idle insert rest, not until it plays.
    fn set_curve_parameter(&self, index: usize, value: f64);
    /// The plugin's curve of `kind` at each of `inputs`, into `values`, as many; whether the plugin has one.
    fn curve_values(&self, kind: CurveKind, inputs: &[f32], values: &mut [f32]) -> bool;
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
    /// The text hosts show for the value `plain` of the parameter at `index` (`Instance::value_text`).
    fn value_text(&self, index: usize, plain: f64, with_unit: bool) -> Option<ValueText>;
    /// The plain value of `text`, typed in the host for the parameter at `index` (`Instance::parse_value`).
    fn parse_value(&self, index: usize, text: &str) -> Option<f64>;
    /// On the host's main thread: tells `host` the edits the plugin made through its `ParameterEdits` since the last
    /// time.
    fn take_edits(&self, host: &dyn HostEdits);
    /// The instance's state for `kind`.
    fn save(&self, kind: StateKind) -> Vec<u8>;
    /// Takes back a saved state: what it changed.
    fn restore(&self, bytes: &[u8], kind: StateKind) -> Restored;
    /// Whether taking back a project's state as a preset would leave the instance's settings as they are.
    fn matches_as_preset(&self, bytes: &[u8]) -> bool;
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

/// An instance of `P` and its audio thread's side.
pub(crate) struct Glue<P: Plugin> {
    instance: Instance<P>,
    audio: AudioSlot<P::Processor>,
    offline: AtomicBool,
    /// The instance is an AudioSuite plugin's, whose clips are processed without playback.
    audiosuite: AtomicBool,
    /// The main input set up is apart from the channels processed in place.
    apart: AtomicBool,
    /// An event was pushed for the next block.
    events_held: AtomicBool,
    note_ids: NoteIds,
    /// The last call on the audio thread processed a block, whose events are the ones sent: one that processed none
    /// sent none, though the processor still holds the last block's.
    processed: AtomicBool,
    /// What reads the host's packets and writes the plugin's, which the audio thread takes without waiting: a reset
    /// clears it. The reader is a plugin's that takes notes and MIDI.
    packets: Mutex<(Option<PacketReader>, PacketWriter)>,
    /// The analysis, once a run asked for it.
    analysis: RefCell<Option<Box<dyn Analysis>>>,
    /// A run of the analysis is under way.
    analysis_running: AtomicBool,
    /// A run of the analysis is under way that has rendered nothing since it began or since a clip was last analysed.
    analysis_unended: AtomicBool,
    /// The parameters as the host has them, which the curves are drawn for; none for a plugin without a curve.
    curved: Option<Parameters>,
}

impl<P: Plugin> Glue<P> {
    pub(crate) fn new() -> Self {
        let glue = Self {
            instance: Instance::new(),
            audio: AudioSlot::default(),
            offline: AtomicBool::new(false),
            audiosuite: AtomicBool::new(false),
            apart: AtomicBool::new(false),
            events_held: AtomicBool::new(false),
            note_ids: NoteIds::default(),
            processed: AtomicBool::new(false),
            packets: Mutex::new((
                P::MIDI_INPUT.then(PacketReader::new),
                PacketWriter::default(),
            )),
            analysis: RefCell::new(None),
            analysis_running: AtomicBool::new(false),
            analysis_unended: AtomicBool::new(false),
            curved: (!P::CURVES.is_empty()).then(|| Parameters::new(P::PARAMETERS)),
        };
        glue.follow_instance();
        glue
    }

    /// Has the curves drawn for the parameters as the instance has them.
    fn follow_instance(&self) {
        let Some(curved) = &self.curved else {
            return;
        };
        for index in 0..curved.count() {
            curved.set_normalized(index, self.instance.parameters.normalized(index));
        }
    }

    fn mode(&self) -> ProcessMode {
        if self.offline.load(Ordering::Acquire) {
            ProcessMode::Offline
        } else {
            ProcessMode::Realtime
        }
    }

    /// The transport a block is processed with, where the host gives `transport`. Pro Tools says an AudioSuite clip
    /// plays from a position that does not move, which would start every block over: a clip is processed without
    /// playback or a scrub, and starts over only as its pass does.
    fn block_transport(&self, transport: Transport) -> Transport {
        if self.audiosuite.load(Ordering::Acquire) {
            transport
                .with_playing(false)
                .with_scrubbing(false)
                .with_position(None)
                .with_beats(None)
                .with_bar_start(None)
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
        if let Some(curved) = &self.curved {
            curved.refuse_bypass();
        }
    }

    fn prepare(
        &self,
        sample_rate: f64,
        buses: Buses,
        key: Option<Layout>,
        max_frames: usize,
    ) -> bool {
        self.audio.set(None);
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
        self.restart()
    }

    fn restart(&self) -> bool {
        match self.instance.activate() {
            Ok((active, _latency)) => {
                self.audio.replace(active);
                true
            }
            Err(error) => {
                log::error!("{error}");
                false
            }
        }
    }

    fn stop(&self) {
        self.audio.set(None);
    }

    fn reset(&self) {
        self.audio.reset();
        let (reader, writer) = &mut *self.packets.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(reader) = reader {
            reader.clear();
        }
        writer.clear();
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

    fn set_role(&self, role: Role) {
        log::info!("the host made an instance of role {role:?}");
        if wrapper::renders_offline(role) {
            self.audiosuite.store(true, Ordering::Release);
            self.set_offline(true);
        }
        self.instance.set_role(role);
    }

    fn change_at(&self, index: usize, frame: usize, normalized: f64) {
        self.audio
            .change_at(&self.instance.parameters, index, frame, normalized);
    }

    fn apply_changes(&self) {
        self.processed.store(false, Ordering::Relaxed);
        self.audio.apply_changes(&self.instance.parameters);
    }

    fn push_event(&self, event: Event<'_>) -> bool {
        let taken = self.audio.push_event(event);
        if taken {
            self.events_held.store(true, Ordering::Relaxed);
        }
        taken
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
        let outcome = self.audio.process_frames(
            frames,
            channels,
            &self.instance.parameters,
            self.block_transport(transport),
            self.mode(),
        );
        self.processed
            .store(outcome != Outcome::NotProcessed, Ordering::Relaxed);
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
        // SAFETY: the caller passes buffers as `AudioSlot::process_host` takes them.
        let outcome = unsafe {
            self.audio.process_host(
                frames,
                buffers,
                &self.instance.parameters,
                self.block_transport(transport),
                self.mode(),
            )
        };
        self.processed
            .store(outcome != Outcome::NotProcessed, Ordering::Relaxed);
        outcome
    }

    fn output_midi(&self, send: &mut dyn FnMut(usize, &[u8])) {
        if !self.processed.load(Ordering::Relaxed) {
            return;
        }
        self.audio.output_events(|events| {
            for event in events {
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

    fn output_packets(&self, midi_2_0: bool, send: &mut dyn FnMut(usize, [u32; 4])) {
        if !self.processed.load(Ordering::Relaxed) {
            return;
        }
        let Ok(mut packets) = self.packets.try_lock() else {
            return;
        };
        let (_, writer) = &mut *packets;
        self.audio.output_events(|events| {
            for event in events {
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
        wrapper::meter_level(MeterKind::CompressorReduction, self.audio.gain_reduction())
    }

    fn meter_levels(&self, levels: &mut [f32]) {
        let count = levels.len().min(P::METERS.len());
        let levels = &mut levels[..count];
        self.audio.meters(levels);
        for (level, meter) in levels.iter_mut().zip(P::METERS) {
            *level = wrapper::meter_level(meter.kind(), *level);
        }
    }

    fn curve(&self, kind: CurveKind) -> Option<&'static Curve> {
        P::CURVES.iter().find(|curve| curve.kind() == kind)
    }

    fn set_curve_parameter(&self, index: usize, value: f64) {
        if let Some(curved) = &self.curved {
            curved.set_normalized(index, value);
        }
    }

    fn curve_values(&self, kind: CurveKind, inputs: &[f32], values: &mut [f32]) -> bool {
        self.curved
            .as_ref()
            .is_some_and(|parameters| self.instance.curve_values(kind, parameters, inputs, values))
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

    fn value_text(&self, index: usize, plain: f64, with_unit: bool) -> Option<ValueText> {
        self.instance.value_text(index, plain, with_unit)
    }

    fn parse_value(&self, index: usize, text: &str) -> Option<f64> {
        self.instance.parse_value(index, text)
    }

    fn take_edits(&self, host: &dyn HostEdits) {
        self.instance.take_edits(host);
    }

    fn save(&self, kind: StateKind) -> Vec<u8> {
        self.instance.save(kind)
    }

    fn restore(&self, bytes: &[u8], kind: StateKind) -> Restored {
        let restored = self.instance.take_back(bytes, kind);
        if matches!(restored, Restored::Parameters(_)) {
            self.follow_instance();
        }
        restored
    }

    fn matches_as_preset(&self, bytes: &[u8]) -> bool {
        self.instance.matches_as_preset(bytes)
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
