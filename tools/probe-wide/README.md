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

plugframe checks a plugin's parameters and presets as it builds, in steps that grow with how many there are, within
what the compiler's `long_running_const_eval` lint allows: the probe builds without allowing it, and the crate alone in
about as long as the MIDI probe's, 1.7 s each in a debug build without incremental compilation.

## Measurements

The measurements compare the probe with its 24 bands, 487 parameters, with the same probe built without them, of its 7
globals: the same buses, processing and notes. `PROBE_WIDE_BANDS` gives the probe that many bands as it builds, its
bundles and the measuring test alike:

```sh
cargo plugframe bundle --release -p plugframe-probe-wide
cargo test --release -p plugframe-probe-wide --test measure
PROBE_WIDE_BANDS=0 cargo plugframe bundle --release -p plugframe-probe-wide
PROBE_WIDE_BANDS=0 cargo test --release -p plugframe-probe-wide --test measure
```

The test refuses bundles of other bands than its own build's. It measures in each format through plughost, and in
plugframe's `TestHost`, in its own process: each time once to warm up, then 9 times, and prints the least and the
median. `plughost check`'s time is that of the command, once to warm up, then 5 times. Windows 11, release bundles; the
least, then the median. Two runs of the measurements minutes apart differed by up to a fifth.

| | VST3, 487 | VST3, 7 | CLAP, 487 | CLAP, 7 | AU |
| --- | --- | --- | --- | --- | --- |
| Found (a VST3 scan) | 52, 54 ms | 49, 51 ms | 0.1 ms | 0.1 ms | not measured (no macOS) |
| Found, loaded and prepared | 101, 104 ms | 99, 104 ms | 49, 52 ms | 42, 43 ms | not measured |
| Parameters listed | 2,568 in 1.1, 1.2 ms | 2,088 in 0.9, 1.0 ms | 488 in 0.2, 0.2 ms | 8 in 0.0 ms | not measured |
| State as plughost writes it | 9,063 bytes | 291 bytes | 9,043 bytes | 271 bytes | not measured |
| State restored | 4.3, 4.9 ms | 3.3, 3.6 ms | 1.0, 1.1 ms | 0.3, 0.4 ms | not measured |
| A block of 512 frames | 45, 47 µs | 45, 46 µs | 48, 50 µs | 36, 38 µs | not measured |
| A block of 512 frames, each parameter changed once in it | 248, 255 µs | 48, 52 µs | 168, 176 µs | 39, 45 µs | not measured |
| `plughost check` | 1,017, 1,055 ms | 843, 934 ms | 873, 890 ms | 798, 834 ms | not measured |

Saving the state takes 0.1 ms or less in each. VST3 hides 130 parameters a channel that map the host's controllers,
pressure and pitch bend (`IMidiMapping`), 2,080 in all, for every plugin that takes MIDI, with or without its bands. A
block's cost grows with the changes the host gives in it, not with the parameters the plugin has: the bands, unchanged,
cost a block no more than the run to run spread. In `TestHost`, which processes in this process without a host's
work, a block of 512 frames takes 10.8, 11.3 µs with the bands and 10.2, 10.5 µs without: the values plugframe copies
for each block cost no more than that spread either. Split 32 times, the most a block is split (`MAX_SPLITS`), by
changes at its first frames, it takes 15.6, 16.6 µs and 12.7, 12.9 µs.

AAX: the build's page table gives each parameter, the bypass among them, a page of its own, 488 pages, which Pro
Tools' control surfaces page through. The AAX Validator is not available here: the AAX plugin was built, not validated
or loaded.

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
