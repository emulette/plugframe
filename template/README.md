# Start a plugin of your own

This folder is a small effect, a gain with a ramp, the host's bypass and an editor with a slider and a check box, made
to be copied: it is the plugin to change into yours. It builds as VST3, CLAP, Audio Unit and AAX, and carries a GitHub
Actions workflow that builds and checks it. The gain is walked through line by line in
[the first example's how-to](../examples/gain/README.md). For an instrument, start from
[the instrument template](../template-instrument/README.md) instead.

Code: [`src/lib.rs`](src/lib.rs). Manifest: [`Cargo.toml`](Cargo.toml). CI:
[`.github/workflows/ci.yml`](.github/workflows/ci.yml).

## 1. Prerequisites

- Rust 1.99 or newer, from [rustup](https://rustup.rs).
- On macOS (Apple Silicon): Xcode with its command line tools (`xcode-select --install`), CMake and Git. The Audio
  Unit builds with them, and the validators are fetched with Git and built with CMake's Xcode generator, which needs the
  Xcode app and not only its command line tools.
- On Windows (x64): Visual Studio Build Tools with the "Desktop development with C++" workload, CMake and Git.
- On Linux (x86_64, Ubuntu 26.04 or newer): a C++ compiler, CMake, Make, unzip, curl and Git, and for `plughost`
  pkg-config and the ALSA headers. On Ubuntu:
  `sudo apt install build-essential cmake curl git unzip pkg-config libasound2-dev`.
- For AAX only, on macOS and Windows: the AAX SDK, which you download from Avid's developer site; plugframe does not
  include it.

Install the two commands the rest of this guide uses: `cargo plugframe`, which builds and validates the bundles, and
`plughost`, which loads them as a host does:

```sh
cargo install --locked cargo-plugframe --version "~0.4"
cargo install --locked plughost-cli --version 0.7.1
```

## 2. Make a project from the template

Copy this folder out of plugframe's repository, hidden `.cargo` and `.github` folders included:

```sh
cp -R plugframe/template my-effect
```

Inside the repository the template takes its versions from the workspace around it. Your copy has no workspace, so in
its `Cargo.toml` give the package a name of your own, replace the `edition.workspace = true`,
`rust-version.workspace = true` and `license.workspace = true` keys with values of your own, delete `[lints] workspace =
true`, and replace each workspace dependency with its release:

```toml
edition = "2024"
rust-version = "1.99"
license = "MIT OR Apache-2.0"   # or your own

[dependencies]
plugframe = "0.4"
plugframe-clap = "0.4"
plugframe-glue = "0.4"
plugframe-ui = "0.4"
plugframe-vst3 = "0.4"
```

## 3. Make the names, ids and codes your own

Hosts find your plugin, and sessions find it again, by names, ids and codes. Every project made from the template
starts with the same ones, so each is yours to change before the plugin's first release, and then never again: a
session saved with the old one cannot find the plugin or its settings. Each plugin of a vendor needs its own.

| Where | What | Make it |
| --- | --- | --- |
| `Cargo.toml` `[package.metadata.plugframe]` | `name`, `bundle-id` | The bundles' name, and a reverse domain name of yours |
| `Cargo.toml` `.au` | `subtype`, `manufacturer`, `vendor` | Two codes of four ASCII characters, the manufacturer's with a capital (Apple reserves lowercase ones), and your name |
| `Cargo.toml` `.aax`, `.aax.layouts` | `manufacturer`, `product`, `vendor`, and an `insert` id for each layout | Codes of four characters, each different from the others, and your name |
| `src/lib.rs` | `NAME`, `VENDOR` | The same as the manifest's `name` and `vendor` |
| `src/lib.rs` | VST3 `CLASS_ID` | Four random 32-bit numbers: a UUID without its dashes, in groups of eight hex digits |
| `src/lib.rs` | CLAP `ID` | A reverse domain name of yours, as `bundle-id` |
| `src/lib.rs` | each parameter's id | The text sessions save the parameter by |

The plugin takes mono and stereo. To take surround too, list its layouts in `Plugin::LAYOUTS`, and give each an AAX
`insert` id in `.aax.layouts`; a layout keeps its id from release to release, as the others do.

A UUID for `CLASS_ID` comes from `uuidgen` on macOS or `[guid]::NewGuid().ToString('N')` in PowerShell:
`3F2504E04F8911D39A0C0305E82C3301` is `[0x3F2504E0, 0x4F8911D3, 0x9A0C0305, 0xE82C3301]`. Rename `MyEffect` and
`MyEffectProcessor` too if you like; no host sees them.

## 4. Write your effect

Your processing goes in `Processor::process`: it gets the block's channels to process in place, and the parameters'
values by their handles, and it must not allocate, lock, block or log. What it holds between blocks lives in the
processor's struct, made in `Plugin::processor` on the host's main thread, where allocating is allowed. A parameter is
an entry of `PARAMETERS` and a handle made from it (`Param<f64>` and the other types, which must fit the range); a
widget in `update` shows it in the editor. The gain's how-to explains each, and the examples at the end show the rest.

## 5. Build each format

```sh
cargo plugframe bundle --release    # target/bundles/<name>.vst3 and <name>.clap
cargo plugframe au --release        # macOS: target/bundles/<name>.component
cargo plugframe aax --release --aax-sdk <folder>    # macOS, Windows: <name>.aaxplugin; or set AAX_SDK_DIR
```

Without `--release` the plugin is built for debugging, which is too slow to use in a session. On Windows
[`.cargo/config.toml`](.cargo/config.toml) has the C runtime linked into the plugin, so that it loads on machines without
Microsoft's Visual C++ Redistributable; a `RUSTFLAGS` in the environment takes the place of that setting. On macOS the
VST3, CLAP and AU are signed ad hoc, so they load on the machine that built them. Signing for distribution and
notarization are yours, and so is the AAX's, which plugframe's README describes under
[Pro Tools](../README.md#pro-tools-aax).

## 6. Check what you built

On the bundles built in step 5:

```sh
cargo plugframe validate        # Steinberg's validator, clap-validator, pluginval on the VST3
cargo plugframe validate-au     # macOS: auval and pluginval on the AU
plughost check "target/bundles/My Effect.vst3"    # also .clap and, on macOS, .component
```

The validators are built or downloaded the first time they run; the
[cargo-plugframe README](../crates/cargo-plugframe/README.md) says what each does.
`plughost check` loads each class of the bundle as a host does: it plays it, brings its state back, and opens and closes
its editor. For the AAX plugin, `cargo plugframe validate-aax` runs a command of yours around the validator Avid gives
its developers. `cargo plugframe doctor` says which tools the commands of these two steps need and are missing.

Before you hand the bundles to anyone, give them your dependencies' notices, as plugframe's README describes under
[Third-party notices](../README.md#third-party-notices). An installer copies the bundles to the folders below, and a
plugin with factory presets can bring them as files, which
[`cargo plugframe presets`](../crates/cargo-plugframe/README.md#factory-presets-as-files) writes.

## 7. Load it in a DAW

Copy each bundle, whole, into the folder the DAW scans, then rescan. Close the DAW before you replace a bundle it has
loaded, which may crash it:

| Format | macOS | Windows | Linux |
| --- | --- | --- | --- |
| VST3 | `~/Library/Audio/Plug-Ins/VST3` | `C:\Program Files\Common Files\VST3`, or `%LOCALAPPDATA%\Programs\Common\VST3` | `~/.vst3` |
| CLAP | `~/Library/Audio/Plug-Ins/CLAP` | `C:\Program Files\Common Files\CLAP`, or `%LOCALAPPDATA%\Programs\Common\CLAP` | `~/.clap` |
| Audio Unit | `~/Library/Audio/Plug-Ins/Components` | Not on Windows | Not on Linux |
| AAX | `/Library/Application Support/Avid/Audio/Plug-Ins` | `C:\Program Files\Common Files\Avid\Audio\Plug-Ins` | Not on Linux |

A host that does not scan the VST3 folder in your user folder takes the bundle in `/Library/Audio/Plug-Ins/VST3`, or in
a folder added in its settings.

While you work on the plugin, on macOS and Windows, build the bundles with `--hot-reload` and install them once: each
`cargo build --lib` after a change then swaps the plugin in the DAW for the new build, its state kept. A change to the
parameters or buses needs the bundles built again. The cargo-plugframe README's Hot reload section has the rest.

## 8. Build and check on every push to main

[`.github/workflows/ci.yml`](.github/workflows/ci.yml) builds the bundles on macOS, Windows and Linux runners on each
push to `main` and each pull request, runs `cargo plugframe validate`, and runs `plughost check` on each bundle, the
Audio Unit included on macOS. It builds the formats the manifest names: those of `formats`, and the Audio Unit where the
manifest has an `au` table. It leaves AAX out, as its SDK is yours to download. The instrument template uses it too.

## Next

- [`examples/gain`](../examples/gain/README.md): this plugin, explained.
- [`examples/meter`](../examples/meter): a meter measured on a worker thread, off the audio thread.
- [`examples/lookahead`](../examples/lookahead): a lookahead limiter, which has latency and a tail, and a processing
  AudioSuite plugin.
- [`examples/analysis`](../examples/analysis): an analysis AudioSuite plugin that measures the clips selected in Pro
  Tools.
- [`examples/presets`](../examples/presets): factory presets, the user's default, the user's presets and an A/B
  comparison.
- [`examples/window`](../examples/window): the plugin's editor in an app's window of its own, which lists the files
  dropped on it.
- [`examples/synth`](../examples/synth/README.md) and [`examples/chords`](../examples/chords/README.md): an instrument
  and a MIDI effect, which take and send notes and MIDI.
