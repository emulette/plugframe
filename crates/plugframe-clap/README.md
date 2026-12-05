# plugframe-clap

The CLAP adapter of [plugframe](https://github.com/emulette/plugframe/blob/v0.1.7/README.md): it gives a plugframe plugin to CLAP hosts, on
[clack](https://github.com/prokopyl/clack) (MIT OR Apache-2.0).

A plugin implements `plugframe::Plugin` and this crate's `ClapPlugin` (its id, description and features), and exports
itself from its `cdylib`:

```rust
impl plugframe_clap::ClapPlugin for Gain {
    const ID: &'static str = "dev.plugframe.example.gain";
    const DESCRIPTION: &'static str = "A gain";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[plugframe_clap::features::UTILITY];
}

plugframe_clap::export!(Gain);
```

Hosts see the plugin's audio ports, its parameters, each in the module of its group, and the host bypass; the factory
presets through a preset-discovery provider and preset-load; the state, a preset's or a project's as the host's state
context says; the latency, the tail, the render mode and the editor. `cargo plugframe bundle` makes the `.clap` bundle
and `cargo plugframe validate` checks it with clap-validator.

plugframe 0.1.7 builds for macOS on Apple Silicon and Windows x64 with Rust 1.99 or newer. The
[README](https://github.com/emulette/plugframe/blob/v0.1.7/README.md) has the whole picture, and [`llms.txt`](https://github.com/emulette/plugframe/blob/v0.1.7/llms.txt) the API's contract.

Licensed under either the Apache License, Version 2.0 or the MIT license, at your option.
