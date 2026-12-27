# plugframe Probe Mono

The mono probe is an effect of mono in and out alone that sets `Plugin::PROCESSOR_PER_CHANNEL`, to check in hosts and
in its bundle tests that its AU processes each channel of a stereo track on its own, not to learn from. Its Gain sets
the level, and with its Hold on it plays the highest sample its processor has had, a staircase that shows whose samples
the processor had. It takes MIDI: controller 85, Remote, turned on by a change to 64 or more from less, sets the Gain to
-12 dB as an edit the host is told of. Its AU is an effect without MIDI (`au.kind = "effect"`), and Pro Tools runs it in
multi-mono (`multi-mono = true`).

## Building

```sh
cargo plugframe bundle -p plugframe-probe-mono     # plugframe Probe Mono.vst3 and .clap
cargo plugframe au -p plugframe-probe-mono         # macOS: plugframe Probe Mono.component, an aufx
cargo plugframe aax -p plugframe-probe-mono        # with AAX_SDK_DIR: plugframe Probe Mono.aaxplugin
```
