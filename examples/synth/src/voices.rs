//! The synth's voices: a fixed number, made before processing starts, each playing one note through an oscillator and
//! an envelope. Nothing here allocates.

use std::f64::consts::TAU;

use plugframe::{Expression, Note, NoteExpression};

/// How many notes sound at once at most; a note past them takes the voice of the oldest released note, or else of the
/// oldest.
pub const VOICES: usize = 16;

/// How long MIDI's "all sound off" takes to fade the notes out, short enough to be at once and long enough not to click.
const SOUND_OFF_SECONDS: f64 = 0.003;

/// The MIDI channels, each with a pitch bend of its own.
const CHANNELS: usize = 16;

/// What a voice's oscillator plays, as the waveform parameter's choices list them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waveform {
    Sine,
    Triangle,
    Saw,
}

impl Waveform {
    /// The waveform of the parameter's choice `index`.
    pub fn of(index: usize) -> Waveform {
        match index {
            0 => Waveform::Sine,
            1 => Waveform::Triangle,
            _ => Waveform::Saw,
        }
    }

    /// The waveform at `phase`, 0 to 1, for an oscillator moving `increment` a sample: the saw's jump is smoothed over
    /// a sample on each side (PolyBLEP), so that it aliases less.
    fn sample(self, phase: f64, increment: f64) -> f32 {
        match self {
            Waveform::Sine => (phase * TAU).sin() as f32,
            Waveform::Triangle => (4.0 * (phase - 0.5).abs() - 1.0) as f32,
            Waveform::Saw => (2.0 * phase - 1.0 - poly_blep(phase, increment)) as f32,
        }
    }
}

/// The correction of a jump of 2 at phase 0, `t` the phase and `dt` the increment a sample.
fn poly_blep(t: f64, dt: f64) -> f64 {
    if t < dt {
        let t = t / dt;
        t + t - t * t - 1.0
    } else if t > 1.0 - dt {
        let t = (t - 1.0) / dt;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

/// What the voices play by, the parameters' values for the block.
#[derive(Debug, Clone, Copy)]
pub struct Settings {
    pub waveform: Waveform,
    /// The level an attack rises by a sample, 1 over its length.
    pub attack: f32,
    /// How many samples a release takes from the level it starts at.
    pub release: u32,
    /// How far a full pitch bend tunes, in semitones.
    pub bend_range: f32,
}

/// One voice: free, or playing a note.
#[derive(Debug, Clone, Copy, Default)]
struct Voice {
    /// The note it plays; `None` while free.
    note: Option<Note>,
    /// When the note started, among the voices' notes: the lowest is the oldest.
    started: u64,
    /// Where the oscillator is, 0 to 1, and how far it moves a sample.
    phase: f64,
    increment: f64,
    /// The envelope's level, 0 to 1.
    level: f32,
    /// How much the level falls a sample while the note is released, and for how many samples more; 0 while it is
    /// held.
    falling: f32,
    releasing: u32,
    /// The note's expressions: its gain, where it sits between the speakers and how far it is tuned off its key.
    gain: f32,
    pan: f32,
    tuning: f32,
}

impl Voice {
    /// Whether the voice plays the note `id`, or a note of `key` on `channel` where either has no id, as MIDI names
    /// notes.
    fn plays(&self, id: Option<u32>, channel: u8, key: u8) -> bool {
        self.note.is_some_and(|note| match (id, note.id) {
            (Some(id), Some(own)) => id == own,
            _ => note.channel == channel && note.key == key,
        })
    }

    fn held(&self) -> bool {
        self.note.is_some() && self.releasing == 0
    }

    /// Starts releasing a held note, its level falling to silence over `release` samples, at least one.
    fn release(&mut self, release: u32) {
        if self.held() {
            self.fade(release);
        }
    }

    /// Fades the note out within `samples` samples, at least one, held or already released.
    fn fade(&mut self, samples: u32) {
        let samples = samples.max(1);
        if self.note.is_some() && (self.releasing == 0 || self.releasing > samples) {
            self.releasing = samples;
            self.falling = self.level / samples as f32;
        }
    }

    /// Tunes the oscillator to the note's key, its tuning and the channel's `bend` of `bend_range` semitones.
    fn tune(&mut self, bend: f32, bend_range: f32, sample_rate: f64) {
        if let Some(note) = self.note {
            let semitones = f64::from(note.key) - 69.0 + f64::from(self.tuning + bend * bend_range);
            self.increment = 440.0 * 2f64.powf(semitones / 12.0) / sample_rate;
        }
    }

    /// The voice's next sample, its left and right; silence for a free voice, which a release ends as.
    fn next(&mut self, settings: &Settings) -> (f32, f32) {
        let Some(note) = self.note else {
            return (0.0, 0.0);
        };
        if self.releasing > 0 {
            self.releasing -= 1;
            if self.releasing == 0 {
                *self = Voice::default();
                return (0.0, 0.0);
            }
            self.level -= self.falling;
        } else {
            self.level = (self.level + settings.attack).min(1.0);
        }
        let sample = settings.waveform.sample(self.phase, self.increment)
            * self.level
            * note.velocity
            * self.gain;
        self.phase = (self.phase + self.increment).fract();
        // Centred, both speakers play the note whole; panned, the farther one plays less of it.
        let left = (2.0 * (1.0 - self.pan)).min(1.0);
        let right = (2.0 * self.pan).min(1.0);
        (sample * left, sample * right)
    }
}

/// The voices, and the pitch bend of each channel.
pub struct Voices {
    voices: [Voice; VOICES],
    bend: [f32; CHANNELS],
    /// How many notes started, which orders them by age.
    started: u64,
    sample_rate: f64,
}

impl Voices {
    /// Free voices, tuned at `sample_rate`.
    pub fn new(sample_rate: f64) -> Voices {
        Voices {
            voices: [Voice::default(); VOICES],
            bend: [0.0; CHANNELS],
            started: 0,
            sample_rate,
        }
    }

    /// Plays `note` on a free voice, or else on the voice of the note that started first among those released, or
    /// else among those held.
    pub fn start(&mut self, note: Note, settings: &Settings) {
        let voice = match self.voices.iter().position(|voice| voice.note.is_none()) {
            Some(free) => free,
            None => (0..VOICES)
                .min_by_key(|&voice| (self.voices[voice].held(), self.voices[voice].started))
                .unwrap_or(0),
        };
        self.started += 1;
        // A voice taken from another note keeps its oscillator's phase and its level, which the attack rises from, so
        // that the waveform goes on from where it was: that softens the change, which a new velocity can still make
        // audible.
        let Voice { level, phase, .. } = self.voices[voice];
        self.voices[voice] = Voice {
            note: Some(note),
            started: self.started,
            phase,
            level,
            gain: 1.0,
            pan: 0.5,
            ..Voice::default()
        };
        let bend = self.bend[usize::from(note.channel) % CHANNELS];
        self.voices[voice].tune(bend, settings.bend_range, self.sample_rate);
    }

    /// Releases the notes `note` names.
    pub fn stop(&mut self, note: Note, settings: &Settings) {
        for voice in &mut self.voices {
            if voice.plays(note.id, note.channel, note.key) {
                voice.release(settings.release);
            }
        }
    }

    /// Releases every note of `channel`, as MIDI's "all notes off" does.
    pub fn stop_all(&mut self, channel: u8, settings: &Settings) {
        for voice in &mut self.voices {
            if voice.note.is_some_and(|note| note.channel == channel) {
                voice.release(settings.release);
            }
        }
    }

    /// Fades every note of `channel` out within a few milliseconds, held or released, as MIDI's "all sound off" asks.
    pub fn silence(&mut self, channel: u8) {
        let samples = (SOUND_OFF_SECONDS * self.sample_rate).round() as u32;
        for voice in &mut self.voices {
            if voice.note.is_some_and(|note| note.channel == channel) {
                voice.fade(samples);
            }
        }
    }

    /// Changes the expression of the notes `change` names: their gain, pan and tuning; the other expressions do not
    /// change the synth's sound.
    pub fn express(&mut self, change: NoteExpression, settings: &Settings) {
        for voice in &mut self.voices {
            let Some(note) = voice.note else {
                continue;
            };
            if !voice.plays(change.id, change.channel, change.key) {
                continue;
            }
            match change.kind {
                Expression::Volume => voice.gain = change.value,
                Expression::Pan => voice.pan = change.value,
                Expression::Tuning => {
                    // The bend of the note's own channel, which an expression naming the note by its id need not give.
                    let bend = self.bend[usize::from(note.channel) % CHANNELS];
                    voice.tuning = change.value;
                    voice.tune(bend, settings.bend_range, self.sample_rate);
                }
                _ => {}
            }
        }
    }

    /// Bends `channel`'s notes by `value`, -1 to 1 of the bend range.
    pub fn bend(&mut self, channel: u8, value: f32, settings: &Settings) {
        let channel = usize::from(channel) % CHANNELS;
        self.bend[channel] = value;
        for voice in &mut self.voices {
            if voice
                .note
                .is_some_and(|note| usize::from(note.channel) == channel)
            {
                voice.tune(value, settings.bend_range, self.sample_rate);
            }
        }
    }

    /// Tunes every voice again, for a bend range that changed.
    pub fn retune(&mut self, settings: &Settings) {
        for voice in &mut self.voices {
            if let Some(note) = voice.note {
                let bend = self.bend[usize::from(note.channel) % CHANNELS];
                voice.tune(bend, settings.bend_range, self.sample_rate);
            }
        }
    }

    /// The voices' next sample, summed: left and right.
    pub fn next(&mut self, settings: &Settings) -> (f32, f32) {
        self.voices
            .iter_mut()
            .map(|voice| voice.next(settings))
            .fold((0.0, 0.0), |(left, right), (l, r)| (left + l, right + r))
    }

    /// Frees every voice and centres every bend.
    pub fn clear(&mut self) {
        *self = Voices::new(self.sample_rate);
    }
}
