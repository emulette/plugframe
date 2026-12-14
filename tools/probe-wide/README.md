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
plugframe's `TestHost`, and prints the least and the median of its runs. The bands cost a block no more than the spread
from run to run: a block's cost grows with the changes the host gives in it, not with the parameters the plugin has.

AAX: the build's page table gives each parameter, the bypass among them, a page of its own, 488 pages, and with
`group-pages = true` pages of 5, 6, 8 and 16 controls by the parameters' groups: the globals from the first page, each
band from a page of its own and on over the next where it is longer than the page, the master bypass on the last.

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
- Band Type, a choice of 6 in 24 slots: Logic's generic editor gives it a menu of the 6, as it gives Slope, and its
  automation steps from one choice to the next. A VST3, CLAP or AAX host gets it as 24 steps, and automation that
  reaches one past Notch reads as Notch: REAPER gives the VST3 probe a slider and a square envelope, and the CLAP probe
  a menu of the 24, Notch again for each of the 18 past it; Cubase's automation lane steps, and its value menu lists
  the 24 as REAPER's CLAP menu does.

Pro Tools (AAX): a stereo insert taking MIDI from an instrument or MIDI track; a mono insert has no mono-to-stereo form.
A control surface of 8 knobs shows the globals on its first page, then each band from a page of its own, its 20
controls over three pages, and the master bypass on the last page.

Logic Pro (AU): an `aumf` in a software instrument track's instrument slot (AU MIDI-controlled Effects), its notes the
track's and the audio it processes from the Side Chain menu; on an audio track's inserts it gets no notes. The
parameter list shows every band.

REAPER (VST3 and CLAP): on a track whose MIDI comes from a send; the CLAP probe on a mono track keeps a stereo output
when REAPER asks for a mono input alone.
