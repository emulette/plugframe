# plugframe-clap

Exports a [plugframe](https://github.com/emulette/plugframe/blob/v0.3.9/README.md) plugin as CLAP, on [clack](https://github.com/prokopyl/clack)
(MIT OR Apache-2.0).

A plugin implements `plugframe::Plugin` and this crate's `ClapPlugin` (its id, description and features), and exports
itself:

```rust
impl plugframe_clap::ClapPlugin for Gain {
    const ID: &'static str = "dev.plugframe.example.gain";
    const DESCRIPTION: &'static str = "A gain";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[plugframe_clap::features::UTILITY];
}

plugframe_clap::export!(Gain);
```

Hosts get:

- the audio ports, the parameters in a module for each group, and the host bypass
- the addresses of the plugin's page, its manual and its support page (`Plugin::URL`, `MANUAL_URL`, `SUPPORT_URL`)
- the factory presets through preset discovery, with the creator, description and tags of each
- the state, latency, tail, render mode and the editor
- the gain reduction, for a plugin with `Plugin::GAIN_REDUCTION_METER` (the draft `gain-adjustment-metering`)
- the curves, for a plugin with `Plugin::CURVES` (the draft `mini-curve-display`)
- a way to tell the plugin the octave of middle C and its place in the project (the drafts `octave-number` and
  `project-location`)

`cargo plugframe bundle` builds the `.clap`.

[plugframe](https://github.com/emulette/plugframe/blob/v0.3.9/README.md) · [start guide](https://github.com/emulette/plugframe/blob/v0.3.9/template/README.md) · [API docs](https://docs.rs/plugframe-clap/0.3.9/plugframe_clap/)

Licensed under either the [Apache License, Version 2.0](https://github.com/emulette/plugframe/blob/v0.3.9/LICENSE-APACHE) or the [MIT license](https://github.com/emulette/plugframe/blob/v0.3.9/LICENSE-MIT),
at your option.
