# plugframe-glue

The C ABI and the C++ glue that build a [plugframe](https://github.com/emulette/plugframe/blob/v0.1.4/README.md) plugin as an Audio Unit v2 effect on macOS and an
AAX plugin on macOS and Windows: an insert, a processing AudioSuite plugin and, for a plugin with an `Analysis`, an
analysis AudioSuite plugin.

A plugin's crate builds as a `staticlib` too, and exports the one function that knows its type:

```rust
plugframe_glue::export!(Gain);
```

`cargo plugframe au` links it with this crate's C++ and Apple's AudioUnitSDK, which the crate carries (Apache-2.0), into
a `.component`; `cargo plugframe aax --aax-sdk <folder>` links it against the AAX SDK the developer downloads from Avid,
which the crate does not carry, into an `.aaxplugin`. The glue's C ABI is plugframe's own, between this crate's C++ and
Rust of the same version.

plugframe 0.1.4 builds for macOS on Apple Silicon and Windows x64 with Rust 1.99 or newer. The
[README](https://github.com/emulette/plugframe/blob/v0.1.4/README.md) has the whole picture, and [`llms.txt`](https://github.com/emulette/plugframe/blob/v0.1.4/llms.txt) the API's contract.

Licensed under either the Apache License, Version 2.0 or the MIT license, at your option.
