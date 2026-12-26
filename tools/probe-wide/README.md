# plugframe Probe Wide

The wide probe is a MIDI-controlled effect, audio in and out with notes in, to check plugframe's MIDI-controlled effects
and plugins of many parameters in hosts and in its bundle tests, and to measure what many parameters cost, not to learn
from. It takes a mono input to a stereo output, playing the input on both channels, stereo to stereo in place, or stereo
to mono, playing the left alone; its Gate set to Notes lets the input through only while a note is held, from the frame
each note comes at; its Output is a gain. Beside them it has 24 bands of 20 parameters each, an equalizer's with
dynamics, 487 parameters in all, as many as a full equalizer with dynamics: they change nothing of the sound. Its AAX
manifest names the mono-to-stereo and the stereo-to-mono pair, each a version of its own.

## Building

```sh
cargo plugframe bundle -p plugframe-probe-wide     # plugframe Probe Wide.vst3 and .clap
cargo plugframe au -p plugframe-probe-wide         # macOS: plugframe Probe Wide.component, an aumf
cargo plugframe aax -p plugframe-probe-wide        # with AAX_SDK_DIR: plugframe Probe Wide.aaxplugin
```

plugframe checks a plugin's parameters and presets as it builds, in steps that grow with how many there are, within what
the compiler's `long_running_const_eval` lint allows: the probe builds without allowing it.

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
plugframe's `TestHost`, and prints the least and the median of its runs.

AAX: the build's page table gives each parameter, the bypass among them, a page of its own, 488 pages, and with
`group-pages = true` pages of 5, 6, 8 and 16 controls by the parameters' groups: the globals from the first page, each
band from a page of its own and on over the next where it is longer than the page, the master bypass on the last.

## Checks in a DAW

What the validators and plughost cannot show. Put the probe on an audio track and send it notes: a MIDI track routed to
it, or the track's own MIDI where the host gives an effect notes.

Every host:

- Mono to stereo: on a mono track the probe plays the input on both channels, the track stereo after it; a host that
  keeps the track mono shows the probe's stereo layout among its own.
- Gate: set to Notes, the input sounds only while notes are held, starting and ending at the notes' recorded times,
  not at a block's start.
- In place: with the Gate off and notes coming, the input passes unchanged; a copy of the track with its polarity
  inverted nulls it.
- Parameters: the host lists all 487 under their bands' groups, its generic editor and automation lanes open without a
  pause, and a project saved with many of them changed opens with them as saved.
- Automation: forty band parameters automated within a block, and the Output after them, change the Output no later
  than at the 32nd change.
- Band Type, a choice of 6 in 24 slots: an AU host gets it as a menu of the 6, as it gets Slope, and its automation
  steps from one choice to the next. A VST3, CLAP or AAX host gets it as 24 steps, and automation that reaches one past
  Notch reads as Notch; a host that lists the steps lists Notch again for each of the 18 past it.

Pro Tools (AAX): a stereo insert taking MIDI from an instrument or MIDI track. On a mono track the insert menu offers
the probe as mono/stereo, which plays the input on both channels, the track stereo after it. A control surface of 8 knobs shows the
globals on its first page, then each band from a page of its own, its 20 controls over three pages, and the master
bypass on the last page. On a stereo track the insert menu offers it as stereo/mono too:

- Bypass: in the stereo/mono version Pro Tools' Bypass button is off, and the automation menu lists no Master Bypass; in
  the stereo and the mono/stereo version both are there.
- A bypassed session: one saved with the stereo/mono version bypassed, by a build with plugframe 0.3.9 of the probe with
  this pair, opens with it processing: with the Output at -24 dB the input stays quiet.

Logic Pro (AU): an `aumf` in a software instrument track's instrument slot (AU MIDI-controlled Effects), its notes the
track's and the audio it processes from the Side Chain menu. The parameter list shows every band.

REAPER (VST3 and CLAP): on a track whose MIDI comes from a send; on a mono track the CLAP probe keeps a stereo output.
