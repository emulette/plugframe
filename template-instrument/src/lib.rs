//! A sine instrument to start a plugin from: it plays the host's notes on up to 8 voices, each a sine at its key's
//! pitch and its velocity's level, rising in 5 ms as the note starts and falling in 50 ms as it ends, so that neither
//! clicks. Its editor has a slider for the volume and a check box for the host's bypass, which plugframe adds to every
//! plugin and which silences an instrument.
//!
//! Make the plugin yours first: its names, ids and codes, here and in the package's manifest, which must agree. Then
//! put your sound in place of the sine's, and your parameters and widgets beside it.

use std::f64::consts::TAU;

use plugframe::{
    Block, Buses, Editor, Layout, Message, Note, Param, Parameter, Parameters, Plugin, PluginError,
    Processor, Range, Setup, Smoothed, Tail, units,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_ui::egui::{self, Ui, vec2};
use plugframe_ui::{Frame, widgets};
use plugframe_vst3::Vst3Plugin;

/// The parameters, in the order hosts list them. A parameter's id is what sessions save: choose yours before the
/// plugin's first release and never change it after.
const PARAMETERS: [Parameter; 1] = [Parameter::new(
    "volume",
    "Volume",
    Range::Linear {
        min: -48.0,
        max: 0.0,
    },
    -12.0,
)
.with_unit("dB")];

/// The output's level in dB.
pub const VOLUME: Param<f64> = Param::new(&PARAMETERS, 0);
/// The host's bypass, which plugframe adds after the plugin's parameters.
pub const BYPASS: Param<bool> = Param::bypass(&PARAMETERS);

/// How many notes sound at once at most.
pub const VOICES: usize = 8;
/// MIDI's "all sound off", the controller by which a host silences a channel at once, as its panic does.
const ALL_SOUND_OFF: u8 = 120;
/// MIDI's "all notes off", the controller by which a host ends the notes of a channel.
const ALL_NOTES_OFF: u8 = 123;
/// How long a note takes to rise to its level.
pub const ATTACK_SECONDS: f64 = 0.005;
/// How long a note takes to fall silent once it ends.
pub const RELEASE_SECONDS: f64 = 0.05;
/// How long the volume takes to move to a new value.
pub const RAMP_SECONDS: f64 = 0.01;

/// The plugin. Name it as yours.
pub struct MyInstrument;

impl Plugin for MyInstrument {
    /// The plugin's name in hosts: the same as the manifest's `name`.
    const NAME: &'static str = "My Instrument";
    /// The vendor's name in hosts: the same as the manifest's `vendor`.
    const VENDOR: &'static str = "Example";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;
    /// The crate whose lines the log keeps: this one, named so that the binaries do not hold the type's full name for it.
    const LOG_CRATE: Option<&'static str> = Some(env!("CARGO_CRATE_NAME"));
    /// A stereo output and no input: an instrument. List more outputs to take more, as `Buses::instrument(Layout::Mono)`,
    /// each with an AAX `insert` id in the manifest.
    const BUSES: &'static [Buses] = &[Buses::instrument(Layout::Stereo)];
    /// The plugin takes the host's notes and MIDI, which each block gives.
    const MIDI_INPUT: bool = true;
    const VOICES: u32 = VOICES as u32;

    type Processor = MyInstrumentProcessor;

    fn new() -> Self {
        MyInstrument
    }

    /// Makes the processor on the host's main thread, before processing starts: allocate what your sound holds here.
    fn processor(
        &self,
        setup: &Setup,
        parameters: &Parameters,
    ) -> Result<MyInstrumentProcessor, PluginError> {
        Ok(MyInstrumentProcessor {
            voices: [Voice::default(); VOICES],
            started: 0,
            sample_rate: setup.sample_rate,
            volume: Smoothed::new(
                units::db_to_gain(parameters.value(VOLUME)) as f32,
                RAMP_SECONDS,
                setup.sample_rate,
            ),
        })
    }

    /// How long the plugin sounds on after its last note ends, so that a host that stops processing a silent
    /// instrument lets the release finish.
    fn tail(&self, setup: &Setup, _parameters: &Parameters) -> Tail {
        Tail::Samples((RELEASE_SECONDS * setup.sample_rate).ceil() as u32)
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        Some(Box::new(plugframe_ui::editor(
            vec2(320.0, 120.0),
            (),
            update,
        )))
    }
}

/// The editor's layout, drawn each frame: the widgets bound to a parameter reach the host as edits.
fn update(ui: &mut Ui, _state: &mut (), frame: &mut Frame<'_, ()>) {
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("My Instrument");
        widgets::slider(ui, frame, VOLUME);
        widgets::toggle(ui, frame, BYPASS);
    });
}

/// One voice: free, or playing a note.
#[derive(Clone, Copy, Default)]
struct Voice {
    /// The note it plays; `None` while free.
    note: Option<Note>,
    /// When the note started, among the voices' notes: the lowest is the oldest.
    started: u64,
    /// Where the sine is, 0 to 1, and how far it moves a sample.
    phase: f64,
    increment: f64,
    /// The level, 0 to 1, rising while the note is held and falling once it ends.
    level: f32,
    released: bool,
}

impl Voice {
    /// Whether the voice plays the note `note` names: by the host's id where both have one, or else by its key on its
    /// channel, as MIDI names notes.
    fn plays(&self, note: Note) -> bool {
        self.note.is_some_and(|own| match (note.id, own.id) {
            (Some(id), Some(own)) => id == own,
            _ => own.channel == note.channel && own.key == note.key,
        })
    }
}

/// The voices and the output's volume. It allocates nothing as it processes.
pub struct MyInstrumentProcessor {
    voices: [Voice; VOICES],
    /// How many notes started, which orders them by age.
    started: u64,
    sample_rate: f64,
    volume: Smoothed,
}

impl MyInstrumentProcessor {
    /// Plays what `message` says: notes, and MIDI's "all sound off" and "all notes off". Pitch bend, the other
    /// controllers and each note's expressions are yours to add.
    fn take(&mut self, message: Message<'_>) {
        match message {
            Message::NoteOn(note) => self.start(note),
            Message::NoteOff(note) => self.stop(note),
            Message::ControlChange {
                channel,
                controller: ALL_SOUND_OFF,
                ..
            } => {
                for voice in &mut self.voices {
                    if voice.note.is_some_and(|note| note.channel == channel) {
                        *voice = Voice::default();
                    }
                }
            }
            Message::ControlChange {
                channel,
                controller: ALL_NOTES_OFF,
                ..
            } => {
                for voice in &mut self.voices {
                    if voice.note.is_some_and(|note| note.channel == channel) {
                        voice.released = true;
                    }
                }
            }
            _ => {}
        }
    }

    /// Plays `note` on a free voice, or else on the voice of the note that started first among those released, or
    /// else among those held.
    fn start(&mut self, note: Note) {
        let voice = match self.voices.iter().position(|voice| voice.note.is_none()) {
            Some(free) => free,
            None => (0..VOICES)
                .min_by_key(|&voice| (!self.voices[voice].released, self.voices[voice].started))
                .unwrap_or(0),
        };
        self.started += 1;
        let frequency = units::key_to_hz(f64::from(note.key));
        // A voice taken from another note goes on from that note's phase and level, which softens the change.
        let Voice { phase, level, .. } = self.voices[voice];
        self.voices[voice] = Voice {
            note: Some(note),
            started: self.started,
            phase,
            increment: frequency / self.sample_rate,
            level,
            released: false,
        };
    }

    /// Releases the notes `note` names.
    fn stop(&mut self, note: Note) {
        for voice in &mut self.voices {
            if voice.plays(note) {
                voice.released = true;
            }
        }
    }
}

impl Processor for MyInstrumentProcessor {
    /// Processes a block on the audio thread, where nothing may allocate, lock, block or log: your sound goes here.
    /// The channels start silent; the notes and MIDI of the block come in order, each at its frame.
    fn process(&mut self, block: &mut Block<'_, '_>) {
        self.volume
            .set_target(units::db_to_gain(block.value(VOLUME)) as f32);
        let rise = (1.0 / (ATTACK_SECONDS * self.sample_rate)) as f32;
        let fall = (1.0 / (RELEASE_SECONDS * self.sample_rate)) as f32;
        let events = block.events();
        let mut events = events.iter().peekable();
        let frames = block.frames();
        let channels = block.channels();
        for frame in 0..frames {
            while let Some(event) = events.next_if(|event| event.offset <= frame) {
                self.take(event.message);
            }
            let mut sample = 0.0;
            for voice in &mut self.voices {
                let Some(note) = voice.note else {
                    continue;
                };
                if voice.released {
                    voice.level -= fall;
                    if voice.level <= 0.0 {
                        *voice = Voice::default();
                        continue;
                    }
                } else {
                    voice.level = (voice.level + rise).min(1.0);
                }
                sample += (voice.phase * TAU).sin() as f32 * voice.level * note.velocity;
                voice.phase = (voice.phase + voice.increment).fract();
            }
            let sample = sample * self.volume.advance();
            for channel in channels.iter_mut() {
                channel[frame] = sample;
            }
        }
        // The events past the last frame, as all those of a block of no frames, by which a host may end a note between
        // blocks.
        for event in events {
            self.take(event.message);
        }
    }

    /// Silences every voice, as the host asks when its next block does not follow on from the last.
    fn reset(&mut self) {
        self.voices = [Voice::default(); VOICES];
    }
}

impl Vst3Plugin for MyInstrument {
    /// The id VST3 hosts know the plugin by: four numbers of your own, made at random once and never changed. Do not
    /// keep this one, which every plugin made from the template would share.
    const CLASS_ID: [u32; 4] = [0x4D59_494E, 0x0000_0001, 0x2E3F_4C5D, 0x6A7B_8C9D];
    /// Where VST3 hosts list the plugin, in Steinberg's subcategories: `Instrument` and its kind, as `Instrument|Synth`
    /// or `Instrument|Sampler`.
    const SUBCATEGORIES: &'static str = "Instrument|Synth";
}

impl ClapPlugin for MyInstrument {
    /// The id CLAP hosts know the plugin by: a reverse domain name of your own, never changed.
    const ID: &'static str = "com.example.my-instrument";
    /// The line CLAP hosts show beside the name.
    const DESCRIPTION: &'static str = "An instrument to start a plugin from";
    /// What the plugin is, for hosts that sort by it; plugframe lists `instrument` itself.
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::SYNTHESIZER];
}

plugframe_vst3::export!(MyInstrument);
plugframe_clap::export!(MyInstrument);
plugframe_glue::export!(MyInstrument);

#[cfg(test)]
mod tests {
    use plugframe::testing::TestHost;
    use plugframe::{Event, Message, Note, PluginError, ProcessMode, Transport};

    use super::MyInstrument;

    const FRAMES: usize = 4_800;

    /// Plays a block of `frames` frames with `events`; whether it sounds.
    fn sounds(host: &TestHost<MyInstrument>, frames: usize, events: &[Event<'_>]) -> bool {
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        host.process_events(
            frames,
            &mut [&mut left, &mut right],
            None,
            events,
            Transport::default(),
        );
        left.iter().any(|&sample| sample != 0.0)
    }

    #[test]
    fn a_note_off_in_a_block_of_no_frames_ends_the_note() -> Result<(), PluginError> {
        let host = TestHost::<MyInstrument>::new();
        host.activate(48_000.0, FRAMES, ProcessMode::Realtime)?;
        assert!(sounds(
            &host,
            FRAMES,
            &[Event::new(0, Message::NoteOn(Note::new(0, 60, 1.0)))]
        ));
        sounds(
            &host,
            0,
            &[Event::new(0, Message::NoteOff(Note::new(0, 60, 0.0)))],
        );
        sounds(&host, FRAMES, &[]);
        assert!(!sounds(&host, FRAMES, &[]), "the release of 50 ms is over");
        Ok(())
    }

    #[test]
    fn all_sound_off_silences_the_channel_at_once() -> Result<(), PluginError> {
        let host = TestHost::<MyInstrument>::new();
        host.activate(48_000.0, FRAMES, ProcessMode::Realtime)?;
        assert!(sounds(
            &host,
            FRAMES,
            &[Event::new(0, Message::NoteOn(Note::new(0, 60, 1.0)))]
        ));
        let silence = Message::ControlChange {
            channel: 0,
            controller: super::ALL_SOUND_OFF,
            value: 0.0,
        };
        assert!(!sounds(&host, FRAMES, &[Event::new(0, silence)]));
        Ok(())
    }
}
