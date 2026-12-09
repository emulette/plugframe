# plugframe Probe Wide

The wide probe is a MIDI-controlled effect, audio in and out with notes in, to check plugframe's MIDI-controlled effects
and plugins of many parameters in hosts and in its bundle tests, and to measure what many parameters cost, not to learn
from. It takes a mono input to a stereo output, playing the input on both channels, or stereo to stereo in place; its
Gate set to Notes lets the input through only while a note is held, from the frame each note comes at; its Output is a
gain. Beside them it has 24 bands of 20 parameters each, an equalizer's with dynamics, 487 parameters in all, as many as
a full equalizer with dynamics: they change nothing of the sound. It has no AAX mono-to-stereo: AAX describes only
plugins whose input and output have one layout.

## Building

```sh
cargo plugframe bundle -p plugframe-probe-wide     # plugframe Probe Wide.vst3 and .clap
cargo plugframe au -p plugframe-probe-wide         # macOS: plugframe Probe Wide.component, an aumf
cargo plugframe aax -p plugframe-probe-wide        # with AAX_SDK_DIR: plugframe Probe Wide.aaxplugin
```

plugframe checks a plugin's parameters as it builds, each pair of ids against each other; past about 300 parameters
that takes the compiler longer than its `long_running_const_eval` lint allows, so the probe, and its test that builds
it in `TestHost`, allow the lint. It builds in about 11 s where the MIDI probe builds in 1.3 s.

## Measurements

`cargo test --release -p plugframe-probe-wide --test measure` measures it beside the instrument probe, of 4 parameters,
in each format through plughost, and in plugframe's `TestHost`; the instrument probe's bundles must be built too. It
prints what it measured, and judges nothing, as times depend on the machine. On Windows 11, release bundles, best of two
runs:

| | VST3 | CLAP |
| --- | --- | --- |
| Found, loaded and prepared | 81 ms (the instrument probe: 83 ms) | 34 ms (35 ms) |
| Parameters listed | 2,568, 2,080 of them hidden, in 1.1 ms | 488 in 0.3 ms |
| State as plughost writes it | 9,063 bytes, saved in 0.1 ms, restored in 4.1 ms | 9,043 bytes, 0.1 ms, 1.0 ms |
| A block of 512 frames | 40 µs (the instrument probe: 36 µs) | 38 µs (31 µs) |
| A block of 512 frames with every parameter changing once in it | 270 µs | 177 µs |
| `plughost check` | 1.1 to 1.9 s (the instrument probe: 1.1 to 1.6 s) | 1.2 to 2.2 s (0.9 to 1.3 s) |

VST3 hides 130 parameters a channel that map the host's controllers, pressure and pitch bend (`IMidiMapping`), 2,080 in
all, for every plugin that takes MIDI. In `TestHost`, which processes in this process without a host's work, a block of
512 frames takes 4.6 µs with one parameter and 10.0 µs with 487: what copying the values each block costs. Split 32
times, the most a block is split (`MAX_SPLITS`), by changes at its first frames, it takes 5.9 µs and 14.7 µs.

## Checks in a DAW

What the validators and plughost cannot show. Put the probe on an audio track and send it notes: a MIDI track routed to
it, or the track's own MIDI where the host gives an effect notes.

Every host:

- Mono to stereo: on a mono track the probe plays the input on both channels, the track stereo after it (REAPER,
  Logic); a host that keeps the track mono shows the probe's stereo layout among its own.
- Gate: set to Notes, the input sounds only while notes are held, starting and ending at the notes' recorded times,
  not at a block's start.
- In place: with the Gate off and notes coming, the input passes unchanged; a copy of the track with its polarity
  inverted nulls it.
- Parameters: the host lists all 487 under their bands' groups, its generic editor and automation lanes open without a
  pause, and a project saved with many of them changed opens with them as saved.
- Automation: forty band parameters automated within a block, and the Output after them, change the Output no later
  than at the 32nd change.

Pro Tools (AAX): a stereo insert taking MIDI from an instrument or MIDI track; a mono insert has no mono-to-stereo form.

Logic Pro (AU): an `aumf` on an audio track, its MIDI from the plugin's MIDI input in the track's header (Side Chain
menu's MIDI source); the parameter list shows every band.

REAPER (VST3 and CLAP): on a track whose MIDI comes from a send; the CLAP probe on a mono track keeps a stereo output
when REAPER asks for a mono input alone.
