# plugframe

plugframe builds VST3, CLAP, Audio Unit and AAX effects in Rust, with egui editors. One crate implements the plugin
once; plugframe's adapters give it to each format's hosts, and `cargo plugframe` builds, signs and validates its
bundles.

## Installation

plugframe 0.1.7 requires Rust 1.99 or newer. Supported platforms are macOS on Apple Silicon (`aarch64-apple-darwin`) and
Windows x64 (`x86_64-pc-windows-msvc`).

```toml
[dependencies]
plugframe = "0.1.7"
plugframe-vst3 = "0.1.7"
plugframe-clap = "0.1.7"
plugframe-glue = "0.1.7"  # Audio Unit and AAX
plugframe-ui = "0.1.7"    # an egui editor
```

Building the bundles takes `cargo plugframe` (`cargo install cargo-plugframe --version 0.1.7`), and CMake for the Audio
Unit, the AAX plugin and the validators it builds; on macOS, Xcode, and on Windows, Visual Studio's C++ tools. An AAX
plugin also takes the AAX SDK, which developers download from Avid and plugframe does not include.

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
names files every bundle carries; each command passes `--features` and `--locked` to cargo. `validate-au` installs a
copy of the AU in `~/Library/Audio/Plug-Ins/Components` while auval and pluginval run, as they find an AU there by its
codes: `<name> (validation).component`, which declares the manufacturer `PfVd`, so that a release of the plugin
installed with its own codes is not the one they check. The validators are built from their sources, and pluginval
downloaded and checked against a fixed SHA-256, the first time each is needed.

[`template`](https://github.com/emulette/plugframe/blob/v0.1.7/template/README.md) is an effect to start a plugin of your own from, with the start guide in its README. Each example
shows one idea, with a how-to beside its code:

- [`examples/gain`](https://github.com/emulette/plugframe/blob/v0.1.7/examples/gain/README.md): the first plugin to read: a parameter, a ramp, the bypass, an editor, the formats.
- [`examples/meter`](https://github.com/emulette/plugframe/blob/v0.1.7/examples/meter/README.md): work on a worker thread, an editor that draws when its data changes, a measurement
  kept in a project but not in a preset.
- [`examples/lookahead`](https://github.com/emulette/plugframe/blob/v0.1.7/examples/lookahead/README.md): a large latency that the user changes, blocks that do not follow on, a
  tail, the delayed input, a processing AudioSuite plugin.
- [`examples/analysis`](https://github.com/emulette/plugframe/blob/v0.1.7/examples/analysis/README.md): an analysis AudioSuite plugin in Pro Tools.
- [`examples/ducker`](https://github.com/emulette/plugframe/blob/v0.1.7/examples/ducker/README.md): a key input, another track's audio routed to the plugin, on an insert
  and in a processing AudioSuite plugin.
- [`examples/presets`](https://github.com/emulette/plugframe/blob/v0.1.7/examples/presets/README.md): factory presets, the user's default, the user's presets and an A/B comparison.
- [`examples/window`](https://github.com/emulette/plugframe/blob/v0.1.7/examples/window/README.md): the plugin's editor in an app's window of its own, which lists the files dropped
  on it.

A plugin's bundles carry its dependencies' code, whose licenses ask for their notices: generate them, for example with
cargo-about, and name the file in the manifest's `resources`, which `cargo plugframe` copies into every bundle. An Audio
Unit also carries Apple's AudioUnitSDK (Apache-2.0); an editor, egui's fonts (SIL Open Font License 1.1 and the Ubuntu
Font Licence 1.0) unless `plugframe-ui`'s `default-fonts` feature is off; and an AAX plugin, the AAX SDK's notice, which
`cargo plugframe aax` copies in itself.

## Capabilities and limits

**Plugins.** An effect with one main input and output, mono or stereo, and a key input if it asks for one, processed in
place on 32-bit samples. Not supported: other buses, instruments, notes and MIDI.

**Parameters.** Each is named by a typed handle (`Param<f64>`, `Param<i32>`, `Param<bool>`, `Param<usize>`) whose type
must fit its range: linear, logarithmic and skewed ranges, whole-number steps, toggles and choices, with units, text and
parsing, plugframe's or the plugin's own (`with_text`). A parameter's group (`with_group`) lists it in a VST3 unit, a
CLAP module or an Audio Unit clump; AAX hosts list the parameters without groups. A plugin two of whose parameters hosts could not tell apart (the
same id, ids that hash the same, or the id `bypass`) does not build. The processor reads each parameter once a block,
and a host's automation within a block splits the block at each change, so that the processor hears it from its frame
(VST3, CLAP and AU; an AAX plugin takes a change at the start of the buffer it is in); a block splits at most 32
times, and the changes past the last split take effect there. A new
instance's parameters start where the plugin's `initial_values` sets them, as a user's default preset gives them; a
host's reset of one goes to its declared default. AU hosts draw a logarithmic range logarithmic, and AAX maps every
continuous one through the plugin's taper; an AAX control surface shows a parameter's short name where its name does not
fit, and turns a continuous one in steps of its text's last decimal (at most 10,000).

**Latency and the bypass.** A parameter that changes the latency is not automatable, and changing it tells the host the
new latency, which the processor has at once. plugframe adds the host bypass to every plugin: the processor keeps
running, and while bypassed the output is the input delayed by the plugin's latency, crossfaded over 10 ms as the bypass
switches. The processor reads that delayed input too (`Block::delayed_input`), in step with its output, for a delta or a
gain match. Latency and tail are reported to every format.

**State and presets.** The state is the parameters by id and whatever the plugin keeps beside them; a state from an
older version of the plugin restores the parameters it names and leaves the rest at their defaults. A preset leaves out
the host bypass and parameters `excluded_from_presets` (a setting of the view rather than the sound). Factory presets
(`Plugin::PRESETS`) name values by parameter id: the editor applies one as the user's edits, and VST3, CLAP and AU hosts
list them in their preset menus (a VST3 plugin's program list, with a program change parameter after the bypass; a CLAP
plugin's preset-discovery provider; an AU's factory presets); AAX hosts do not see them. The editor takes the values
presets hold as `Settings` and gives them back as the user's edits, for presets of the user's own and an A/B
comparison. Pro Tools keeps one state for a session and a .tfx preset: an AAX plugin restores a .tfx preset as a
preset, leaving the bypass and the parameters excluded from presets as they are, so `Plugin::restore` gets a project's
bytes as `StateKind::Preset` and takes from them what a preset holds. A `Plugin::restore` that fails leaves the
parameters at the state's values, which the host is told in every format, and the host is told of the failure. Pro
Tools' Compare lights while the parameters presets hold or the plugin's settings differ from the state saved
(`Plugin::state_matches`).

**Processing.** A reset from the host (CLAP's, an AU's, a VST3 or CLAP host stopping processing) clears what the
processor holds, through `Processor::reset`, without allocating. `Block::starts_over` marks a block that does not follow
on from the last: the first after the processor was made or reset, playback starting, and a jump while playing, for
hosts that do not reset a plugin as playback starts, as Pro Tools does not. Denormals are flushed to zero while the
processor runs. A processor is made and dropped on the host's main thread, never in a process call, and may wait in
offline processing. A plugin with `Plugin::GAIN_REDUCTION_METER` gives after each block how far it lowered the gain
(`Processor::gain_reduction`), which an AAX plugin shows in Pro Tools' gain reduction meter; the other formats have no
such meter. A plugin with `Plugin::SIDECHAIN` takes a key input, which its processor reads as `Block::key`, in step with
the block: a mono or stereo auxiliary input in VST3, CLAP and AU, and Pro Tools' mono side-chain input in AAX; `None`
while the host gives no key, or silence where it keeps the input on without one. `Smoothed` ramps a value; `ring` and `Worker` hand blocks of samples, and `ring::queue`
records without them, from the audio thread to a worker thread without allocating or blocking; `state::compress` shrinks
a large state; `audit` counts allocations on the audio thread in a test binary; `testing::TestHost` holds an instance as
a host does, for a plugin's tests: set up, processed block by block with a transport and a key, its gain reduction, its
editor's context and its state. Each plugin logs to a file of its own, the lines of its crate and of the crates it names
in `Plugin::LOG_CRATES` from `info` up and other crates' warnings and errors.

**Transport.** Playing, recording, looping, position, tempo, the position in quarter notes, the bar's start, the time
signature, the loop's range, the timecode VST3 and AAX hosts give, and the processing mode (real time, prefetch,
offline). A block split to fit the processor's largest gets the position and beats moved on for each part.

**Editor.** An editor drawn with egui (`plugframe-ui`), by Metal on macOS and Direct3D 11 on Windows, in the host's
view. Widgets bound to a parameter (a slider along its taper, steps, a toggle, a choice's menu, the factory presets)
show its text and unit and reach the host as begin, perform and end. The editor asks the host for a new size, and learns
whether the host refused it or the user dragged it (`Frame::resize_refused`, `Frame::dragged`); within its limits
(`with_resize_limits`, changed while it runs with `Frame::set_resize_limits`) the user resizes it by its right and
bottom edges and the grip at its bottom right corner, which it draws over itself in every host, and by the window's
edges in a VST3 or CLAP host. It zooms (`Frame::set_zoom`), keeping its size and limits in points, and the instance
keeps the zoom while it lives, so each window opens as the last was left; it opens at a zoom the plugin kept
(`with_zoom`). It redraws when the host automates a parameter or when what it shows changed (`redraw_when`), opens the
system's menus and dialogs, and can have the processor start over (`reset_processor`). It knows the largest size that
fits the screen it is on (`Frame::fit_size`), and opens windows beside the host's window, as an About window
(`Frame::open_window`), which it or they can close (`Frame::close_window`), and popups outside its window that it
draws with egui, as menus of its own and their submenus (`Frame::open_popup`). In a host's view the keys reach the host,
except while a field is typed in or the editor takes them (`Frame::take_keys`), as for Esc to close a panel over it. Its
update is tested without a window (`Frame::detached`, with `plugframe::NoHost`). An app opens the same editor in a
window of its own (`EguiEditor::run`), which takes the keys and the files dropped on it; the app's menu bar, files and
bundle are the app's.

**Formats.** VST3 and CLAP from one library; Audio Unit v2 on macOS, linked with plugframe-glue's C++ and the
AudioUnitSDK it carries; AAX on macOS and Windows, as an insert and, given the manifest's AudioSuite ids, as a
processing AudioSuite plugin, each clip processed from a fresh start, with an analysis AudioSuite plugin for a plugin
with an `Analysis`. With the manifest's `analysis-renders = true`, the analysis AudioSuite plugin is the plugin's one
AudioSuite plugin instead, under its name: Analyze runs the `Analysis`, and Render runs the processor on each clip,
aligned with it. `Plugin::set_role` tells an AudioSuite or analysis instance what it is before it processes or opens
its editor. An analysis run is one Analyze, Render or preview: `Analysis::end_run` comes after its last pass, analysis or
render. An AAX instance gets its context outside the editor on the host's main thread (`Plugin::host_context`),
whose edits reach the host as the editor's do, as an analysis handing its result to an insert; `Analysis::end_run` tells
the analysis a run ended. VST3, CLAP and AU instances get no such context. The manifest gives the category Pro Tools
lists the plugin in, its shorter names, and the effect ids Pro Tools keeps its settings by. An AAX plugin is checked
with Avid's AAX Validator and Pro Tools Developer, which `cargo plugframe` does not run, and loads in commercial Pro
Tools only once its distributor signs it with PACE.

**Hosts.** Pro Tools gives the sample and musical positions only during playback, and tells an AAX plugin whether it
records from Pro Tools 2021.10 on. It says an AudioSuite clip plays, from a position that does not move: an AudioSuite
instance's blocks neither play nor have a position, and each clip starts over as its pass does. It tells an analysis
AudioSuite instance of its runs from Pro Tools 12.0 on, and does not overwrite the files of an AudioSuite plugin that
reads ahead, as one with `analysis-renders` does. Logic Pro says an Audio Unit is not recording while it records, and
compensates an AU's new latency only once playback starts again; it gives an AU's key as many channels as its main
input, a mono key on a mono track and a stereo one on a stereo track, whatever the track routed to it. REAPER says a
CLAP plugin is not recording while it records, and lists no CLAP plugin's factory presets, having no CLAP preset
discovery. A VST3 host that does not give its state streams a state type keeps the whole state in its presets,
parameters excluded from presets among them. An AU plugin restores a preset as it restores a project: Logic Pro tells
the two apart, but REAPER restores a project as Logic Pro restores a preset. So an AU preset keeps the whole state too,
and restores the bypass and the parameters excluded from presets with the rest. Logic Pro shows an AU editor in a window
of another process, whose title bar and the strip below the editor `Frame::fit_size` cannot see: it counts the editor's
window alone there. That window shows empty for a moment as an AU editor opens again, and as a project opens, before
the editor draws in it, whichever AU it is.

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
checks. [`tools/probe`](https://github.com/emulette/plugframe/blob/v0.1.7/tools/probe/README.md) is a plugin with every feature, which the scripts check in every format, with the
checks to make in a DAW. [`fuzz`](https://github.com/emulette/plugframe/blob/v0.1.7/fuzz/README.md) fuzzes the parsers of what hosts and users hand a plugin.

## License

Licensed under either the [Apache License, Version 2.0](https://github.com/emulette/plugframe/blob/v0.1.7/LICENSE-APACHE) or the [MIT license](https://github.com/emulette/plugframe/blob/v0.1.7/LICENSE-MIT), at your
option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this project by you, as
defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
