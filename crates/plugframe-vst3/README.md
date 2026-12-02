# plugframe-vst3

The VST3 adapter of [plugframe](https://github.com/emulette/plugframe/blob/v0.1.3/README.md): it gives a plugframe plugin to VST3 hosts, on the
[`vst3`](https://crates.io/crates/vst3) bindings (MIT OR Apache-2.0), as one class that is the processor and its own
edit controller.

A plugin implements `plugframe::Plugin` and this crate's `Vst3Plugin` (its class id and subcategories), and exports
itself from its `cdylib`:

```rust
impl plugframe_vst3::Vst3Plugin for Gain {
    const CLASS_ID: [u32; 4] = [0x5046_4741, 0x494E_0001, 0x8A2C_7E31, 0x1D0F_6B52];
    const SUBCATEGORIES: &'static str = "Fx|Tools";
}

plugframe_vst3::export!(Gain);
```

Hosts see the plugin's parameters, in a unit for each of their groups, and the host bypass; the factory presets as a
program list; the state, a preset's or a project's as the host's stream says; the latency, the tail, the transport
and the editor. `cargo plugframe bundle` makes the `.vst3` bundle and `cargo plugframe validate` checks it with
Steinberg's validator and pluginval.

plugframe 0.1.3 builds for macOS on Apple Silicon and Windows x64 with Rust 1.99 or newer. The
[README](https://github.com/emulette/plugframe/blob/v0.1.3/README.md) has the whole picture, and [`llms.txt`](https://github.com/emulette/plugframe/blob/v0.1.3/llms.txt) the API's contract.

Licensed under either the Apache License, Version 2.0 or the MIT license, at your option.
