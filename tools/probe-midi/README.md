# plugframe Probe MIDI

The MIDI probe is a MIDI effect, MIDI in and MIDI out with no audio, to check plugframe's MIDI effects in hosts and in
its bundle tests, not to learn from. It transposes notes by its Transpose, in semitones, and moves their expressions and
note offs with them; its Delay sends everything 64 or 256 samples later and tells the host that latency; its Echo sends
each note again 32 samples later, an octave up at half its velocity. Polyphonic pressure, an expression, moves with its
note. Controllers, channel pressure, pitch bend, program changes and system exclusive messages pass on at their offsets.
What the user plays live goes out as live, its echo too. It has two MIDI outputs, `Main` for all of that and `Dry`, on
which it sends what it takes as it came, as late as the rest, while its Dry is on. Bypassed, the host's events pass
delayed by the latency, and the notes the probe left playing end.

## Building

```sh
cargo plugframe bundle -p plugframe-probe-midi     # plugframe Probe MIDI.vst3 and .clap
cargo plugframe au -p plugframe-probe-midi         # macOS: plugframe Probe MIDI.component, an aumi
cargo plugframe aax -p plugframe-probe-midi        # with AAX_SDK_DIR: plugframe Probe MIDI.aaxplugin
```

Its bundle tests play it through plughost.

## Checks in a DAW

What the validators and plughost cannot show. Put the probe on a MIDI or instrument track before an instrument, and
play it from a keyboard or a MIDI clip.

Every host:

- Transpose: at +12 a held note sounds an octave up, and its note off ends it even when Transpose changes while it is
  held.
- Delay: at 64 and 256 samples, the probe reports that latency, and changing Delay during playback reports the new one;
  a host that compensates a MIDI plugin's latency keeps the instrument after the probe aligned with the other tracks.
- Echo: each note sounds again 32 samples later, an octave up and softer; a note held while Echo is turned on or off
  ends with its echo, or without one, as it started.
- Pass-through: the modulation wheel, pitch bend, channel pressure and sustain reach the instrument after the probe, at
  the times recorded; a SysEx dump (a synth's patch request, say) passes whole.
- Bypass: bypassed while notes are held, the held notes end, the Delay later, and nothing hangs; the notes played while
  bypassed pass untransposed.

Every host that offers a plugin's MIDI output to another track, with Transpose at +12 and Dry on:

- Both outputs: if the host lists a plugin's MIDI outputs apart, it lists two, `Main` and `Dry`. Two instrument tracks,
  one fed by each, play together: the one on `Main` an octave up, the one on `Dry` at the keys played.
- Main alone: with a track fed by `Main` and none by `Dry`, only the transposed notes sound, and none hangs.
- Dry alone: with a track fed by `Dry` and none by `Main`, only the notes as played sound; Dry turned off while a note
  is held lets it end with its note off, and the next note does not sound.
- One output shown: if the host offers one output, the transposed notes come out of it, and with Dry on, the notes as
  played either do not or come beside them; note which.

Pro Tools (AAX): the probe is a MIDI plugin on an instrument track's insert or its own; the instrument track after it
plays what it sends. No AudioSuite and no multi-mono.

- Outputs: a track's MIDI input menu lists `plugframe Probe MIDI Main` and `plugframe Probe MIDI Dry` while the probe is
  inserted, and each plays the track that picks it, as above.
- Chain: with the probe and an instrument on one instrument track, the instrument plays `Main` alone: at Transpose +12
  the notes sound an octave up, with Dry on as with Dry off.

Logic Pro (AU): the probe is in the MIDI FX slot; its output plays the track's instrument.

- Outputs: with Dry on, the track's instrument plays the transposed notes; if the notes as played sound too, Logic
  merges a MIDI plugin's outputs. If a track's Internal MIDI In menu shows the probe's outputs, each plays alone as
  above.

REAPER (VST3 and CLAP): on a track before an instrument, with the probe's MIDI output going to the track.

- Outputs: if the plugin's routing shows its MIDI outputs apart, each sent to a MIDI bus of its own plays a track of its
  own, as above, in VST3 and in CLAP.

Cubase (VST3): the probe is a MIDI insert's VST3 plugin. Before an instrument that takes note expressions, as the
instrument probe:

- Expressions: of two notes of one key that overlap, a tuning drawn on one as a note expression bends that note alone,
  and each ends at its own end.
