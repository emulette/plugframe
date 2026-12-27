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
