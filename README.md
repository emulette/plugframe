# plugframe

[![crates.io](https://img.shields.io/crates/v/plugframe.svg)](https://crates.io/crates/plugframe)
[![docs.rs](https://docs.rs/plugframe/badge.svg)](https://docs.rs/plugframe)
[![CI](https://github.com/emulette/plugframe/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/emulette/plugframe/actions/workflows/ci.yml?query=branch%3Amain)
[![MSRV](https://img.shields.io/crates/msrv/plugframe.svg?label=MSRV)](https://crates.io/crates/plugframe)
[![License](https://img.shields.io/crates/l/plugframe.svg)](https://crates.io/crates/plugframe)

Build VST3, CLAP, Audio Unit and AAX effects, instruments and MIDI effects in Rust, with egui editors.

You write the plugin once, in one crate. plugframe exports it as VST3 and CLAP on macOS, Windows and Linux, as an Audio
Unit for Logic Pro, and as AAX for Pro Tools, where an effect can also run as an AudioSuite plugin. `cargo plugframe` builds
the bundles.

[API docs](https://docs.rs/plugframe/0.4.1/plugframe/) ·
[Start guide](https://github.com/emulette/plugframe/blob/v0.4.1/template/README.md) ·
[Examples](https://github.com/emulette/plugframe/tree/v0.4.1/examples) ·
[Changelog](https://github.com/emulette/plugframe/blob/v0.4.1/CHANGELOG.md) ·
[llms.txt](https://raw.githubusercontent.com/emulette/plugframe/v0.4.1/llms.txt)

## Formats

| Format | macOS (Apple Silicon) | Windows x64 | Linux x86_64 |
|---|---|---|---|
| VST3 | yes | yes | yes |
| CLAP | yes | yes | yes |
| Audio Unit v2 | yes | no | no |
| AAX: insert, AudioSuite, analysis AudioSuite | yes | yes | no |

On Linux, plugframe supports Ubuntu 26.04 and newer. Older releases and other distributions are not kept out, but may
have issues; a plugin may not load where glibc is older than on the machine that built it.

plugframe makes four kinds of plugin:

- **Effects:** one main input and output in the same speaker layout, from mono to 9.1.6 or ambisonics of the first to
  the seventh order (mono and stereo unless the plugin lists others), or in pairs of layouts the plugin lists, as mono
  in and stereo out, and an optional key (sidechain) input.
- **MIDI-controlled effects:** effects that also take notes and MIDI, as a gate the notes open.
- **Instruments:** an output and no input, playing the notes and MIDI the host gives them.
- **MIDI effects:** no audio, taking notes and MIDI and sending their own, as an arpeggiator.

Every kind but a MIDI effect may have up to 8 auxiliary inputs and 8 auxiliary outputs besides, each of a name and a
fixed layout, as an instrument's separate outputs or the bands a splitter sends out apart.

Any plugin may send notes and MIDI too. A block gives the processor the host's notes, controllers, channel and poly
pressure, pitch bend, program changes, system exclusive data and each note's expressions at their frames, and takes what
it sends, without allocating. MPE comes as each note's expressions, from VST3 hosts by themselves and from the others
through `mpe::Mpe`. MIDI 2.0 comes and goes as the same messages with finer values, in CLAP and AU. A note may say how
it is to be played, by the orchestral articulations MIDI 2.0 defines: from VST3 hosts, which ask the plugin for those it
has, and in the MIDI 2.0 of CLAP and AU hosts. VST3, AU and AAX take every layout, and CLAP every one but those with
wide speakers, 9.0.4 to 9.1.6. Intel Macs, AU v3 and MIDI's system messages (clock, start, stop and song position; the
transport stands for them) are not supported. plugframe is young, and its API still changes between releases; the
[changelog](https://github.com/emulette/plugframe/blob/v0.4.1/CHANGELOG.md) lists every change.

Each format takes the kinds its own way:

| Format | Instrument | MIDI effect | MIDI-controlled effect | Notes and MIDI |
|---|---|---|---|---|
| VST3 | An output bus alone | Event buses, no audio bus | An event input beside the audio | Notes, poly pressure, the note expressions the plugin lists, seven by default and its own, three of which take MPE's bend, CC74 and pressure where a host turns MPE into note expressions, and system exclusive data as VST3's events; controllers, channel pressure and pitch bend through the hidden parameters VST3 maps MIDI to; out, controllers as `LegacyMIDICCOutEvent`, on an event bus for each MIDI output |
| CLAP | An output port alone | Note ports, no audio port | A note input beside the audio | CLAP's note events and MIDI, its note expressions, the voices for a host that shows them; out, a note port for each MIDI output |
| Audio Unit v2 | A music device (`aumu`) | A MIDI processor (`aumi`), its audio output silent | A music effect (`aumf`) | MIDI 2.0 and system exclusive data in event lists at their frames, or MIDI 1.0 at its frames with system exclusive data at the render's start, an instrument's notes from the music device calls at their pitches; out, each MIDI output under its name |
| AAX | An instrument, its input stem its output's and not the plugin's | A MIDI effect, the track's audio passing through | An effect with a MIDI input | MIDI 1.0 on a MIDI input of the plugin's own and a MIDI output node for each of its outputs |

What the formats and hosts leave out:

- CLAP: a note ends with its note off; plugframe sends no note end (`NOTE_END`) as a voice falls silent, and its
  parameters take no modulation of a single note, so a CLAP host offers no polyphonic modulation. A parameter made
  modulatable (`Parameter::with_modulation`) takes a whole parameter's modulation, but REAPER 7.86 sends its parameter
  modulation as changes of the value, which stays where the last left it once the modulation ends.
- VST3: a host that ignores VST3's hidden flag lists the parameters that carry its controllers, pressure and pitch bend
  with the plugin's own; [plugframe-vst3's documentation](https://docs.rs/plugframe-vst3/0.4.1/plugframe_vst3/) has their ids.
- AAX: Pro Tools takes notes, pitch bend, poly and channel pressure, bank select (controller 0) and program changes from
  a plugin's MIDI output, and nothing else. Its MIDI plug-in menu on instrument tracks is in Pro Tools 2024.3 and later.
  A plugin that takes or sends notes and MIDI runs in no multi-mono, except an effect that takes them, sends none and
  says `multi-mono = true` in its manifest: each channel's instance then has a MIDI input of its own, which the user
  connects. An instrument or a MIDI effect has no AudioSuite plugin. Pro Tools does not compensate a MIDI effect's
  latency: what follows it on the track plays late by that much, though the plugin reports it. The manifest describes a
  version for each layout the same in and out, or out alone, and an effect's for each pair of another layout in than out
  it names, as mono in and stereo out: an insert only, without AudioSuite or multi-mono. A pair whose output has fewer
  channels than its input, as stereo in and mono out, has no host bypass there: Pro Tools offers none, and a session or
  the editor leaves it off.
- Audio Unit: an instrument that takes a key input takes it on its only input element. An effect refuses a stream of
  other channels than its layouts', which a host such as Audacity sets without asking for those it takes, unless a
  mono one lets each channel have a processor of its own (`Plugin::PROCESSOR_PER_CHANNEL`).
- Notes: only VST3 and CLAP tell whether the user plays a note live (`Event::live`).
- Meters: a plugin's gain reduction (`Plugin::GAIN_REDUCTION_METER`) shows in Pro Tools, in the VST3 hosts that read
  PreSonus' `IGainReductionInfo` and in the CLAP hosts that read the draft `gain-adjustment-metering`; no AU host shows
  it, and Pro Tools alone shows the plugin's other meters (`Plugin::METERS`).
- Curves (`Plugin::CURVES`): Pro Tools draws an equalizer's, for a plugin in its EQ category, and a CLAP host that reads
  the draft `mini-curve-display` every one; an AU host can read an equalizer's as the unit's frequency response, and
  VST3 has none.
- Control surfaces: AAX alone has their buttons and lamps for a plugin's equalizer and dynamics
  (`Function::EqualizerBypass`, `Function::DynamicsBypass`, `Plugin::equalizer_band`).
- Transport and track: no format tells a plugin whether its track is armed to record or monitors its input (AAX tells of
  the transport's own record button alone), or that the host plays at half speed. VST3 and Audio Unit do not tell that
  the host scrubs. AAX tells the track's name and which instances are one multi-mono insert's, but no identifier, place
  or slot (`Track`); only VST3 tells those, and an AU host tells the name alone, and the instance's own where it gives
  it one. Each format tells the host (`Host`) in its own form, and an AU host may not tell it at all. Only Pro Tools
  tells the host's language, from 2024.3 on, and the session's file (`Plugin::set_project`), and only CLAP hosts with
  the draft extensions `octave-number` and `project-location` tell which octave they write middle C with and where in
  the project the instance is.
- Keys: a host may keep a key before a plugin's editor has it, as REAPER on macOS keeps Esc and the space bar from a
  CLAP or AU editor; [`Frame::take_keys`](https://docs.rs/plugframe-ui/0.4.1/plugframe_ui/struct.Frame.html#method.take_keys)
  says what the user can set.
- Auxiliary buses: Pro Tools has no auxiliary inputs, and takes only mono and stereo auxiliary outputs, as auxiliary
  output stems, on an insert and not in AudioSuite; a plugin with auxiliary outputs never runs in multi-mono. The host
  decides whether it gives an auxiliary bus: a VST3 host turns one on once the user routes it, unless the bus is on
  from the start (`AuxBus::on_from_start`), and a CLAP host may turn one off. Only a VST3 host is told that a bus
  carries control voltages, and Pro Tools keeps the names the buses have as it scans the plugin (`Plugin::aux_name`).
  Each auxiliary port keeps its one layout, so a CLAP host that tries random port configurations finds few the plugin
  takes.

Hosts ask for surround layouts their own way:

- REAPER asks a VST3 plugin for one layout after another up to its track's channels, and keeps the last it takes. Of a
  CLAP plugin's layouts, REAPER 7.80 and later pick the one with the most channels the track has, the first the plugin
  lists of as many, and pick again as the track's channels change. A CLAP plugin added to a stereo track stays in the
  layout it starts in, its `Plugin::DEFAULT_BUSES`, or else stereo where it takes that, as on any track before 7.80: one
  with a surround pair as its `DEFAULT_BUSES` runs in surround there too.
- Logic offers a plugin's surround versions on a surround track only, in its project's surround format: quad, 5.1, 7.1
  and the Atmos formats up to 7.1.4.
- Pro Tools lists the version for its track's format. A processing AudioSuite plugin processes a surround clip in its
  layout in multi-input mode; the default, mono mode, processes each channel in mono. An analysis AudioSuite plugin
  knows only how many channels a clip has, and takes it in the first of the plugin's layouts with as many; it skips
  analysing a clip none has as many channels as, and fails to render it. Pro Tools gives the key in mono.

## Quick start

Build the example gain from a clone of the repository:

```sh
cargo install --locked cargo-plugframe --version 0.4.1
git clone --branch v0.4.1 https://github.com/emulette/plugframe
cd plugframe
cargo plugframe bundle --release -p plugframe-example-gain
cargo plugframe au --release -p plugframe-example-gain      # macOS only
```

The bundles are in `target/bundles/`: `plugframe Gain.vst3`, `plugframe Gain.clap` and, on macOS,
`plugframe Gain.component`. Copy them into your DAW's plugin folder and rescan; close the DAW before you replace a
bundle it has loaded, which may crash it. On macOS they are signed ad hoc, so they load on the machine that built them.

To start a plugin of your own, copy `template/` out of the clone and follow its
[start guide](https://github.com/emulette/plugframe/blob/v0.4.1/template/README.md). It walks you through making the names, ids and codes yours, building every
format, and where each DAW looks for the bundles. For an instrument, copy `template-instrument/` and follow
[its guide](https://github.com/emulette/plugframe/blob/v0.4.1/template-instrument/README.md).

You need Rust 1.99 or newer. The Audio Unit, the AAX plugin and the validators also need CMake, plus Xcode's command
line tools on macOS, Visual Studio's C++ tools on Windows, or a C++ compiler, Make, unzip and curl on Linux, and the
validators Git and, on macOS, Xcode itself. AAX also needs the AAX SDK from [Avid](https://developer.avid.com/aax/),
which plugframe does not include.

## A plugin

A plugin is one library crate. This is most of the template, a gain with an editor; the whole file is
[`template/src/lib.rs`](https://github.com/emulette/plugframe/blob/v0.4.1/template/src/lib.rs), and the [gain's how-to](https://github.com/emulette/plugframe/blob/v0.4.1/examples/gain/README.md) explains it
line by line.

```rust
const PARAMETERS: [Parameter; 1] = [Parameter::new(
    "gain",
    "Gain",
    Range::Linear {
        min: -24.0,
        max: 12.0,
    },
    0.0,
)
.with_unit("dB")];

pub const GAIN: Param<f64> = Param::new(&PARAMETERS, 0);
pub const BYPASS: Param<bool> = Param::bypass(&PARAMETERS);

// ...

impl Processor for MyEffectProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        self.gain
            .set_target(units::db_to_gain(block.value(GAIN)) as f32);
        let frames = block.frames();
        let channels = block.channels();
        for frame in 0..frames {
            let gain = self.gain.advance();
            for channel in channels.iter_mut() {
                channel[frame] *= gain;
            }
        }
    }

    fn reset(&mut self) {}
}

fn update(ui: &mut Ui, _state: &mut (), frame: &mut Frame<'_, ()>) {
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("My Effect");
        widgets::slider(ui, frame, GAIN);
        widgets::toggle(ui, frame, BYPASS);
    });
}

// ...

plugframe_vst3::export!(MyEffect);
plugframe_clap::export!(MyEffect);
plugframe_glue::export!(MyEffect);
```

The crate's `Cargo.toml` depends on the plugframe crates, builds it as a `cdylib` and a `staticlib`, and names the
bundles:

```toml
[dependencies]
plugframe = "0.4"
plugframe-vst3 = "0.4"
plugframe-clap = "0.4"
plugframe-glue = "0.4"  # Audio Unit and AAX
plugframe-ui = "0.4"    # the egui editor

[lib]
crate-type = ["lib", "cdylib", "staticlib"]

[package.metadata.plugframe]
name = "My Effect"
bundle-id = "com.example.my-effect"
```

The Audio Unit and AAX codes go in `[package.metadata.plugframe.au]` and `[package.metadata.plugframe.aax]`; the
[start guide](https://github.com/emulette/plugframe/blob/v0.4.1/template/README.md) lists them.

## Features

- **Pro Tools.** An insert, and a processing AudioSuite plugin or one that analyses too, from one crate, with Pro Tools'
  gain-reduction meter and its other meters (input, output, compressor and gate reduction, analysis, other), a key input
  and Compare. The manifest names the AudioSuite window's buttons and turns what it offers on and off, the editor asks
  for a render or an analysis, and the plugin knows a preview from a render that stays.
- **egui editors.** The editor is [egui](https://github.com/emilk/egui) itself, drawn with Metal on macOS, Direct3D 11
  on Windows and OpenGL on Linux: widgets bound to parameters, resizing, zoom, menus and the system's file dialogs. A
  slider and an XY pad have fine drags past the edge of the screen, their defaults on a double-click and the wheel, and
  a knob of the plugin's own can have them too. A level meter and a piano's keyboard are there as well. Text fields take
  input methods such as Korean, and links open in the browser. The same editor also opens in an app window of its own.
  Pro Tools takes its own clicks on a control, a widget of the plugin's own and one of several parameters among them,
  and learns which one the pointer is on, as VST3 and CLAP hosts may. A plugin may ask a VST3 or CLAP host to show its
  editor, and a VST3 host to turn on its key input or another bus. The user drags files the plugin made out of the
  editor, onto a track or into a folder.
- **Parameters.** Typed handles (`Param<f64>`, `Param<bool>`, …) with linear, logarithmic and stepped ranges, tapers
  of the plugin's own with −∞ and a named end, choices, units and groups, one within another as `EQ/Low`. In VST3,
  CLAP and AU, automation splits a block at the frames where the values change. Automation and transport changes
  share up to 32 splits per block. Later changes take effect at the last split. For a long fade, an AU host can send
  a ramp in place of a point at every sample. A low-latency switch that VST3 hosts find, as Cubase does to record,
  and pages of remote controls that CLAP hosts map their controllers' knobs to. A
  read-only parameter shows VST3, CLAP and AU hosts what the processor measures, as its gain reduction, and a hidden
  one is the editor's alone. Values may fall on an interval, as every 0.5 dB, and a control may run from the most to
  the least. An AU follows a host's ramp in small steps, and its host has the common units as its own, reads what a macro
  moves again as it moves, and hears which few parameters say most of the plugin.
- **Noise floor.** A plugin that hisses by itself says how loud (`Plugin::noise_floor`), so that Pro Tools' Dynamic
  Plug-In Processing rests it on a silent track all the same.
- **Gain reduction.** A compressor or a limiter shows how far it lowers the gain in the host's own meter, in Pro Tools
  and in the VST3 and CLAP hosts that read it, as REAPER.
- **Bypass, latency and tail.** Every plugin gets a host bypass that stays in time with its latency, its automation too,
  and every format hears about its latency and tail. AudioSuite's render reads each clip ahead by the latency, on into
  the track past the clip where the manifest asks for it, and goes on for the tail where the plugin renders without
  handles. A plugin whose own state changes its latency, its tail or its settings tells the host from any thread, and
  the session shows unsaved changes. A VST3 host may show the progress of what a plugin does in the background, as of
  samples it reads. A plugin can rename its parameters as it runs, as for macros the user assigns, and change the texts
  of their values, and the host reads the new ones. A processor that could not process a block says so, and the host
  gets an error.
- **The transport.** Each block has what the host says of its timeline: whether it plays, records or loops, the tempo,
  the time signature, the position in samples, seconds, quarter notes and bars, and, from the formats that have them,
  the timecode, the film count, the selection, the click, the key signature, the chord and a count of samples that a
  loop does not turn back ([`Transport`](https://docs.rs/plugframe/0.4.1/plugframe/struct.Transport.html) says which). A
  play button of the editor's asks the host to play and stop, in Pro Tools and the VST3 and CLAP hosts that take it.
- **The track.** The plugin hears of the track the host has it on: its name, its colour where the host gives it, and in
  CLAP whether it is a return track, a bus or the master. In Pro Tools the instances of a multi-mono insert, one for each
  channel, learn that they belong together. An AU host may give an instance a name of its own.
- **Presets and state.** Factory presets reach hosts the way each format lists them: VST3's program list, CLAP's preset
  discovery and AU's factory presets. Where they show differs from host to host, and some hosts show none. A preset may
  say who made it and for which instrument, style and character it is, which VST3 and CLAP hosts find it by. `cargo
  plugframe presets` writes them as files too, for an installer to copy to where hosts browse for them. The editor can
  offer user presets and A/B, and a VST3 host may undo one chosen there as one change. A preset the host loads leaves
  the bypass, and the parameters the plugin keeps out of presets, as they are, where the host tells a preset from a
  project. A session saved with an older version of the plugin restores the parameters it knows, and the plugin's own
  state comes through its `migrate` when it raised `STATE_VERSION` since. A product moved from another framework can
  take over its old VST3 class and parameter ids, the place of its older AU and AAX plugins, and the states saved with
  any of them, in CLAP too.
- **Permissive license.** MIT OR Apache-2.0, as are the [`vst3`](https://crates.io/crates/vst3) and
  [clack](https://github.com/prokopyl/clack) bindings it builds on.

## Building

```sh
cargo plugframe bundle --release                 # .vst3 and .clap in target/bundles
cargo plugframe au --release                     # macOS: .component
cargo plugframe aax --release --aax-sdk <folder> # .aaxplugin (or set AAX_SDK_DIR)
cargo plugframe presets --release                # the factory presets as files
cargo plugframe validate                         # Steinberg's VST3 validator, clap-validator, pluginval
cargo plugframe validate-au                      # macOS: auval and pluginval
cargo plugframe doctor                           # the tools these commands need, and which are missing
```

In a workspace with more than one plugin, name it with `-p <package>` after the command. While you work on a plugin,
`--hot-reload` builds bundles that load the plugin's library as `cargo build` writes it, and swap the plugin in the host
for each new build, its state kept, without reloading the plugin or the session. The first `validate` fetches
and builds the validators, so it takes a while. The [cargo-plugframe README](https://github.com/emulette/plugframe/blob/v0.4.1/crates/cargo-plugframe/README.md)
lists every flag and manifest key.

## Pro Tools (AAX)

AAX builds need the AAX SDK from [Avid's developer site](https://developer.avid.com/aax/), passed with `--aax-sdk` or
`AAX_SDK_DIR`; the SDK comes under Avid's own terms. An unsigned `.aaxplugin` loads in Pro Tools Developer, which Avid
gives to AAX developers. Commercial Pro Tools loads it only once it is signed with PACE's tools, which Avid provides on
request. Check AAX builds with the validator Avid gives its developers: `cargo plugframe validate-aax` runs your own
command around it.

## Examples

Each example has a how-to beside its code.

| Example | What it shows |
|---|---|
| [gain](https://github.com/emulette/plugframe/blob/v0.4.1/examples/gain/README.md) | The first plugin to read: a parameter, a ramp, the bypass, an editor, every format |
| [meter](https://github.com/emulette/plugframe/blob/v0.4.1/examples/meter/README.md) | A level meter: work on a worker thread, an editor that redraws when its data changes |
| [lookahead](https://github.com/emulette/plugframe/blob/v0.4.1/examples/lookahead/README.md) | A lookahead limiter: latency up to 85 ms that the user changes, a tail, a processing AudioSuite plugin |
| [ducker](https://github.com/emulette/plugframe/blob/v0.4.1/examples/ducker/README.md) | A ducker driven by a key (sidechain) input, on an insert and in AudioSuite |
| [presets](https://github.com/emulette/plugframe/blob/v0.4.1/examples/presets/README.md) | A saturator with factory presets, the user's default, user presets and A/B |
| [analysis](https://github.com/emulette/plugframe/blob/v0.4.1/examples/analysis/README.md) | An analysis AudioSuite plugin that measures the clips selected in Pro Tools |
| [window](https://github.com/emulette/plugframe/blob/v0.4.1/examples/window/README.md) | The plugin's editor in an app window of its own |
| [synth](https://github.com/emulette/plugframe/blob/v0.4.1/examples/synth/README.md) | An instrument: voices, notes at their frames, velocity, pitch bend, the sustain pedal and note expressions |
| [chords](https://github.com/emulette/plugframe/blob/v0.4.1/examples/chords/README.md) | A MIDI effect without audio, which plays a chord for each note and sends it on |

## Crates

| Crate | Role |
|---|---|
| `plugframe` | The plugin API: parameters, the processor, state, presets, the bypass, the transport, the editor's context |
| `plugframe-vst3` | Exports a plugin as a VST3 plugin |
| `plugframe-clap` | Exports a plugin as a CLAP plugin |
| `plugframe-glue` | Builds a plugin as an Audio Unit (macOS) and an AAX plugin |
| `plugframe-ui` | An egui editor drawn by Metal, Direct3D 11 and OpenGL, with widgets, menus and system dialogs |
| `cargo-plugframe` | `cargo plugframe`: builds the bundles and runs the format validators |

## Third-party notices

Your bundles carry your dependencies' code, and their licenses ask for their notices. Generate them, for example with
[cargo-about](https://github.com/EmbarkStudios/cargo-about), and list the file under `resources` in
`[package.metadata.plugframe]`; `cargo plugframe` copies it into every bundle but the Windows and Linux CLAP files,
which are one file each and carry none, so ship the notices beside them. An Audio Unit also carries Apple's
AudioUnitSDK (Apache-2.0). An editor carries egui's fonts unless `plugframe-ui`'s `default-fonts` feature is off: Ubuntu Light (Ubuntu Font Licence
1.0), Hack (MIT, and the Bitstream Vera License for the glyphs it takes from Bitstream Vera) and egui's icons, a subset
of emoji-icon-font (MIT); with egui's `monochrome_emoji_fonts` feature on, also Noto Emoji (SIL Open Font License 1.1)
and the whole of emoji-icon-font. On macOS an editor also carries the AccessKit macOS adapter that `plugframe-ui` has
a copy of (MIT or Apache-2.0), part of it derived from Chromium (a BSD-style license): a tool that gathers notices from
your dependencies lists `plugframe-ui`'s license alone, so add the copy's, which `plugframe-ui`'s package carries in
`src/macos/accesskit/`. `cargo plugframe aax` adds the AAX SDK's notice itself.

## Contributing

Issues and pull requests are welcome. Please read [CONTRIBUTING.md](https://github.com/emulette/plugframe/blob/v0.4.1/CONTRIBUTING.md) first.

## License

Licensed under either the [Apache License, Version 2.0](https://github.com/emulette/plugframe/blob/v0.4.1/LICENSE-APACHE) or the [MIT license](https://github.com/emulette/plugframe/blob/v0.4.1/LICENSE-MIT), at your
option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this project by you, as
defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
