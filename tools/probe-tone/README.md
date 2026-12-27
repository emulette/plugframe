# plugframe Probe Tone

The tone probe is an instrument that takes no notes and MIDI, to check in hosts and in its bundle tests what hosts make
of such a plugin, not to learn from. It plays a sine of 1 kHz at its Level, whatever the transport does. Its AU is a
generator (`au.kind = "generator"`).

## Building

```sh
cargo plugframe bundle -p plugframe-probe-tone     # plugframe Probe Tone.vst3 and .clap
cargo plugframe au -p plugframe-probe-tone         # macOS: plugframe Probe Tone.component, an augn
cargo plugframe aax -p plugframe-probe-tone        # with AAX_SDK_DIR: plugframe Probe Tone.aaxplugin
```
