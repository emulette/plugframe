# plugframe-glue

Builds a [plugframe](https://github.com/emulette/plugframe/blob/v0.1.10/README.md) plugin as an Audio Unit v2 on macOS and an AAX plugin on macOS and Windows: an
insert, a processing AudioSuite plugin and, for a plugin with an `Analysis`, an analysis AudioSuite plugin.

A plugin's crate also builds as a `staticlib`, and exports the one function that knows its type:

```rust
plugframe_glue::export!(Gain);
```

`cargo plugframe au` and `cargo plugframe aax --aax-sdk <folder>` do the build. They need CMake, and Xcode on macOS or
Visual Studio's C++ tools on Windows. The crate carries Apple's AudioUnitSDK (Apache-2.0). It does not carry the AAX
SDK, which you download from Avid. Keep every plugframe crate on the same version: the glue's C ABI changes between
releases.

- Logic Pro tells an AU it is not recording while it records, and applies a new AU latency only once playback starts
  again.
- Pro Tools keeps one state for a session and a .tfx preset, so `Plugin::restore` gets a project's bytes as
  `StateKind::Preset`.

[plugframe](https://github.com/emulette/plugframe/blob/v0.1.10/README.md) · [start guide](https://github.com/emulette/plugframe/blob/v0.1.10/template/README.md) · [API docs](https://docs.rs/plugframe-glue/0.1.10/plugframe_glue/)

Licensed under either the [Apache License, Version 2.0](https://github.com/emulette/plugframe/blob/v0.1.10/LICENSE-APACHE) or the [MIT license](https://github.com/emulette/plugframe/blob/v0.1.10/LICENSE-MIT),
at your option.
