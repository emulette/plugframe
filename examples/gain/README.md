# A first plugin: a gain

This example is the smallest whole plugin: one parameter, a processor that ramps it so a change does not click, the
host's bypass, and an editor. The same crate becomes a VST3, a CLAP, an Audio Unit and an AAX plugin.

Code: [`src/lib.rs`](src/lib.rs). Manifest: [`Cargo.toml`](Cargo.toml).

## 1. The crate

A plugin is a library built as a `cdylib`, which the VST3 and CLAP bundles carry, and a `staticlib`, which the AU and
AAX bundles link with plugframe's C++ glue:

```toml
[lib]
crate-type = ["lib", "cdylib", "staticlib"]
```

It depends on `plugframe` (the plugin API), `plugframe-vst3`, `plugframe-clap` and `plugframe-glue` (one per format;
the glue serves AU and AAX), and `plugframe-ui` for an egui editor.

The manifest names the bundles and gives the codes hosts know the plugin by. Each plugin needs codes of its own, and
changing one later drops the plugin from the sessions made with it:

```toml
[package.metadata.plugframe]
name = "plugframe Gain"
bundle-id = "dev.plugframe.example.gain"

[package.metadata.plugframe.au]
subtype = "PfGn"        # four characters, the plugin's
manufacturer = "Pfrm"   # four characters, the vendor's
vendor = "plugframe"

[package.metadata.plugframe.aax]
manufacturer = "Pfrm"
product = "PfGn"
vendor = "plugframe"
category = "effect"

[package.metadata.plugframe.aax.layouts]   # an id for each of the plugin's layouts
mono = { insert = "PfG1" }
stereo = { insert = "PfG2" }
lcr = { insert = "PfG3" }
# ... and quad, "5.0", "5.1", "7.0", "7.1", "5.1.2", "5.1.4", "7.1.2", "7.1.4", "9.1.6", "7.0.2", "7.1.6",
# lcrs, "6.0", "6.1", "7.0_sdds", "7.1_sdds", "5.0.2", "5.0.4", "7.0.4", "7.0.6", "9.0.4", "9.1.4", "9.0.6"
# and ambisonics1 to ambisonics7
```

## 2. Parameters

The parameters are a constant list, in the order hosts show them. A parameter's `id` is what sessions save, so it
never changes once the plugin is out:

```rust
const PARAMETERS: [Parameter; 1] = [Parameter::new(
    "gain",
    "Gain",
    Range::Linear { min: -24.0, max: 12.0 },
    0.0,
)
.with_unit("dB")];
```

The code names each parameter by a typed handle, made from the list. `Param<f64>` reads a linear, logarithmic, skewed
or tapered range; a handle whose type does not fit its parameter's range stops the build. plugframe adds the host's
bypass after the plugin's parameters, and `Param::bypass` names it:

```rust
pub const GAIN: Param<f64> = Param::new(&PARAMETERS, 0);
pub const BYPASS: Param<bool> = Param::bypass(&PARAMETERS);
```

## 3. The plugin and its processor

`Plugin` describes the plugin and makes its processor on the host's main thread, before processing starts; that is
where it allocates. The processor runs on the audio thread, and `process` must not allocate, lock, block or log:

```rust
fn processor(&self, setup: &Setup, parameters: &Parameters) -> Result<GainProcessor, PluginError> {
    Ok(GainProcessor {
        gain: Smoothed::new(units::db_to_gain(parameters.value(GAIN)) as f32, RAMP_SECONDS, setup.sample_rate),
    })
}
```

Each block, the processor reads the gain once, as its handle's type, and ramps to it sample by sample:

```rust
fn process(&mut self, block: &mut Block<'_, '_>) {
    self.gain.set_target(units::db_to_gain(block.value(GAIN)) as f32);
    // ... each frame: let gain = self.gain.advance(); channel[frame] *= gain;
}
```

A plugin takes mono and stereo unless it lists the speaker layouts it takes. A gain scales every channel alike, so it
lists them all, and the host picks the track's; `setup.layout` is the one it picked, and a block has its channels, in
plugframe's order whatever the format's, `Layout::speakers` naming the speaker each feeds:

```rust
const LAYOUTS: &'static [Layout] = &[Layout::Mono, Layout::Stereo, Layout::Lcr, /* ... */ Layout::Ambisonics7];
```

Pro Tools knows each layout's version by an id of its own, which the manifest gives in its `aax.layouts` table.

`reset` clears what the processor holds of the audio when the host asks; a gain holds nothing. The bypass needs no code:
plugframe keeps the processor running and, while bypassed, outputs the input, crossfading as it switches.

## 4. The editor

`plugframe_ui::editor(size, state, update)` makes an egui editor; `update` lays it out each frame. The widgets in
`plugframe_ui::widgets` are bound to a parameter's handle: they show its name, value and unit, and reach the host as
edits, so the host records automation and undo:

```rust
fn update(ui: &mut Ui, _state: &mut (), frame: &mut Frame<'_, ()>) {
    egui::CentralPanel::default().show(ui, |ui| {
        ui.heading("plugframe Gain");
        widgets::slider(ui, frame, GAIN);
        widgets::toggle(ui, frame, BYPASS);
    });
}
```

The slider goes to the pointer, moves finely with Shift held, or ⌘, on Windows and Linux Ctrl, and sets the default on a
double-click; the wheel turns it too. The documentation of `widgets` says how far.

## 5. The formats

Each format needs the ids it knows the plugin by, and an export:

```rust
impl Vst3Plugin for Gain {
    const CLASS_ID: [u32; 4] = [0x5046_4741, 0x494E_0001, 0x8A2C_7E31, 0x1D0F_6B52];
    const SUBCATEGORIES: &'static str = "Fx|Tools";
}

impl ClapPlugin for Gain {
    const ID: &'static str = "dev.plugframe.example.gain";
    const DESCRIPTION: &'static str = "A gain";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::UTILITY];
}

plugframe_vst3::export!(Gain);
plugframe_clap::export!(Gain);
plugframe_glue::export!(Gain);
```

## 6. Build and check

From the workspace root, with this repository's cargo-plugframe, the one its glue is made for:

```sh
cargo install --locked --path crates/cargo-plugframe  # installs it
cargo plugframe bundle -p plugframe-example-gain      # target/bundles/plugframe Gain.vst3 and .clap
cargo plugframe validate -p plugframe-example-gain    # Steinberg's validator, clap-validator, pluginval
cargo plugframe au -p plugframe-example-gain          # macOS: plugframe Gain.component
cargo plugframe validate-au -p plugframe-example-gain # macOS: auval and pluginval on the AU
cargo plugframe aax -p plugframe-example-gain         # with AAX_SDK_DIR: plugframe Gain.aaxplugin
plughost check "target/bundles/plugframe Gain.vst3"   # loads and plays it as a host does
```

Copy a bundle into the system's plugin folder to load it in a DAW; an AAX plugin loads only in Pro Tools Developer until its
distributor signs it with PACE.
