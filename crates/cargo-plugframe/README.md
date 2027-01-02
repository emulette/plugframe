# cargo-plugframe

`cargo plugframe` builds a [plugframe](https://github.com/emulette/plugframe/blob/v0.4.5/README.md) plugin's bundles and runs the format validators on them.

```sh
cargo install --locked cargo-plugframe --version 0.4.5
```

```text
cargo plugframe <bundle | presets | au | aax [--aax-sdk <folder>]> [-p <package>] [--release] [--features <features>] [--locked] [--hot-reload]
cargo plugframe <validate | validate-au | validate-aax [--aax-validator <program>] | doctor [--aax-sdk <folder>]> [-p <package>]
```

| Command | Platform | Makes |
|---|---|---|
| `bundle` | macOS, Windows, Linux | `target/bundles/<name>.vst3` and `<name>.clap`, signed ad hoc on macOS |
| `presets` | macOS, Windows, Linux | The plugin's factory presets as files, in `target/bundles/<name>.presets` (see [Factory presets as files](#factory-presets-as-files)) |
| `au` | macOS | `target/bundles/<name>.component` |
| `aax` | macOS, Windows | `<name>.aaxplugin`; needs `--aax-sdk <folder>` or `AAX_SDK_DIR`. Linux, where Pro Tools does not run, checks the manifest and builds nothing |
| `validate` | macOS, Windows, Linux | Runs Steinberg's VST3 validator and pluginval on the VST3, and clap-validator on the CLAP |
| `validate-au` | macOS | Runs auval and pluginval on the AU |
| `validate-aax` | macOS, Windows | Runs a program of yours on the AAX, which `--aax-validator <program>` or `AAX_VALIDATOR` names |
| `doctor` | macOS, Windows, Linux | Names the tools the commands above need for the package's formats, and how to get those missing |

Flags go after the command. `-p`/`--package` names the plugin package and is needed when the workspace has more than
one. `--release`, `-F`/`--features` and `--locked` apply to `bundle`, `presets`, `au` and `aax`, which pass them to the
package's build, as does `--hot-reload` (see [Hot reload](#hot-reload)), which `presets` refuses; the validating
commands and `doctor`, which build nothing, refuse them. Every command but `aax` and `doctor` refuses `--aax-sdk`, and
every one but `validate-aax` `--aax-validator`. `cargo plugframe --help` prints the usage.

What the bundles hold of the build:

- A VST3 and CLAP library exports the formats' entry points alone. `bundle` builds it with `PLUGFRAME_BUNDLE` set, for
  which `plugframe-glue` leaves its C ABI and `export!`'s functions out, as the bundles take nothing of them; the glue
  and the plugin's crate build again as `bundle` and `au` take turns. On macOS the library is named by the bundle's
  name, not by the path cargo built it at.
- The AU exports its factory alone and the AAX on macOS the ACF entry points alone, and the linker leaves out what these
  do not reach, as the other formats' adapters. On macOS, `aax` sets `LSMinimumSystemVersion` in the bundle's
  `Info.plist` to the linked binary's deployment target. The AAX is not signed: PACE signing is the distributor's.
- Built with `--release`, the binaries have no local symbols, which name the plugin's own functions: on macOS `strip -x`
  takes them out before the bundle is signed ad hoc, and on Linux `strip --strip-unneeded`, the debug information with
  them; where that does not run, as on a library built for another processor, a note says so. The library in cargo's
  target folder keeps what the profile gives it: keep it to read a crash report by. Windows has the symbols in a `.pdb`,
  which no bundle holds: `bundle --release` keeps that of the VST3 and CLAP in `target/symbols/bundle`, and
  `aax --release` that of the AAX in `target/symbols/aax`. Keep these with each release you give out, as a `.pdb` reads
  only the binary it was linked with, and the next build takes its place. A development build keeps its symbols, and its
  debug map, for a debugger.
- The paths of the sources the binaries hold name none of the folders of the machine that builds: they start at `.` for
  the workspace's, at `cargo` for those in cargo's home folder, and, outside these two, at the package's name for a
  package named by its path, at `target` for what build scripts write in the target folder and at `vendor` for vendored
  packages. So do all of them in a release build, and in a development build those the code names, as a panic's location
  does, its debug information left as it is for a debugger (`--remap-path-scope=macro`, which a `--remap-path-scope` of
  the user's takes the place of). The `--remap-path-prefix` flags go in `CARGO_ENCODED_RUSTFLAGS`, before the flags
  cargo gives rustc otherwise, whether of the environment or of a configuration's `build.rustflags` or
  `target.<triple>.rustflags`, so that a remap of the user's wins; a crate built in `target/plugframe-rustflags` tells
  which these are. Where cargo builds for several targets whose flags differ, the paths stay, as a note says. The remaps
  do not reach `env!("CARGO_MANIFEST_DIR")` in the plugin's code, nor `__FILE__` in C a build script compiles: a note
  after a release build lists the folders its binary still names.
- On Windows the binaries need the DLLs of Microsoft's Visual C++ Redistributable, without which no host loads them:
  have the plugin's installer bring it, or build with the C runtime in the binaries, as the templates'
  `.cargo/config.toml` does with `rustflags = ["-C", "target-feature=+crt-static"]` for `x86_64-pc-windows-msvc`. `aax`
  builds the C++ with the runtime the package's library has.
- On Windows the binaries say in their properties' Details, which installers and crash reports read too, the bundle's
  name and version, the vendor and the copyright. The vendor is the VST3 class's, `Plugin::VENDOR`, and without a VST3
  that of the manifest's `aax` or `au` table. A version resource the plugin's own build links in stays as it is.
- The VST3 has what hosts read without loading the plugin: `Contents/Resources/moduleinfo.json`, the plugin's classes,
  its vendor and the classes it takes the place of, and beside it the pictures of `vst3.snapshots`. For it, `bundle`
  runs the plugin's code on the machine that builds: it opens the library cargo built and asks its VST3 factory, making
  no instance of the plugin. Where the library does not open there, as one built for another processor, or its
  `plugframe-vst3` is older than 0.4.0, the bundle is made without the file and the pictures, as a note says, and hosts
  load the plugin to know it. A hot reload shell has none either, as its library changes.

`bundle` and `au` write each bundle beside the old one and replace it only after the files are ready and, on macOS,
signed. Where the old one cannot be removed then, as on Windows while a host has it open, a note names the hidden folder
in `target/bundles` that keeps it, and the next build removes it. A resource that would overwrite another resource or a
generated file such as `moduleinfo.json` stops the build.

## Factory presets as files

Hosts list a plugin's factory presets as the plugin gives them, but some, as Cubase's Media Bay, browse files alone.
`presets` writes the factory presets of `Plugin::PRESETS` as such files for the plugin's installer to copy:
`target/bundles/<name>.presets/<vendor>/<plugin>/<preset>.vstpreset` where the package makes a VST3, and
`<preset>.aupreset` on macOS where the manifest has an `au` table. The previous export stays in place until all the
new files have been written. Copy each `<vendor>/<plugin>` in it to where every user's hosts look:

| System | Folder |
|---|---|
| macOS, both files | `/Library/Audio/Presets/<vendor>/<plugin>` |
| Windows | `%ProgramData%\VST3 Presets\<vendor>\<plugin>` |
| Linux | `/usr/share/vst3/presets/<vendor>/<plugin>` |

The vendor and the plugin are the VST3 class's, `Plugin::VENDOR` and `Plugin::NAME`, and for an `.aupreset` the AU's,
`au.vendor` and the bundles' `name`. In a file's or a folder's name, `\ * ? / : < > | "` and control characters are `_`,
and dots and spaces at the end are left out. Windows device names take an initial `_`, so `AUX` becomes `_AUX`.
Two names that the destination volume treats as the same file, including equivalent Unicode spellings on APFS,
stop the export.

A `.vstpreset` says what the preset says of itself, its creator, its description and its tags, the first instrument and
the first style of several. An `.aupreset` has the name alone. For the presets' states, `presets` runs the plugin's code
on the machine that builds: it opens the library cargo built, and there makes an instance of the plugin for each preset
and applies it. A plugin without factory presets, one that refuses one of its own, two presets whose files would have
one name, and a library that does not open there or whose `plugframe-vst3` or `plugframe-glue` is older than 0.4.0 are
errors.

## Hot reload

`--hot-reload` makes a development build whose binary, a shell, loads the package's library where `cargo build` writes
it, in `target/debug`, or in `target/release` with `--release`, and loads it again each time it changes:

```sh
cargo plugframe bundle --hot-reload    # once, then install the bundles as usual
cargo build -p <package> --lib         # after each change: the plugin in the host takes the new build
```

Each instance the host has is swapped for one of the new build, which takes the old one's state, processing set-up and
editor; the host is told the new latency, tail, names of the parameters and buses, and note expressions. The swap is not
seamless: the audio may click at the block where the new build takes over, and an edit made during the swap may be lost.
A build that changes what the host keeps of the plugin, its parameters' ids, ranges and flags, its buses, its layouts
outside VST3, MIDI and meters, or that does not take the old one's state, is not swapped in: build the bundle again and
load the plugin again in the host. Build the library with the features the bundle was built with.

An editor drawn with plugframe-ui shows a badge in a corner, the top right at first, with the generation of the library
it runs, which stands out for a moment as a new build comes in, and the last build that was not swapped in, with why.
Click it to move it to another corner or to make it small, its generation alone, in orange while a build was not swapped
in; every plugin's editor keeps the choice. A build the host loads without a shell shows none.

- `bundle --hot-reload` writes the shell as a crate in `target/plugframe-hot-reload` and builds it against the
  `plugframe-vst3` and `plugframe-clap` the package depends on. The shell writes to the plugin's log.
- `au --hot-reload` and `aax --hot-reload` link plugframe-glue's forwarder in place of the package's static library;
  the package's crate types need `cdylib` besides `staticlib`. The forwarder writes to the unified log, subsystem
  `dev.plugframe.reload`, on macOS, and to the debugger output (`OutputDebugString`) on Windows. An AAX shell signed
  with PACE's tools loads the library in commercial Pro Tools, which needs no signing as it changes.

A shell has the plugin's names and codes, so that a session saved with it opens with the plugin. Its binary carries the
symbol `plugframe_hot_reload_shell`, by which the validating commands refuse it: a shell is not the build a user is
given. Its library's source paths are as `cargo build` writes them.

Linux refuses `--hot-reload`: a VST3 shell exports no module entry there, so its hosts load none.

## Manifest keys

In `[package.metadata.plugframe]`:

| Key | |
|---|---|
| `name`, `bundle-id` | Required: the bundles' name, a file name on every system (no `/`, `\`, `:` and the like, no leading dot, and no Windows device name such as `CON`), and identifier. `au` and `aax` refuse a name with `;`, `${...}` or `@...@`, which CMake reads as something else, and on macOS `aax` refuses one with `&`, `'`, `(`, `)`, `$` or a backtick, on which the AAX SDK's build breaks, and a target folder with one of those or ``; \| < > " # % \`` in its path |
| `kind` | The kind of plugin the AU and AAX are built as, which must be the kind its buses and MIDI make it: `effect` (by default), `midi-controlled-effect`, `instrument` or `midi-effect`. The AU is an `aufx`, `aumf`, `aumu` or `aumi` unit, unless `au.kind` gives another |
| `formats` | The bundles `bundle` makes; `["vst3", "clap"]` by default. `bundle` and `validate` refuse an empty list, which a package may have that makes an AU or an AAX plugin alone |
| `copyright` | The copyright the bundles show: on macOS in their `Info.plist`, and on Windows in the binaries' version resource. The AAX shows `aax.vendor` where the manifest gives none |
| `resources` | Files every bundle but the Windows and Linux CLAP files, which are one file each, carries, such as third-party notices |

In `[package.metadata.plugframe.vst3]`:

- `snapshots`, a table of pictures of the plugin's editor for hosts that show one, as Cubase's Media Bay: a PNG file in
  the package's folder for each scale of a screen, as `1 = "images/editor.png"` and `"2.0" = "images/editor@2x.png"`, a
  scale with a point quoted, as TOML reads `2.0` unquoted as a table 2 with a key 0. Before building, `bundle`
  checks the PNG header, the presence of image data and the end marker without decoding the picture

In `[package.metadata.plugframe.au]`:

- required: `subtype`, `manufacturer` and `vendor`
- `kind`, for a unit of another kind than the plugin's: `effect` for a `midi-controlled-effect`, an `aufx` that gets no
  notes and MIDI, as for a plugin that takes them from a later version on than its users' sessions know; and `generator`
  for an `instrument` that takes no notes and MIDI, an `augn`, as a tone or noise source is, which fails to load where
  the plugin takes them. Any other stops the build. Sessions find a unit by its type, so without the key it is the
  plugin's kind's, and a released plugin keeps the key as it is from release to release
- `icon`, the plugin's icon for hosts that show an Audio Unit's: an icon file (`.icns`, which `iconutil` makes) by its
  path from the package's folder, as `icon = "assets/plugin.icns"`. The bundle carries it in its resources
- `replaces`, the older plugins whose place the unit takes, as one built with another framework, each a table
  `[[package.metadata.plugframe.au.replaces]]`:
  - `subtype` and `manufacturer`, and `type`, the older unit's (`aufx`, `aumf`), the unit's own where left out
  - `format`, `au` by default, or `vst` for a VST2 plugin, which needs a `type`: Apple's documents do not say what a
    host looks for in the three codes of a VST2 plugin
  - `parameters`, the older plugin's parameter numbers with the ids of the plugin's, as `{ 0 = "gain", 7 = "mix" }`. A
    host asks what a value of one becomes: an older unit's is taken as it is, within the parameter's range, and a VST2
    plugin's, from 0 to 1, along it. The bypass's id may stand there too, though no host gets a parameter for it, as a
    unit has its bypass apart. An id the plugin does not have is logged as an instance is made

  Hosts that move their users' sessions from one plugin to another read the list. `Plugin::adopt_state` reads the older
  plugin's state

In `[package.metadata.plugframe.aax]`:

- required: `manufacturer`, `product`, `vendor` and `category`, one of `effect`, `eq`, `dynamics`, `pitch-shift`,
  `reverb`, `delay`, `modulation`, `harmonic`, `noise-reduction`, `dither`, `sound-field`, `sw-generators`,
  `hw-generators` and `midi-effect`, whatever the plugin's kind; a MIDI effect is listed among the MIDI effects too
- required: `layouts`, a table of the ids of each of the plugin's `LAYOUTS` (`mono`, `stereo`, `lcr`, `quad`, `"5.0"`,
  `"5.1"`, `"7.0"`, `"7.1"`, `"5.1.2"`, `"5.1.4"`, `"7.1.2"`, `"7.1.4"`, `"9.1.6"`, `"7.0.2"`, `"7.1.6"`, `lcrs`,
  `"6.0"`, `"6.1"`, `"7.0_sdds"`, `"7.1_sdds"`, `"5.0.2"`, `"5.0.4"`, `"7.0.4"`, `"7.0.6"`, `"9.0.4"`, `"9.1.4"`,
  `"9.0.6"`, `ambisonics1` to `ambisonics7`): its `insert` id, and its `audiosuite` id, in each layout or none, for a
  processing AudioSuite plugin. An instrument's layouts are those of its outputs, and a MIDI effect's, which has none,
  those its audio passes through in; neither has an AudioSuite plugin. A plugin whose layouts are not the table's fails
  to load in Pro Tools and the AAX Validator. Sessions find an instance by its id, so a layout keeps its ids from
  release to release
- in `layouts`, an effect's pairs of its `BUSES` whose input is another layout than its output, each by the input's
  name and the output's, input first and quoted, as `"mono-stereo" = { insert = "<id>" }`: an insert id alone, as a
  pair has no AudioSuite plugin and runs in no multi-mono. A pair is optional, and a pair the plugin does not have stops
  the build
- in `layouts`, on a layout or a pair: `replaces`, a list of older plugins' inserts whose instances become this one's,
  as `stereo = { insert = "<id>", replaces = [{ manufacturer = "<code>", product = "<code>", insert = "<id>" }] }`,
  `manufacturer` and `product` the plugin's own where left out. Pro Tools then lists the older insert no more, and gives
  its instances in a session it opens to the plugin, which saves them under its own ids: list only an insert the plugin
  takes the place of altogether. Automation goes on where the parameters' ids are the same, and `Plugin::adopt_state`
  reads the older plugin's state. Inserts alone: Pro Tools converts no AudioSuite plugin
- `analysis`, required for a plugin with an analysis: its analysis AudioSuite plugin analyses and renders through the
  processing, as the plugin's one AudioSuite plugin, so the layouts then have no `audiosuite` ids
- `analysis-required = true`, for an analysis AudioSuite plugin Pro Tools analyses with before each render, its window
  then offering Render alone, without Analyze, and without a preview unless `preview-without-analysis` allows one;
  without it the user runs the analysis with Analyze
- `multi-mono`, whether Pro Tools offers the plugin in multi-mono, an instance a channel of a track of more than one:
  `false` for a plugin it is not to offer so, and `true` for a `midi-controlled-effect` it is, which it does not offer so
  without the key, as Avid advises: each channel's instance has a MIDI input of its own, which the user connects one by
  one or together. A plugin that sends notes and MIDI, an instrument that takes them, a MIDI effect, a plugin with
  auxiliary outputs and a pair of two layouts run in no multi-mono, whatever the key says; any other is offered so
  without it
- `group-pages = true`, for a control surface's pages by the parameters' groups as well as one control a page: pages of
  5, 6, 8 and 16 controls, the sizes Avid asks for, each group from a page of its own and the parameters of none as
  one more, a group longer than a page going on over the next, and the master bypass on the last page
- `disable-handles = true`, for a processing AudioSuite plugin that renders without handles, its clips then ending the
  plugin's tail after the selection and starting its head (`Plugin::head`) ahead of it; with handles, as Pro Tools has
  them by default, a rendered clip has the selection's place and length, and the tail goes on into the handle after it,
  which dragging the clip's end shows
- `passes-audio = true`, for a plugin whose output is always its input, as a meter's or an analyser's: Pro Tools routes
  the audio past it, which lowers the latency. An error for an instrument, and beside pairs and AudioSuite plugins, which
  would have nothing to render; a plugin with a latency above 0 fails to load. A MIDI effect is so without the key
- `show-in-menus = false`, for a version kept for old sessions alone: Pro Tools' insert menus leave the plugin out, and a
  session that has it opens with it
- `short-names`, `effect-id` and `analysis-effect-id`

These keys of `[package.metadata.plugframe.aax]` are for the plugin's AudioSuite plugin, the processing or the analysis
one, and stop the build of a plugin without one:

| Key | |
|---|---|
| `multi-input-only = true` | Offers no mono mode, for a processing of the channels together. The SDK's known issues say that Pro Tools runs such a plugin in mono mode alone, and is to go on so: check it in the versions the plugin supports |
| `continuous-only = true` | Offers no Clip by Clip, for a processing that needs the selection whole |
| `preview = false` | Offers no preview |
| `preview-without-analysis = true` | Has Pro Tools preview without the analysis that `analysis-required` has it run before each render; an error without `analysis-required`, and beside `preview = false` |
| `reverse = false` | Offers no Reverse, which Pro Tools shows for the categories `reverb` and `delay` in the place of Analyze, so that an analysis plugin of those needs the key; Pro Tools reads it from 2024.6 on |
| `destination-track = true` | Asks the host to put the rendered clips on another track |
| `dither = true` | Asks the host to dither what the plugin renders |
| `whole-track = true` | Gives the processor, which reads ahead of the clip by its latency, what the track has past the clip's end, as on an insert, in place of silence, in a render that ends with the clip; one without handles that goes on for a tail does so over silence |
| `clip-suffix = "<text>"` | What Pro Tools adds to a rendered clip's name, up to 31 bytes |
| `analyze-label = "<text>"`, `render-label = "<text>"` | The labels of the window's Analyze button, of an analysis plugin's alone, and of its Render button; a plugin without an editor keeps the host's |

clap-validator's `param-set-wrong-namespace` fails a plugin whose read-only parameter (`Parameter::read_only`) follows
the sound, as it plays noise and takes any value that changed, a read-only one's too, for one that its events set.
`param-set-events` and `param-set-no-cookies` fail one too whose value after a block of silence is not its default, as
they compare it with the value where nothing was played.

`validate-au` installs a copy of the AU in `~/Library/Audio/Plug-Ins/Components` while it runs, named
`<name> (validation).component` with the manufacturer `PfVd`, so that an installed release of the plugin is not
checked in its place. Where the copy cannot be removed afterwards, a note says where it is.

`validate-aax` gives the program named the path of `target/bundles/<name>.aaxplugin` as its one argument, and fails
where the program does. Avid gives its validator to its developers, and plugframe has nothing of it: the program is your
own command around it.

`cargo plugframe doctor` lists what the package's commands need on the machine, as CMake, Xcode, Visual Studio's C++
tools or the AAX SDK, whether each is there and how to get it. It fails only where what every build needs is missing:
Xcode's command line tools, Visual Studio's C++ tools or, on Linux, the linker `cc`. Of anything else it says which
commands need it, and those fail without it. It looks for the AAX SDK where `aax` does, in `--aax-sdk <folder>` or
`AAX_SDK_DIR`.

The first `validate` fetches and builds the validators, so it needs a network connection. Signing is ad hoc only;
Developer ID, Authenticode, PACE signing and notarization are up to you.

[plugframe](https://github.com/emulette/plugframe/blob/v0.4.5/README.md) · [start guide](https://github.com/emulette/plugframe/blob/v0.4.5/template/README.md)

Licensed under either the [Apache License, Version 2.0](https://github.com/emulette/plugframe/blob/v0.4.5/LICENSE-APACHE) or the [MIT license](https://github.com/emulette/plugframe/blob/v0.4.5/LICENSE-MIT),
at your option.
