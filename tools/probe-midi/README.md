# plugframe Probe MIDI

The MIDI probe is a MIDI effect, MIDI in and MIDI out with no audio, to check plugframe's MIDI effects in hosts and in
its bundle tests, not to learn from. It transposes notes by its Transpose, in semitones, and moves their expressions and
note offs with them; its Delay sends everything 64 or 256 samples later and tells the host that latency; its Echo sends
each note again 32 samples later, an octave up at half its velocity. Controllers, channel and polyphonic pressure,
pitch bend, program changes and system exclusive messages pass on at their offsets. Bypassed, the host's events pass
delayed by the latency, and the notes the probe left playing end.

## Building

```sh
cargo plugframe bundle -p plugframe-probe-midi     # plugframe Probe MIDI.vst3 and .clap
cargo plugframe au -p plugframe-probe-midi         # macOS: plugframe Probe MIDI.component, an aumi
cargo plugframe aax -p plugframe-probe-midi        # with AAX_SDK_DIR: plugframe Probe MIDI.aaxplugin
```

`plughost check` cannot check it: it asks for stereo main buses, which its VST3 and CLAP plugins have none of, and
for a stereo main input, which its AU, a MIDI processor (aumi), lacks. Its bundle tests play it through plughost
instead.

## Checks in a DAW

What the validators and plughost cannot show. Put the probe on a MIDI or instrument track before an instrument, and
play it from a keyboard or a MIDI clip.

Every host:

- Transpose: at +12 a held note sounds an octave up, and its note off ends it even when Transpose changes while it is
  held.
- Delay: at 64 and 256 samples, the instrument after the probe stays aligned with the other tracks: the host
  compensates the latency, and changing Delay during playback changes it. Pro Tools does not (below).
- Echo: each note sounds again 32 samples later, an octave up and softer; a note held while Echo is turned on or off
  ends with its echo, or without one, as it started.
- Pass-through: the modulation wheel, pitch bend, channel pressure and sustain reach the instrument after the probe, at
  the times recorded; a SysEx dump (a synth's patch request, say) passes whole.
- Bypass: bypassed while notes are held, the held notes end at once and nothing hangs; the notes played while bypassed
  pass untransposed.

Pro Tools (AAX): the probe is a MIDI plugin on an instrument track's insert or its own; the instrument track after it
plays what it sends. No AudioSuite and no multi-mono. Pro Tools does not compensate a MIDI plugin's latency: at a
Delay of 256 the instrument after the probe sounds 256 samples late, and the track's delay (dly) shows 0.

Logic Pro (AU): the probe is in the MIDI FX slot; its output plays the track's instrument.

REAPER (VST3 and CLAP): on a track before an instrument, with the probe's MIDI output going to the track; in CLAP,
note expressions (an MPE controller's pressure and pitch per note) follow the transposed note.

Cubase (VST3): the probe is a MIDI insert's VST3 plugin; program changes do not reach it, as Cubase gives a plugin
none in VST3.
