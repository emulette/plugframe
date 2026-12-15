# Presets of every kind

This example is a saturator (drive, a tone low-pass, mix and output level) that shows the presets a plugin can have: the
factory presets, a default the user saves for new instances, a comparison of two settings (A/B) and the base of presets
of the user's own, and how a setting of the view stays out of all of them. It assumes you read the how-to of
[`examples/gain`](../gain/README.md) and does not repeat it.

Code: [`src/lib.rs`](src/lib.rs) and [`src/editor.rs`](src/editor.rs). Bundle tests: [`tests/it`](tests/it).
Integration tests: [`tests/sound.rs`](tests/sound.rs) and [`tests/default.rs`](tests/default.rs).

## 1. Factory presets

A factory preset is an id, a name and the plain values it gives some parameters, by parameter id: dB, Hz and percent, as the
parameters read them. The preset's id is what hosts know it by, as a CLAP host's load key, so it stays the same when the
name is translated or corrected. The parameters it does not name take their defaults, so "Subtle" also puts the tone and
the output at theirs. A parameter id that names no parameter, or one excluded from presets (step 4), and two presets of one id or
one name stop the build:

```rust
pub const FACTORY_PRESETS: [Preset; 4] = [
    Preset::new("subtle", "Subtle", &[("drive", 3.0), ("mix", 50.0)]),
    // ...
];

impl Plugin for Saturator {
    const PRESETS: &'static [Preset] = &FACTORY_PRESETS;
    // ...
}
```

VST3, CLAP and AU hosts list them in their preset menus, and choosing one there sets the parameters as the preset
says; AAX hosts do not see them. The editor offers them with a
widget, which applies the one chosen as the user's edits, so the host records them for automation and undo:

```rust
widgets::presets(ui, frame, &FACTORY_PRESETS);
```

## 2. The user's default

A new instance starts at the parameters' declared defaults unless `Plugin::initial_values` sets them. Here it reads the
file `Default.preset` in the plugin's folder among the user's application data, which `plugframe::support_folder::path`
names (`~/Library/Application Support/<name>` on macOS, `%APPDATA%\<name>` on Windows), as `Settings`, and sets the
parameters presets hold. A parameter the file does not name takes its default, and with no file the defaults stand:

```rust
fn initial_values(&self, parameters: &Parameters) {
    let Some(settings) = user_default() else { return };
    for (index, parameter) in PARAMETERS.iter().enumerate().filter(|(_, p)| p.in_presets()) {
        parameters.set_plain(index, settings.value(parameter));
    }
}
```

plugframe calls it once, as the host makes the instance and never on the audio thread, so it may read a file; the
processor's `process` still does no I/O. A host's reset of a parameter still goes to the declared default, and a state
the host restores replaces these values: the user's default is where a new instance starts, not what a project holds.

The editor's "Save as default" button writes the settings now to that file, as `Settings::to_text` gives them, one
`<id> = <value>` a line. File I/O is fine in the editor's update, which runs on the host's main thread:

```rust
save_default(&frame.context().settings())
```

## 3. Presets of the user's own, and A/B

`context.settings()` takes the values of the parameters presets hold as a `Settings`, and `context.apply_settings` gives
them back as the user's edits: a parameter already at its value is left alone, and one the settings do not name goes to
its default. That is all a preset of the user's own or an A/B comparison needs. `Settings` is also text (`to_text`,
`from_text`), so a user's preset can be a file each in the plugin's folder, its place asked for with
`plugframe_ui::dialogs` from `frame.after`.

The A/B comparison keeps a `Settings` in each of two slots in the editor's state, which lives as long as the instance.
Switching saves the current settings into the slot left and applies the other's, if it has any; a slot not used yet
holds none, so B starts as a copy of A:

```rust
fn switch_to(&mut self, slot: usize, context: &EditorContext) {
    self.slots[self.active] = Some(context.settings());
    if let Some(settings) = &self.slots[slot] {
        context.apply_settings(settings);
    }
    self.active = slot;
}
```

"Copy A to B" gives B what A holds: the settings now, while A is in use, or what A saved, applied, while B is.

## 4. A setting of the view

Presets hold the sound. "Curve" is a toggle that has the editor draw the saturation's curve: a setting of the view, so
it is declared with `excluded_from_presets`:

```rust
Parameter::new("curve", "Curve", Range::Toggle, 0.0).excluded_from_presets(),
```

A preset leaves it out wherever one is made or applied: a factory preset's values (naming it does not build), the
settings the editor takes and gives back (so the default file and both A/B slots), and the state of a host that says it
saves a preset (CLAP's state context, a VST3 stream's state type, an AU's presets, a Pro Tools .tfx preset). Applying a
preset, switching A and B or starting from the default leaves it as it is, so choosing "Warm" does not hide the curve. A
project's state still holds it, as the user left it. A VST3 host that does not give its streams a state type does not
say whether it saves a preset or a project, so plugframe takes its states as the project's, which hold it. The host's
bypass is left out of presets the same way, without a declaration.

## 5. Build and check

From the workspace root, with this repository's cargo-plugframe, the one its glue is made for:

```sh
cargo install --locked --path crates/cargo-plugframe     # installs it
cargo plugframe bundle -p plugframe-example-presets      # target/bundles/plugframe Presets.vst3 and .clap
cargo plugframe validate -p plugframe-example-presets    # Steinberg's validator, clap-validator, pluginval
cargo test -p plugframe-example-presets                  # the tests, once the bundles are built
```

The bundle tests in `tests/it` load the bundles with plughost: the state a host saves as a preset or as the project
brings the sound back, the preset's without the view setting where the host says it is a preset. `tests/sound.rs`
checks with `plugframe::testing::TestHost` that a hot input stays below full scale and that no mix passes the input.
`tests/default.rs` checks that a new instance starts from a `Default.preset` in a home folder of the test's own; it is
alone in its file because it sets the process's environment.
