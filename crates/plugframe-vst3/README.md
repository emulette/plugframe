# plugframe-vst3

Exports a [plugframe](https://github.com/emulette/plugframe/blob/v0.3.5/README.md) plugin as VST3, on the [`vst3`](https://crates.io/crates/vst3) bindings
(MIT OR Apache-2.0).

A plugin implements `plugframe::Plugin` and this crate's `Vst3Plugin` (its class id and subcategories), and exports
itself:

```rust
impl plugframe_vst3::Vst3Plugin for Gain {
    const CLASS_ID: [u32; 4] = [0x5046_4741, 0x494E_0001, 0x8A2C_7E31, 0x1D0F_6B52];
    const SUBCATEGORIES: &'static str = "Fx|Tools";
}

plugframe_vst3::export!(Gain);
```

Hosts get:

- one class that is both the processor and its edit controller
- the audio buses of the plugin's layouts: an instrument's output alone, none for a MIDI effect
- event buses for a plugin that takes or sends notes and MIDI, its controllers, pressure and pitch bend as hidden
  parameters (`IMidiMapping`), and its note expressions, with MPE's pitch bend, CC74 and pressure mapped to the tuning,
  the brightness and the pressure (`INoteExpressionPhysicalUIMapping`); a host that ignores `kIsHidden` lists those
  2,080 parameters with the plugin's own. A controller reaches the plugin only as it changes: one the host sends again
  at the value it has, as a pedal pressed again, is no parameter change, and the plugin gets it once. Each starts at 0,
  the pitch bend at its centre, so a first value of 0 does not reach the plugin: take every controller as 0 until an
  event says otherwise. Channel mode messages, 120 to 127, as All Notes Off, reach it each time the host sends them
- the parameters, in a unit for each group, and the host bypass
- the factory presets as a program list
- the state, latency, tail, transport and the editor

`cargo plugframe bundle` builds the `.vst3`.

[plugframe](https://github.com/emulette/plugframe/blob/v0.3.5/README.md) · [start guide](https://github.com/emulette/plugframe/blob/v0.3.5/template/README.md) · [API docs](https://docs.rs/plugframe-vst3/0.3.5/plugframe_vst3/)

Licensed under either the [Apache License, Version 2.0](https://github.com/emulette/plugframe/blob/v0.3.5/LICENSE-APACHE) or the [MIT license](https://github.com/emulette/plugframe/blob/v0.3.5/LICENSE-MIT),
at your option.
