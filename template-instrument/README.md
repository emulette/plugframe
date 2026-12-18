# Start an instrument of your own

This folder is a small instrument, a sine on up to 8 voices that plays the host's notes at their velocities, with the
host's bypass and an editor with a slider and a check box, made to be copied: it is the plugin to change into yours. It
builds as VST3, CLAP, Audio Unit and AAX, and carries a GitHub Actions workflow that builds and checks it. For an effect,
start from [the effect template](../template/README.md) instead. The parts every plugin has, parameters, the processor
and the editor, are walked through line by line in [the first example's how-to](../examples/gain/README.md), and what
makes a plugin an instrument in [the synth's](../examples/synth/README.md).

Code: [`src/lib.rs`](src/lib.rs). Manifest: [`Cargo.toml`](Cargo.toml). CI: the effect template's
[`.github/workflows/ci.yml`](../template/.github/workflows/ci.yml), which serves both.

## 1. Prerequisites

- Rust 1.99 or newer, from [rustup](https://rustup.rs).
- On macOS (Apple Silicon): Xcode with its command line tools (`xcode-select --install`), CMake and Git. The Audio
  Unit builds with them, and the validators are fetched with Git and built with CMake's Xcode generator, which needs the
  Xcode app and not only its command line tools.
- On Windows (x64): Visual Studio Build Tools with the "Desktop development with C++" workload, CMake and Git.
- For AAX only: the AAX SDK, which you download from Avid's developer site; plugframe does not include it.

Install the two commands the rest of this guide uses: `cargo plugframe`, which builds and validates the bundles, and
`plughost`, which loads them as a host does:

```sh
cargo install --locked cargo-plugframe --version ~0.3
cargo install --locked plughost-cli --version 0.5.0
```

## 2. Make a project from the template

Copy this folder out of plugframe's repository, and the effect template's hidden `.github` folder, its CI, into it:

```sh
cp -R plugframe/template-instrument my-instrument
cp -R plugframe/template/.github my-instrument/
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
plugframe = "0.3"
plugframe-clap = "0.3"
plugframe-glue = "0.3"
plugframe-ui = "0.3"
plugframe-vst3 = "0.3"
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

The manifest's `kind = "instrument"` builds the Audio Unit as a music device and the AAX plugin as an instrument, listed
in Pro Tools under the category `category` names; keep it while the plugin is an instrument, as a bundle whose kind is
not the one its buses and MIDI make refuses to load.

The plugin has a stereo output. To offer a mono one too, list it in `Plugin::BUSES`
(`Buses::instrument(Layout::Mono)`), and give it an AAX `insert` id in `.aax.layouts`; a layout keeps its id from release
to release, as the others do.

A UUID for `CLASS_ID` comes from `uuidgen` on macOS or `[guid]::NewGuid().ToString('N')` in PowerShell:
`3F2504E04F8911D39A0C0305E82C3301` is `[0x3F2504E0, 0x4F8911D3, 0x9A0C0305, 0xE82C3301]`. Rename `MyInstrument` and
`MyInstrumentProcessor` too if you like; no host sees them.

## 4. Write your instrument

Your sound goes in `Processor::process`: it gets the block's channels, silent, to write the sound into, the parameters'
values by their handles, and the notes and MIDI of the block (`Block::events`), in order, each at its frame, and it must
not allocate, lock, block or log. What it holds between blocks, the voices, lives in the processor's struct, made in
`Plugin::processor` on the host's main thread, where allocating is allowed. A note on takes a free voice, or else the
voice of the oldest note in its release, or else of the oldest held, going on from its phase and level to soften the
change; a note off releases the notes it names, by the host's id or else by key and channel. The events left after the
last frame are taken too, as a host may end a note in a block of no frames. The template takes notes, MIDI's "all sound
off" (controller 120), which silences a channel at once as a host's panic does, and "all notes off" (123) alone; pitch
bend, the other controllers and each note's expressions come as the other kinds of `Message`, which
[the synth](../examples/synth/README.md) plays.
`Plugin::tail` tells the host how long the release goes on after the last note ends.

## 5. Build each format

```sh
cargo plugframe bundle --release    # target/bundles/<name>.vst3 and <name>.clap
cargo plugframe au --release        # macOS: target/bundles/<name>.component
cargo plugframe aax --release --aax-sdk <folder>    # <name>.aaxplugin; or set AAX_SDK_DIR
```

Without `--release` the plugin is built for debugging, which is too slow to use in a session. On macOS the VST3, CLAP
and AU are signed ad hoc, so they load on the machine that built them; the AAX is not signed, and loads in Pro Tools
Developer until it is signed with PACE. Signing for distribution and notarization are yours.

## 6. Check what you built

On the bundles built in step 5:

```sh
cargo plugframe validate        # Steinberg's validator, clap-validator, pluginval on the VST3
cargo plugframe validate-au     # macOS: auval and pluginval on the AU
plughost check "target/bundles/My Instrument.vst3"    # also .clap and, on macOS, .component
```

The validators are built or downloaded the first time they run. `validate-au` installs a copy of the Audio Unit in your
user's Components folder while it runs, with a manufacturer code of its own, so that a release you installed is not
checked in its place.
`plughost check` loads each class of the bundle, processes at six sample rates and tests the latency, the tail, the
state, reset and the parameters; an instrument has no input for it to test the host's bypass with. Avid's AAX Validator
and Pro Tools Developer check the AAX plugin, which none of these commands do.

Before you hand the bundles to anyone, give them your dependencies' notices: your bundles carry their code, and their
licenses ask for it. Generate the notices, for example with cargo-about, and name the file in the manifest's
`[package.metadata.plugframe] resources = ["THIRD_PARTY_NOTICES.txt"]`; `cargo plugframe` copies it into every bundle
but the Windows CLAP file, which is one file and carries none, so ship the notices beside it. An Audio Unit also carries
Apple's AudioUnitSDK (Apache-2.0). An editor carries egui's fonts unless you turn off `plugframe-ui`'s `default-fonts`
feature: Ubuntu Light (Ubuntu Font Licence 1.0), Hack (MIT, and the Bitstream Vera License for the glyphs it takes from
Bitstream Vera) and egui's icons, a subset of emoji-icon-font (MIT); with egui's `monochrome_emoji_fonts` feature on,
also Noto Emoji (SIL Open Font License 1.1) and the whole of emoji-icon-font.

## 7. Load it in a DAW

Copy each bundle, whole, into the folder the DAW scans, then rescan:

| Format | macOS | Windows |
| --- | --- | --- |
| VST3 | `~/Library/Audio/Plug-Ins/VST3` | `C:\Program Files\Common Files\VST3`, or `%LOCALAPPDATA%\Programs\Common\VST3` |
| CLAP | `~/Library/Audio/Plug-Ins/CLAP` | `C:\Program Files\Common Files\CLAP`, or `%LOCALAPPDATA%\Programs\Common\CLAP` |
| Audio Unit | `~/Library/Audio/Plug-Ins/Components` | Not on Windows |
| AAX | `/Library/Application Support/Avid/Audio/Plug-Ins` | `C:\Program Files\Common Files\Avid\Audio\Plug-Ins` |

A host that does not scan the VST3 folder in your user folder takes the bundle in `/Library/Audio/Plug-Ins/VST3`, or in
a folder added in its settings.

Load it where the DAW puts instruments: an instrument track, or in Logic a software instrument track's Instrument slot.
An AAX plugin loads in Pro Tools Developer as built, and in commercial Pro Tools only once PACE has signed it, which
your distributor arranges.

## 8. Build and check on every push to main

The workflow you copied, [`.github/workflows/ci.yml`](../template/.github/workflows/ci.yml), builds the bundles on macOS
and Windows runners on each push to `main` and each pull request, runs `cargo plugframe validate`, and runs `plughost
check` on each bundle, the Audio Unit included on macOS. It leaves AAX out, as its SDK is yours to download.

## Next

- [`examples/synth`](../examples/synth/README.md): an instrument of 16 voices, explained, with pitch bend and each
  note's expressions.
- [`examples/chords`](../examples/chords/README.md): a MIDI effect, which plays a chord for each note before the
  instrument.
- [`examples/gain`](../examples/gain/README.md): the parts every plugin has, explained.
- [`examples/presets`](../examples/presets): factory presets, the user's default, the user's presets and an A/B
  comparison.
- [`examples/window`](../examples/window): the plugin's editor in an app's window of its own.
