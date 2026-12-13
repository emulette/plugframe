# An instrument: a polyphonic synth

This example is an instrument: it has no audio input, and plays the notes the host gives it on up to 16 voices, each an
oscillator (sine, triangle or saw) through an attack and a release. A note's velocity sets its level, a channel's pitch
bend tunes its notes, and a note's own expressions change its gain, pan and tuning where the host gives them. The
example is about what makes a plugin an instrument: its buses and the manifest's kind, the notes and MIDI in each
block, voices that never allocate, and how each format and host gives them. It assumes you read
[the gain's how-to](../gain/README.md) and does not repeat it.

Code: [`src/lib.rs`](src/lib.rs) and [`src/voices.rs`](src/voices.rs). Manifest: [`Cargo.toml`](Cargo.toml). Tests:
[`tests/voices.rs`](tests/voices.rs) (the voices) and [`tests/it`](tests/it) (the bundles).

## 1. An instrument

A plugin is an effect until it lists the pairs of main input and output layouts it takes (`Plugin::BUSES`). An
instrument's pairs have an output alone, and it takes notes and MIDI:

```rust
const BUSES: &'static [Buses] = &[
    Buses::instrument(Layout::Stereo),
    Buses::instrument(Layout::Mono),
];
const MIDI_INPUT: bool = true;
const VOICES: u32 = 16;
```

The host picks one of the pairs, stereo where it does not ask, and `setup.layout` is the output's layout; `setup.input`
is `None`. A block's channels start silent, and the processor writes the sound into them. `VOICES` tells a CLAP host
how many notes the plugin plays at once, for those that show it.

VST3 and CLAP learn the kind from the buses: VST3 gets an output bus and an event input bus, and lists the plugin by
its `SUBCATEGORIES`, `Instrument|Synth`; CLAP gets an output port and a note input port, and plugframe lists the
`instrument` feature beside the plugin's own `synthesizer`. The Audio Unit and the AAX plugin are built by
`cargo plugframe`, which reads the kind from the manifest; it must be the kind the buses and MIDI make, or the bundle
refuses to load:

```toml
[package.metadata.plugframe]
name = "plugframe Synth"
bundle-id = "dev.plugframe.example.synth"
kind = "instrument"        # an AU music device (aumu), and an AAX instrument

[package.metadata.plugframe.aax]
category = "sw-generators" # where Pro Tools lists it
# ...

[package.metadata.plugframe.aax.layouts]   # the output's layouts, an id each
mono = { insert = "PfN1" }
stereo = { insert = "PfN2" }
```

An instrument has no AudioSuite plugin, so its layouts have insert ids alone, and it never runs in multi-mono.

## 2. Notes at their frames

`Block::events` gives the notes and MIDI of the block in order, each at its offset from the block's first frame. The
synth takes each as the frame it names comes, so a note starts on its sample whatever the block's size, and takes the
events left after the last frame too: a host may give a block of no frames, its events all past it, to end a note
between blocks, and a note off left untaken would leave the note playing.

```rust
let events = block.events();
let mut events = events.iter().peekable();
let frames = block.frames();
let channels = block.channels();
for frame in 0..frames {
    while let Some(event) = events.next_if(|event| event.offset <= frame) {
        self.take(event.message, &settings);
    }
    let (left, right) = self.voices.next(&settings);
    // ... into the channels, times the volume
}
for event in events {
    self.take(event.message, &settings);
}
```

`Message` is what an event says: a note on and off (`Note`: its channel, key, velocity 0 to 1, and the host's id for
it where the host gives one), a note's expression, a controller, channel pressure, pitch bend, a program change or
system exclusive data. `take` plays those the synth knows and lets the others go:

```rust
match message {
    Message::NoteOn(note) => self.voices.start(note, settings),
    Message::NoteOff(note) => self.voices.stop(note, settings),
    Message::Expression(change) => self.voices.express(change, settings),
    Message::PitchBend { channel, value } => self.voices.bend(channel, value, settings),
    Message::ControlChange { channel, controller: ALL_SOUND_OFF, .. } => self.voices.silence(channel),
    Message::ControlChange { channel, controller: ALL_NOTES_OFF, .. } => {
        self.voices.stop_all(channel, settings)
    }
    _ => {}
}
```

MIDI's "all notes off" (controller 123) releases the channel's notes as their note offs would; "all sound off"
(controller 120) silences them, released ones too, fading them out in 3 ms so that they do not click.

Where plugframe splits the host's block at a parameter's change within it, each part gets the events that fall in it,
their offsets from its own first frame.

## 3. Voices that never allocate

The processor runs on the audio thread, so its voices are made with it, on the main thread, as a fixed array; a note
takes a free voice, or else the voice of the oldest note in its release, or else of the oldest note held:

```rust
let voice = match self.voices.iter().position(|voice| voice.note.is_none()) {
    Some(free) => free,
    None => (0..VOICES)
        .min_by_key(|&voice| (self.voices[voice].held(), self.voices[voice].started))
        .unwrap_or(0),
};
```

The voice keeps its oscillator's phase and its level, which the new note's attack rises from, so the waveform goes on
from where it was. That softens taking a voice, though it is not free of clicks: the new note's velocity and pitch
still change the sound at once.

A note off ends the notes it names: the note of its id, where the host gives notes ids (VST3 and CLAP hosts may), or
else every note of its key on its channel, as MIDI names them. Ending one of two notes of a key held at once is then
possible where ids tell them apart. The voice falls to silence over the release and is free again.

## 4. Pitch bend and note expressions

The pitch bend is a channel's, -1 to 1, which the synth scales by its bend range, 2 semitones by default, and applies
to that channel's notes. Each format brings it its own way, and the processor sees the same `Message::PitchBend`:

- VST3 has no MIDI controller events. plugframe gives a VST3 plugin that takes MIDI 2,080 hidden parameters, the
  controllers, channel pressure and pitch bend of 16 channels (`IMidiMapping`), and turns their changes back into
  events before the processor sees them; a host that ignores VST3's hidden flag lists them with the plugin's own.
- CLAP, AU and AAX bring MIDI's pitch bend as it is.

A note's expressions (`Message::Expression`) change one note, or every note of a key: the synth applies the gain
(`Expression::Volume`), the pan (`Expression::Pan`) and the tuning in semitones (`Expression::Tuning`), and lets the
others go. VST3 hosts give them as note expressions, the seven plugframe lists for the host's note expression lanes, and
CLAP hosts as theirs; AU and AAX bring MIDI 1.0 alone, whose poly pressure is `Expression::Pressure`.

## 5. The release, the tail and the bypass

A note goes on sounding through its release after it ends, so the synth tells the host a tail of the release's length,
which a host that stops processing a silent instrument waits out:

```rust
fn tail(&self, setup: &Setup, parameters: &Parameters) -> Tail {
    Tail::Samples((parameters.value(RELEASE) / 1_000.0 * setup.sample_rate).ceil() as u32)
}
```

The host's bypass needs no code: bypassed, an instrument fades to silence while its processor keeps running, and the
notes it took are not heard. `reset` frees every voice, as the host asks when its next block does not follow on from
the last.

## 6. Build and check

From the workspace root, with cargo-plugframe installed:

```sh
cargo plugframe bundle -p plugframe-example-synth      # target/bundles/plugframe Synth.vst3 and .clap
cargo plugframe validate -p plugframe-example-synth    # Steinberg's validator, clap-validator, pluginval
cargo plugframe au -p plugframe-example-synth          # macOS: plugframe Synth.component, a music device
cargo plugframe validate-au -p plugframe-example-synth # macOS: auval and pluginval on the AU
cargo plugframe aax -p plugframe-example-synth         # with AAX_SDK_DIR: plugframe Synth.aaxplugin
plughost check "target/bundles/plugframe Synth.vst3"   # what a host sees, at six sample rates
cargo test -p plugframe-example-synth                  # the voices, then the bundles
```

The bundle tests play the VST3 and the CLAP plugin notes through plughost, as a host's track does: a note's frame,
pitch and velocity, its release, the pitch bend, and a note's tuning.

## 7. In a DAW

Copy a bundle into the system's plugin folder, as for any plugin, and load it where the DAW puts instruments:

- REAPER: the track's FX chain, as the first plugin, or Insert > Virtual instrument on new track. The track's MIDI
  items and its record input play it.
- Logic: a software instrument track's Instrument slot, under AU Instruments > plugframe.
- Pro Tools: an instrument track's insert, from the Instrument category of the AAX plugins.
- Cubase and Nuendo: an instrument track, or the rack.

Hosts differ in what they give an instrument beyond notes. plugframe sends a CLAP host no note end (`NOTE_END`) as a
voice falls silent, and its parameters take no modulation of a single note, so a CLAP host offers no polyphonic
modulation; an AU or AAX host gives MIDI 1.0 alone, without per-note expressions.
