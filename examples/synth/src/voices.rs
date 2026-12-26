//! The synth's voices: a fixed number, made before processing starts, each playing one note through an oscillator and
//! an envelope. Nothing here allocates past `Voices::new`.

use std::f64::consts::TAU;

use plugframe::voices::VoiceAllocator;
use plugframe::{Expression, Note, NoteExpression, units};

/// How many notes sound at once at most; a note past them takes another's voice (`VoiceAllocator::start`).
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

/// One voice's sound, that of the note it plays: silent while it is free.
#[derive(Debug, Clone, Copy, Default)]
struct Voice {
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
    /// Fades the note out within `samples` samples, at least one, held or already released.
    fn fade(&mut self, samples: u32) {
        let samples = samples.max(1);
        if self.releasing == 0 || self.releasing > samples {
            self.releasing = samples;
            self.falling = self.level / samples as f32;
        }
    }

    /// Tunes the oscillator to `note`'s key, its tuning and its channel's `bend` of `bend_range` semitones.
    fn tune(&mut self, note: Note, bend: f32, bend_range: f32, sample_rate: f64) {
        let key = f64::from(note.key) + f64::from(self.tuning + bend * bend_range);
        self.increment = units::key_to_hz(key) / sample_rate;
    }

    /// The next sample of `note`, its left and right; `None` once its release ended.
    fn next(&mut self, note: Note, settings: &Settings) -> Option<(f32, f32)> {
        if self.releasing > 0 {
            self.releasing -= 1;
            if self.releasing == 0 {
                return None;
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
        Some((sample * left, sample * right))
    }
}

/// The voices, which of them plays which note, and the pitch bend of each channel.
pub struct Voices {
    allocator: VoiceAllocator,
    voices: [Voice; VOICES],
    bend: [f32; CHANNELS],
    sample_rate: f64,
}

impl Voices {
    /// Free voices, tuned at `sample_rate`.
    pub fn new(sample_rate: f64) -> Voices {
        Voices {
            allocator: VoiceAllocator::new(VOICES),
            voices: [Voice::default(); VOICES],
            bend: [0.0; CHANNELS],
            sample_rate,
        }
    }

    /// Plays `note` on the voice the allocator gives it, free or taken from another note.
    pub fn start(&mut self, note: Note, settings: &Settings) {
        let voice = self.allocator.start(note).voice;
        // A voice taken from another note keeps its oscillator's phase and its level, which the attack rises from, so
        // that the waveform goes on from where it was: that softens the change, which a new velocity can still make
        // audible. A free one is silent, its level 0.
        let Voice { level, phase, .. } = self.voices[voice];
        self.voices[voice] = Voice {
            phase,
            level,
            gain: 1.0,
            pan: 0.5,
            ..Voice::default()
        };
        self.tune(voice, settings);
    }

    /// Releases the notes `note` names, or leaves them to the sustain pedal.
    pub fn stop(&mut self, note: Note, settings: &Settings) {
        let voices = &mut self.voices;
        self.allocator
            .stop(note, |voice| voices[voice].fade(settings.release));
    }

    /// Releases every note of `channel`, or leaves them to the sustain pedal, as MIDI's "all notes off" does.
    pub fn stop_all(&mut self, channel: u8, settings: &Settings) {
        let voices = &mut self.voices;
        self.allocator
            .stop_all(channel, |voice| voices[voice].fade(settings.release));
    }

    /// Puts `channel`'s sustain pedal down, or up, which releases the notes that ended while it was down.
    pub fn sustain(&mut self, channel: u8, down: bool, settings: &Settings) {
        let voices = &mut self.voices;
        self.allocator.sustain(channel, down, |voice| {
            voices[voice].fade(settings.release);
        });
    }

    /// Fades every note of `channel` out within a few milliseconds, held or released, as MIDI's "all sound off" asks.
    pub fn silence(&mut self, channel: u8) {
        let samples = (SOUND_OFF_SECONDS * self.sample_rate).round() as u32;
        let voices = &mut self.voices;
        self.allocator
            .silence(channel, |voice| voices[voice].fade(samples));
    }

    /// Changes the expression of the notes `change` names: their gain, pan and tuning; the other expressions do not
    /// change the synth's sound.
    pub fn express(&mut self, change: NoteExpression, settings: &Settings) {
        let voices = self
            .allocator
            .of_note(change.id, change.channel, change.key);
        for voice in voices {
            let sound = &mut self.voices[voice];
            match change.kind {
                Expression::Volume => sound.gain = change.value,
                Expression::Pan => sound.pan = change.value,
                Expression::Tuning => sound.tuning = change.value,
                _ => {}
            }
        }
        if change.kind == Expression::Tuning {
            self.retune(settings);
        }
    }

    /// Bends `channel`'s notes by `value`, -1 to 1 of the bend range.
    pub fn bend(&mut self, channel: u8, value: f32, settings: &Settings) {
        self.bend[usize::from(channel) % CHANNELS] = value;
        self.retune(settings);
    }

    /// Tunes every voice again, for a bend, a bend range or a note's tuning that changed.
    pub fn retune(&mut self, settings: &Settings) {
        for voice in 0..VOICES {
            self.tune(voice, settings);
        }
    }

    /// Tunes `voice` to the note it plays, if any.
    fn tune(&mut self, voice: usize, settings: &Settings) {
        if let Some(note) = self.allocator.note(voice) {
            let bend = self.bend[usize::from(note.channel) % CHANNELS];
            self.voices[voice].tune(note, bend, settings.bend_range, self.sample_rate);
        }
    }

    /// The voices' next sample, summed: left and right. A voice whose release ended is free again.
    pub fn next(&mut self, settings: &Settings) -> (f32, f32) {
        let mut sum = (0.0, 0.0);
        for (voice, sound) in self.voices.iter_mut().enumerate() {
            let Some(note) = self.allocator.note(voice) else {
                continue;
            };
            if let Some((left, right)) = sound.next(note, settings) {
                sum = (sum.0 + left, sum.1 + right);
            } else {
                *sound = Voice::default();
                self.allocator.free(voice);
            }
        }
        sum
    }

    /// Frees every voice, puts every pedal up and centres every bend.
    pub fn clear(&mut self) {
        self.allocator.clear();
        self.voices = [Voice::default(); VOICES];
        self.bend = [0.0; CHANNELS];
    }
}
