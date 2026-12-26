# plugframe Probe Mono

The mono probe is an effect of mono in and out alone that sets `Plugin::PROCESSOR_PER_CHANNEL`, to check in hosts and
in its bundle tests that its AU processes each channel of a stereo track on its own, not to learn from. Its Gain sets
the level, and with its Hold on it plays the highest sample its processor has had, a staircase that shows whose samples
the processor had.

## Building

```sh
cargo plugframe bundle -p plugframe-probe-mono     # plugframe Probe Mono.vst3 and .clap
cargo plugframe au -p plugframe-probe-mono         # macOS: plugframe Probe Mono.component
cargo plugframe aax -p plugframe-probe-mono        # with AAX_SDK_DIR: plugframe Probe Mono.aaxplugin
```

## Checks in a DAW

What the validators and the tests cannot show:

- Audacity (AU): on a stereo track whose channels differ, Apply with the Gain at -6 dB lowers both channels, and with
  Hold on each becomes a staircase of its own peaks.
- Logic Pro (AU): on a stereo track the plug-in is offered as Dual Mono, as any mono plug-in.
