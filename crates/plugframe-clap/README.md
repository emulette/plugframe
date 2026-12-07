# plugframe-clap

Exports a [plugframe](https://github.com/emulette/plugframe/blob/v0.1.10/README.md) plugin as CLAP, on [clack](https://github.com/prokopyl/clack)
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
- the factory presets through preset discovery
- the state, latency, tail, render mode and the editor

`cargo plugframe bundle` builds the `.clap`.

[plugframe](https://github.com/emulette/plugframe/blob/v0.1.10/README.md) · [start guide](https://github.com/emulette/plugframe/blob/v0.1.10/template/README.md) · [API docs](https://docs.rs/plugframe-clap/0.1.10/plugframe_clap/)

Licensed under either the [Apache License, Version 2.0](https://github.com/emulette/plugframe/blob/v0.1.10/LICENSE-APACHE) or the [MIT license](https://github.com/emulette/plugframe/blob/v0.1.10/LICENSE-MIT),
at your option.
