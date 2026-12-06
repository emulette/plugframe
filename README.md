# plugframe

plugframe builds VST3, CLAP, Audio Unit and AAX effects in Rust, with egui editors. One crate implements the plugin
once; plugframe's adapters give it to each format's hosts, and `cargo plugframe` builds, signs and validates its
bundles.

## Installation

plugframe 0.1.8 requires Rust 1.99 or newer. Supported platforms are macOS on Apple Silicon (`aarch64-apple-darwin`) and
Windows x64 (`x86_64-pc-windows-msvc`).

```toml
[dependencies]
plugframe = "0.1.8"
plugframe-vst3 = "0.1.8"
plugframe-clap = "0.1.8"
plugframe-glue = "0.1.8"  # Audio Unit and AAX
plugframe-ui = "0.1.8"    # an egui editor
```

Building the bundles needs `cargo plugframe` (`cargo install --locked cargo-plugframe --version 0.1.8`), and CMake for
the Audio Unit, the AAX plugin and the validators it builds; on macOS, Xcode, and on Windows, Visual Studio's C++ tools.
An AAX plugin also takes the AAX SDK, which developers download from Avid and plugframe does not include.

## Usage

A plugin is a library built as a `cdylib` and a `staticlib`. It implements `plugframe::Plugin` and `Processor`, then
`plugframe_vst3::Vst3Plugin` and `plugframe_clap::ClapPlugin` for the ids each format knows it by, and exports itself:

```rust
plugframe_vst3::export!(Gain);
plugframe_clap::export!(Gain);
plugframe_glue::export!(Gain);
```

Its manifest names the bundles and gives the codes the AU registry and Pro Tools know it by:

```toml
[package.metadata.plugframe]
name = "plugframe Gain"
bundle-id = "dev.plugframe.example.gain"

[package.metadata.plugframe.au]
subtype = "PfGn"
manufacturer = "Pfrm"
vendor = "plugframe"

[package.metadata.plugframe.aax]
manufacturer = "Pfrm"
product = "PfGn"
mono = "PfG1"
stereo = "PfG2"
vendor = "plugframe"
category = "effect"
```

```sh
cargo plugframe bundle      # target/bundles/<name>.vst3 and .clap, signed ad hoc on macOS
cargo plugframe validate    # Steinberg's VST3 validator, clap-validator and pluginval
cargo plugframe au          # macOS: <name>.component
cargo plugframe validate-au # macOS: auval and pluginval
cargo plugframe aax --aax-sdk <folder>   # <name>.aaxplugin
```

The manifest's `formats` chooses the VST3 and CLAP bundles, `copyright` is the one the bundles show, and `resources`
names files every bundle carries; each command passes `--features` and `--locked` to the package's build. `validate-au`
installs a copy of the AU in `~/Library/Audio/Plug-Ins/Components` while auval and pluginval run, as they find an AU
there by its codes: `<name> (validation).component`, which declares the manufacturer `PfVd`, so that a release of the
plugin installed with its own codes is not the one they check. The validators are built from their sources, and
pluginval downloaded and checked against a fixed SHA-256, the first time each is needed.

[`template`](https://github.com/emulette/plugframe/blob/v0.1.8/template/README.md) is an effect to start a plugin of your own from, with the start guide in its README. Each example
shows one idea, with a how-to beside its code:

- [`examples/gain`](https://github.com/emulette/plugframe/blob/v0.1.8/examples/gain/README.md): the first plugin to read: a parameter, a ramp, the bypass, an editor, the formats.
- [`examples/meter`](https://github.com/emulette/plugframe/blob/v0.1.8/examples/meter/README.md): work on a worker thread, an editor that draws when its data changes, a measurement
  kept in a project but not in a preset.
- [`examples/lookahead`](https://github.com/emulette/plugframe/blob/v0.1.8/examples/lookahead/README.md): a large latency that the user changes, blocks that do not follow on, a
  tail, the delayed input, a processing AudioSuite plugin.
- [`examples/analysis`](https://github.com/emulette/plugframe/blob/v0.1.8/examples/analysis/README.md): an analysis AudioSuite plugin in Pro Tools.
- [`examples/ducker`](https://github.com/emulette/plugframe/blob/v0.1.8/examples/ducker/README.md): a key input, another track's audio routed to the plugin, on an insert
  and in a processing AudioSuite plugin.
- [`examples/presets`](https://github.com/emulette/plugframe/blob/v0.1.8/examples/presets/README.md): factory presets, the user's default, the user's presets and an A/B comparison.
- [`examples/window`](https://github.com/emulette/plugframe/blob/v0.1.8/examples/window/README.md): the plugin's editor in an app's window of its own, which lists the files dropped
  on it.

A plugin's bundles carry its dependencies' code, whose licenses ask for their notices: generate them, for example with
cargo-about, and name the file in the manifest's `resources`, which `cargo plugframe` copies into every bundle. An Audio
Unit also carries Apple's AudioUnitSDK (Apache-2.0); an editor, egui's fonts (SIL Open Font License 1.1 and the Ubuntu
Font Licence 1.0) unless `plugframe-ui`'s `default-fonts` feature is off; and an AAX plugin, the AAX SDK's notice, which
`cargo plugframe aax` copies in itself.

## Capabilities and limits

- **Plugins:** effects with one main input and output, mono or stereo, and a key input if the plugin asks for one
  (`Plugin::SIDECHAIN`), processed in place on 32-bit samples. Other buses, instruments, notes and MIDI are not
  supported.
- **Formats:** VST3 and CLAP from one library; Audio Unit v2 on macOS; AAX on macOS and Windows as an insert, a
  processing AudioSuite plugin, and an analysis AudioSuite plugin for a plugin with an `Analysis`. An AAX plugin is
  checked with Avid's AAX Validator and Pro Tools Developer, which `cargo plugframe` does not run, and loads in
  commercial Pro Tools only once its distributor signs it with PACE.
- **Parameters:** typed handles (`Param<f64>`, `Param<i32>`, `Param<bool>`, `Param<usize>`) with linear, logarithmic
  and skewed ranges, steps, toggles and choices, units, text and groups. Automation within a block splits the block at
  each change, at most 32 times, in VST3, CLAP and AU; AAX applies a change at the start of its buffer. Two parameters
  hosts could not tell apart fail the build.
- **Latency and bypass:** latency and tail reach every format, and a parameter that changes the latency is not
  automatable. Every plugin gets a host bypass that plays the input delayed by the latency, crossfaded over 10 ms,
  while the processor keeps running and can read the same delayed input (`Block::delayed_input`).
- **State and presets:** the state is the parameters by id and whatever the plugin keeps beside them; a state from an
  older version restores the parameters it names. Factory presets show in VST3, CLAP and AU hosts' preset menus, not
  in AAX hosts. The editor takes and gives back the values presets hold (`Settings`), for user presets and A/B
  comparison, and Pro Tools' Compare follows `Plugin::state_matches`.
- **Processing:** a host's reset clears the processor without allocating, `Block::starts_over` marks a block that does
  not follow on from the last, and denormals flush to zero. A plugin with `Plugin::GAIN_REDUCTION_METER` shows its
  gain reduction in Pro Tools. `Smoothed`, `ring`, `Worker` and `state::compress` cover ramps, hand-off from the audio
  thread without allocating, and large states; `audit` counts allocations on the audio thread in tests, and
  `testing::TestHost` runs an instance in a plugin's tests. Each plugin logs to a file of its own.
- **Transport:** playing, recording, looping, position, tempo, quarter notes, bar start, time signature, loop range,
  timecode (VST3 and AAX) and the processing mode.
- **Editor:** egui drawn by Metal on macOS and Direct3D 11 on Windows, with widgets bound to parameters, resizing
  within limits, zoom, system menus and dialogs, windows beside the host's (`Frame::open_window`) and popups outside
  the editor (`Frame::open_popup`). An app opens the same editor in a window of its own (`EguiEditor::run`). On
  Windows a field shows the text an input method composes as it is composed, and on macOS it takes the text as the
  input method commits it.

The [API documentation](https://docs.rs/plugframe/0.1.8/plugframe/) gives the details of each, and
[llms.txt](https://github.com/emulette/plugframe/blob/v0.1.8/llms.txt) indexes it.

### Hosts

- **Pro Tools** gives sample and musical positions only during playback, and tells an AAX plugin whether it records
  from 2021.10 on. AudioSuite blocks neither play nor have a position, and each clip starts over; analysis runs are
  reported from 12.0 on, and the files of an AudioSuite plugin that reads ahead, as one with `analysis-renders` does,
  are not overwritten. It keeps one state for a session and a .tfx preset, so `Plugin::restore` gets a .tfx preset's
  bytes, a project's, as `StateKind::Preset`.
- **Logic Pro** says an Audio Unit is not recording while it records, compensates a new AU latency only once playback
  starts again, and gives an AU's key as many channels as its main input. It shows an AU editor in a window of another
  process, which `Frame::fit_size` cannot see around the editor and which shows empty for a moment as the editor opens.
- **REAPER** says a CLAP plugin is not recording while it records, and lists no CLAP factory presets.
- A VST3 host that gives no state type keeps the whole state in its presets, parameters excluded from presets among
  them. AU presets keep the whole state too, as REAPER restores an AU project as Logic Pro restores a preset.

## Crates

| Crate | Role |
|---|---|
| `plugframe` | The plugin API: parameters, the processor, state, presets, the bypass, the transport, the editor's context |
| `plugframe-vst3` | Exports a plugin as a VST3 plugin |
| `plugframe-clap` | Exports a plugin as a CLAP plugin |
| `plugframe-glue` | The C ABI and the C++ that build a plugin as an Audio Unit and an AAX plugin |
| `plugframe-ui` | An egui editor drawn by Metal and Direct3D 11, with widgets, system menus and dialogs |
| `cargo-plugframe` | `cargo plugframe`: builds, signs and validates the bundles |

## Development

`scripts/verify-macos.sh` and `scripts/verify-windows.ps1` run every check: the format validators and
[plughost](https://github.com/emulette/plughost)'s `plughost check` on the bundles, the bundle tests, which load them
with plughost to test what a host sees and hears, every other test, formatting, Clippy, documentation and dependency
checks. [`tools/probe`](https://github.com/emulette/plugframe/blob/v0.1.8/tools/probe/README.md) is a plugin with every feature, which the scripts check in every format, with the
checks to make in a DAW. [`fuzz`](https://github.com/emulette/plugframe/blob/v0.1.8/fuzz/README.md) fuzzes the parsers of what hosts and users hand a plugin.

## License

Licensed under either the [Apache License, Version 2.0](https://github.com/emulette/plugframe/blob/v0.1.8/LICENSE-APACHE) or the [MIT license](https://github.com/emulette/plugframe/blob/v0.1.8/LICENSE-MIT), at your
option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this project by you, as
defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
