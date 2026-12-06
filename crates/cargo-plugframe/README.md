# cargo-plugframe

`cargo plugframe` builds a [plugframe](https://github.com/emulette/plugframe/blob/v0.1.7/README.md) plugin package's bundles, signs them ad hoc on macOS, and runs
the format validators on them.

```sh
cargo install --locked cargo-plugframe --version 0.1.7
cargo plugframe bundle      # target/bundles/<name>.vst3 and .clap
cargo plugframe validate    # Steinberg's VST3 validator, clap-validator and pluginval
cargo plugframe au          # macOS: <name>.component
cargo plugframe validate-au # macOS: auval and pluginval
cargo plugframe aax --aax-sdk <folder>   # <name>.aaxplugin
```

The package's manifest names the bundles and gives the codes the AU registry and Pro Tools know the plugin by, in
`[package.metadata.plugframe]`. The validators are built from their sources, and pluginval downloaded and checked
against a fixed SHA-256, the first time each is needed. Building the Audio Unit, the AAX plugin and the validators takes
CMake, and Xcode on macOS or Visual Studio's C++ tools on Windows; the AAX plugin takes the AAX SDK, which developers
download from Avid. Distribution signing and notarization are the distributor's.

plugframe 0.1.7 builds for macOS on Apple Silicon and Windows x64 with Rust 1.99 or newer. The
[README](https://github.com/emulette/plugframe/blob/v0.1.7/README.md) has the whole picture and the [template](https://github.com/emulette/plugframe/blob/v0.1.7/template/README.md) the start guide.

Licensed under either the Apache License, Version 2.0 or the MIT license, at your option.
