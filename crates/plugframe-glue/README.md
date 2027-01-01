# plugframe-glue

Builds a [plugframe](https://github.com/emulette/plugframe/blob/v0.4.4/README.md) plugin as an Audio Unit v2 on macOS and an AAX plugin on macOS and Windows: an
insert, and, where the manifest gives an effect AudioSuite or analysis ids, an AudioSuite plugin that processes, and
for a plugin with an `Analysis` analyses the clip when the user presses Analyze.

A plugin's crate also builds as a `staticlib`, and exports the one function that knows its type:

```rust
plugframe_glue::export!(Gain);
```

The crate builds without its C ABI, and `export!` exports nothing, where the environment variable `PLUGFRAME_BUNDLE` is
set: `cargo plugframe bundle` sets it, as a VST3 or CLAP bundle takes nothing of them. A bundler of its own that links
the static library sets it only for the VST3 and CLAP library.

`cargo plugframe au` and `cargo plugframe aax --aax-sdk <folder>` do the build. They need CMake, and Xcode's command line
tools on macOS or Visual Studio's C++ tools on Windows. The crate carries Apple's AudioUnitSDK (Apache-2.0), with the
changes its files note. It does not carry the AAX SDK, which you download from Avid. Keep every plugframe crate on the
same version: the glue's C ABI changes between releases.

- In Logic Pro, the sliders in Controls view use a linear scale so their initial positions match the values on
  first edit. The plugin's own editor and other AU hosts keep their curves.
- Logic Pro tells an AU it is not recording while it records, and applies a new AU latency only once playback starts
  again.
- Pro Tools keeps one state for a session and a .tfx preset, so `Plugin::restore` gets a project's bytes as
  `StateKind::Preset`.
- An AU host asks for one state for its projects and its presets too: `Plugin::restore` gets a preset's as
  `StateKind::Preset` once the host has set the instance's state as a document's, as Logic Pro does as it opens a
  project, and before that as `StateKind::Project`.
- An AU host may map MIDI messages to the parameters of a unit that takes notes and MIDI, one a parameter, or have the
  unit learn the next message for one, through Apple's parameter MIDI mapping properties
  (`kAudioUnitProperty_AllParameterMIDIMappings` and those beside it): each message sets its parameters at its frame, as
  automation does, and reaches the plugin too. A toggle acts on the mapped message, so a host can choose a note's
  start or its end. Setting the whole table with an invalid mapping fails and keeps the current table. A project keeps
  the mappings, and a preset loaded as `StateKind::Preset` leaves them as they are.

[plugframe](https://github.com/emulette/plugframe/blob/v0.4.4/README.md) · [start guide](https://github.com/emulette/plugframe/blob/v0.4.4/template/README.md) · [API docs](https://docs.rs/plugframe-glue/0.4.4/plugframe_glue/)

Licensed under either the [Apache License, Version 2.0](https://github.com/emulette/plugframe/blob/v0.4.4/LICENSE-APACHE) or the [MIT license](https://github.com/emulette/plugframe/blob/v0.4.4/LICENSE-MIT),
at your option.
