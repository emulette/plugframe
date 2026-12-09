# plugframe Probe Instrument

The instrument probe is an instrument, notes in and audio out, to check plugframe's instruments in hosts and in its
bundle tests, not to learn from. It plays up to eight notes at once, a new note past them taking the oldest's place. Its
Shape plays each note as a sine at the note's pitch, or as a level that tells a test which notes play: the note's
velocity times `(key + tuning + 1) / 128`. Each note's volume and tuning expressions shape it, and its Gain all of it,
from the frame each comes at. It takes a key, mono or stereo, which its Key set to Listen adds to the output. It has the
factory presets Soft and Refused, and a Mark, not automatable, that marks the state it saves: the probe refuses to take
a marked state back.

## Building

```sh
cargo plugframe bundle -p plugframe-probe-instrument     # plugframe Probe Instrument.vst3 and .clap
cargo plugframe au -p plugframe-probe-instrument         # macOS: plugframe Probe Instrument.component, an aumu
cargo plugframe aax -p plugframe-probe-instrument        # with AAX_SDK_DIR: plugframe Probe Instrument.aaxplugin
```

Its bundle tests play it after the MIDI probe too, whose bundles must be built: `cargo plugframe bundle -p
plugframe-probe-midi`.

## Checks in a DAW

What the validators and plughost cannot show. Put the probe on an instrument track and play it from a keyboard or a
MIDI clip.

Every host:

- Notes: each note sounds as a sine at its pitch, starting and ending at the times recorded, not at a block's start.
- Voices: nine notes held at once leave eight sounding, the first played silent.
- Automation: the gain automated in steps shorter than the host's block changes the level where each step is drawn.
- Key: route a track to the probe's sidechain and set Key to Listen: the track's audio plays through the probe's
  output, beside its notes.
- Bypass: bypassed while notes are held, the probe falls silent, without a click.
- Presets: the host's preset menu lists Soft and Refused, and each sets the gain.
- Mark: with Mark on, save the project and open it again; the probe refuses its state, and the host opens the project
  all the same, with the probe at its defaults or a message that it could not restore it.

Pro Tools (AAX): an instrument plugin on an instrument track, mono and stereo; the key is a sidechain input. No
AudioSuite and no multi-mono.

Logic Pro (AU): an instrument in the track's instrument slot; the Side Chain menu routes the key.

REAPER (CLAP): with an MPE controller, or the per-note pitch and pressure of a CLAP host, note expressions bend and
soften each note alone; an all-notes-off (the panic button) and a choke end the notes held, and REAPER lets the probe
sleep only once every note has ended.

Bitwig Studio (CLAP): a note's pitch expression from the note editor bends that note alone; a note off of its id alone
ends it.
