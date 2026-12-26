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

## Checks in a DAW

What the validators and plughost cannot show. Put the probe on an instrument track and play it from a keyboard or a
MIDI clip.

Every host:

- Notes: each note sounds as a sine at its pitch, starting and ending at the times recorded, not at a block's start.
- Voices: nine notes held at once leave eight sounding, the first played silent; with Voices at 2, three leave two.
- Automation: the gain automated in steps shorter than the host's block changes the level where each step is drawn.
- Key: route a track to the probe's sidechain and set Key to Listen: the track's audio plays through the probe's
  output, beside its notes.
- Bypass: bypassed while notes are held, the probe falls silent, without a click.
- Played live (VST3 and CLAP, which alone tell it): a note played from a keyboard is live in the probe's log, where the
  host says so, and a clip's is not.
- Presets: the host's preset menu lists Soft, which plays levels at -18 dB and at half the level, quieter than the
  gain alone makes it.
- Remote: controller 85 sent to 127 from a MIDI track or a controller, the Gain moves to -3 dB, and the host records
  it as an edit: in its undo history, in the automation lane with the track in Touch or Latch.
- Quiet: controller 86 sent to 127, the output falls to a quarter, and the host marks the project as changed and not
  saved.
- Keyboard: in the editor a press on the keyboard plays its key, louder further down it, and a drag goes from key to
  key, one note at a time; leaving the keyboard ends the note, as does closing the editor by the host's shortcut amid a
  press. The keys of the notes a MIDI clip plays show as pressed while they sound, and Space still starts and stops the
  host's transport after a key was clicked. A CLAP host that lets the silent probe sleep plays the keys only once it
  wakes it.
- Mark: with Mark on, save the project and open it again; the probe refuses its state, and the host opens the project
  all the same, with the probe at its defaults or a message that it could not restore it.

Pro Tools (AAX): an instrument plugin on an instrument track, mono and stereo; the key is a sidechain input. No
AudioSuite and no multi-mono. Remote's edit, controller 85, reaches Pro Tools as a touch, a value and a release of the
Gain: it lights Compare, and with the track's automation in Touch or Latch it writes the Gain's lane. Quiet, controller
86, marks the session changed.

Cubase and Nuendo (VST3): the note expression inspector lists Volume, Tuning and Note Gain, and no other; a curve of
Note Gain reads in dB, as Gain does, and changes its note alone.

Cubase (VST3): with a chord track of C and C/E and a scale of C major on it, the log gives the chords as root 0 with
notes 0x091, the second with bass 4, and the scale as root 0 with notes 0xab5, as the playhead passes each.

Cubase and Nuendo (VST3), if the version sends the orchestral articulations of VST 3.8.1; the log says "with the
articulation" and the class, the kind and the variation of each note that has one:

- Articulations offered: the host shows two variations of the core's first kind and one short sound for the probe, and
  no other.
- Articulations played: notes given each of the three play held, held at half the level, and cut after a tenth of a
  second, each beside a note without one, which plays held; the log names each as the host does, `Core 0, variation 0`,
  `Core 0, variation 1` and `Short 0, variation 0`, and "without an articulation".
- Articulations the probe has not: if the host lets a note have another, as a trill, the note plays held, and the log
  names the one asked for.
- Two notes at once: two notes that start together with different articulations each play their own.
- If a note given an articulation is logged without one, note the host and its version: it may send it at another time
  than the note's.

An AU or a CLAP host that sends MIDI 2.0: if a track's notes carry an attribute of the articulation profile, the log
names it as above.

Logic Pro (AU): an instrument in the track's instrument slot; the Side Chain menu routes the key. With the track's MIDI
Mono Mode on, its pitch range at 48, the probe's MPE on and an MPE controller, two notes held bend each on its own.

An AU host with a MIDI Learn that asks the unit (`kAudioUnitProperty_HotMapParameterMIDIMapping`): learn a controller
for the Gain. Turned, it moves the Gain in the host's view and in the sound, still does once the project is saved and
opened again, and stays the Gain's as a preset is loaded.

REAPER (CLAP): an all-notes-off (the panic button) and a choke end the notes held, and REAPER lets the probe sleep only
once every note has ended.

Bitwig Studio (CLAP): a note's pitch expression from the note editor bends that note alone; a note off of its id alone
ends it. With an MPE controller and the probe's MPE on, two notes held bend each on its own. The voices Bitwig shows are
8, and follow Voices as it is turned; two clips' notes of one key over each other sound both, and each ends where its
own note does.

Only these hosts check the all-notes-off, the choke, the note off of an id alone and the sleep; only an AU host checks
the AU's Bypass and that it refuses Mark's state.
