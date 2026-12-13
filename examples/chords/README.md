# A MIDI effect: chords

This example is a MIDI effect: it has no audio, takes the notes and MIDI the host gives it, and sends its own on to the
instrument after it. For each note it plays a chord of five kinds (major, minor, power, major 7th, minor 7th), the note
its root, and passes every other event on as it came. The example is about what makes a plugin a MIDI effect: its
buses and the manifest's kind, sending events at their frames, notes that end as they started, the bypass, and where
each format and host puts a MIDI effect. It assumes you read [the gain's how-to](../gain/README.md) and
[the synth's](../synth/README.md), and does not repeat them.

Code: [`src/lib.rs`](src/lib.rs). Manifest: [`Cargo.toml`](Cargo.toml). Tests: [`tests/notes.rs`](tests/notes.rs) (the
processing) and [`tests/it`](tests/it) (the bundles).

## 1. A MIDI effect

A MIDI effect's one pair of buses has no audio, in or out (`Buses::NONE`), and it takes and sends notes and MIDI:

```rust
const BUSES: &'static [Buses] = &[Buses::NONE];
const MIDI_INPUT: bool = true;
const MIDI_OUTPUT: bool = true;
```

A block then has no channels, and its length is `Block::frames` alone. VST3 gets event buses and no audio bus; CLAP a
note input and a note output and no audio port, and plugframe lists the `note-effect` feature. VST3 names no category of
MIDI effects, so the plugin lists itself as `Fx|Tools`. The manifest's kind builds the Audio Unit as a MIDI processor
(`aumi`) and the AAX plugin as a MIDI effect:

```toml
[package.metadata.plugframe]
name = "plugframe Chords"
bundle-id = "dev.plugframe.example.chords"
kind = "midi-effect"

[package.metadata.plugframe.aax]
category = "midi-effect"
# ...

[package.metadata.plugframe.aax.layouts]   # the layouts Pro Tools passes the track's audio through in
mono = { insert = "PfH1" }
stereo = { insert = "PfH2" }
```

An Audio Unit and an AAX plugin always have audio of their own: the AU's output is silent, and the AAX plugin passes
the track's audio through as it is, in each layout the manifest names.

## 2. Sending events

`Block::send` gives the host an event at its offset from the block's first frame. The chords answer each of the host's
notes at its own frame, with a note on for each key of the chord:

```rust
for event in block.events() {
    match event.message {
        Message::NoteOn(note) => {
            let chord = intervals(chosen);
            // ... keep the intervals this key started
            for key in keys(chord, note.key) {
                block.send(Event::new(event.offset, Message::NoteOn(at(note, key))));
            }
        }
        // ... note offs, expressions
        _ => {
            block.send(event);
        }
    }
}
```

A block has room for 4,096 events and 64 KiB of system exclusive data (`MAX_BLOCK_EVENTS`, `MAX_BLOCK_SYSEX`), made
before processing starts; `send` allocates nothing and drops an event past that room, returning false. The root keeps
the host's id for its note, so that the host's expressions and note off of that id still name it; the notes the chord
adds have none, and are named by their keys, as MIDI names notes. A key past MIDI's 127 is not played.

## 3. Ending what was started

The user may choose another chord while a note is held, so a note off cannot end the chord the parameter names now.
The processor keeps what each key of each channel started, in a table made with it: the intervals of its chords, a bit
each, and how many of its note ons have not ended. A key may be played again before it ends, as two notes of the same
key on the same channel, after the chord changed; it then holds the notes of both chords. Each note off ends the root,
by its id where the host gave one, and the key's last note off ends every note its chords added:

```rust
Message::NoteOff(note) => {
    block.send(event);
    let ended = self.held(note.channel, note.key).and_then(|held| {
        held.notes = held.notes.checked_sub(1)?;
        (held.notes == 0).then(|| std::mem::take(held).intervals)
    });
    for key in keys(ended.unwrap_or(0) & !1, note.key) {
        block.send(Event::new(offset, Message::NoteOff(at(note, key))));
    }
}
```

A note off of a note the processor did not see start passes on alone. All notes off and all sound off, controllers 123
and 120, pass on and forget what their channel's keys started: the instrument after the processor ends those notes
with no note off, and a key played after them starts its chord afresh. An expression of every note of a key, as MIDI's
poly pressure, reaches each note its chords started; one of a note's id reaches the root alone.

## 4. The bypass and a reset

The host's bypass needs no code: bypassed, the host's events pass on as they came, delayed by the plugin's latency,
which the chords have none of, and what the processor sends is not heard. As the bypass switches, and after a reset,
plugframe first ends the notes the processor left playing, so that no chord note hangs; `reset` forgets the chords
held.

## 5. Build and check

From the workspace root, with cargo-plugframe installed:

```sh
cargo plugframe bundle -p plugframe-example-chords      # target/bundles/plugframe Chords.vst3 and .clap
cargo plugframe validate -p plugframe-example-chords    # Steinberg's validator, clap-validator, pluginval
cargo plugframe au -p plugframe-example-chords          # macOS: plugframe Chords.component, a MIDI processor
cargo plugframe validate-au -p plugframe-example-chords # macOS: auval and pluginval on the AU
cargo plugframe aax -p plugframe-example-chords         # with AAX_SDK_DIR: plugframe Chords.aaxplugin
cargo test -p plugframe-example-chords                  # the processing, then the bundles
```

`plughost check` checks the VST3 and the CLAP plugin by the events they send; it asks an AU for a main audio input, which
a MIDI processor lacks. The bundle tests have plughost give the VST3 and the CLAP plugin notes and MIDI as a host's
track does and read what the plugin sends: a chord at its note's frame, its end, the events passed on, and the chords
playing the example synth in one chain, which needs the synth's bundles built too (`cargo plugframe bundle -p
plugframe-example-synth`).

clap-validator warns that it tried random configurations of the audio ports and none was accepted: a plugin without
audio takes none.

## 6. In a DAW

Copy a bundle into the system's plugin folder, as for any plugin, and load it before an instrument:

- REAPER: the instrument track's FX chain, above the instrument. REAPER passes each plugin's MIDI to the next.
- Logic: a software instrument track's MIDI FX slot, above its Instrument slot, under Audio Units > plugframe.
- Pro Tools (2024.3 and later): the MIDI plug-in menu of an instrument track's insert, above the instrument.

Each host decides which of its tracks offer MIDI effects, and some offer none of the plugin formats'.
