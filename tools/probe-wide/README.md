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
