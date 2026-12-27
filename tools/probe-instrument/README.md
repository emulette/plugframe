# plugframe Probe Instrument

The instrument probe is an instrument, notes in and audio out, to check plugframe's instruments in hosts and in its
bundle tests, not to learn from. It plays up to eight notes at once, or as many as its Voices has it, which it tells the
host, a new note past them taking the oldest's place. Notes of one key over each other end each by its id. Its Shape
plays each note as a sine at the note's pitch, or as a level that tells a test which notes play: the note's velocity
times `(key + tuning + 1) / 128`. Each note's volume and tuning expressions shape it, and its Gain all of it, from the
frame each comes at. A VST3 host lists the two and the probe's own, Note Gain, which is linked to Gain and sets the
note's own in its place. It reads MPE, in a zone the host's configuration message sets, or its MPE turned on: a lower
zone of 15 members. It takes a key, mono or stereo, which its Key set to Listen adds to the output. Its state holds a
level that multiplies the output. Its factory preset Soft plays levels at -18 dB and halves the level through the bytes
it keeps beside its values. The probe refuses a state saved while its Mark is on, before a parameter is set; Mark is not
automatable. Two MIDI controllers stand for what changes an instrument outside its editor, each turned on by a change to
64 or more from less: controller 85, Remote, sets the Gain to -3 dB as an edit the host is told of, a begin, a value and
an end, and controller 86, Quiet, sets the state's level to a quarter and tells the host the state changed. They are
controllers, not parameters, so that a host that sets the parameters, whether it processes or not, reads the values it
set. It plays three articulations of the orchestral ones MIDI 2.0 defines, and the nearest of them for any other: the
core sound in two variations, the second at half the first's level, and a short one, 0.1 seconds long at 48 kHz. Its
editor has the Gain, a keyboard of two octaves, whose notes start with the next block, and the names of the notes that
sound, the host's and its own. Its log, `~/Library/Logs/plugframe Probe Instrument/plugframe Probe Instrument.log` on
macOS and in the folders [the probe's README](../probe/README.md) names elsewhere, says of the last note started whether
the host gave it as played live and with which articulation, and which scale and which chord the host's track last gave
as events, as a root, C 0, and a bit for each semitone above it.

## Building

```sh
cargo plugframe bundle -p plugframe-probe-instrument     # plugframe Probe Instrument.vst3 and .clap
cargo plugframe au -p plugframe-probe-instrument         # macOS: plugframe Probe Instrument.component, an aumu
cargo plugframe aax -p plugframe-probe-instrument        # with AAX_SDK_DIR: plugframe Probe Instrument.aaxplugin
```

Its bundle tests play it after the MIDI probe too, whose bundles must be built: `cargo plugframe bundle -p
plugframe-probe-midi` and, on macOS, `cargo plugframe au -p plugframe-probe-midi`.
