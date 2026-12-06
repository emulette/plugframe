# plugframe-ui

Editors for [plugframe](https://github.com/emulette/plugframe/blob/v0.1.8/README.md) plugins, drawn with [egui](https://github.com/emilk/egui) by Metal on macOS and
Direct3D 11 on Windows, in a host's view or in a window of their own.

A plugin returns an editor from `Plugin::editor`; its update lays out each frame with egui, which is egui itself, not a
wrapper:

```rust
fn editor(&self) -> Option<Box<dyn Editor>> {
    Some(Box::new(plugframe_ui::editor(vec2(320.0, 120.0), (), |ui, _state, frame| {
        egui::CentralPanel::default().show(ui, |ui| {
            plugframe_ui::widgets::slider(ui, frame, GAIN);
        });
    })))
}
```

Widgets bound to a parameter reach the host as edits; the editor zooms (`Frame::set_zoom`), opens at a zoom the plugin
kept, knows the size that fits the screen, resizes by its edges within its limits, learns whether the host refused a
size or the user dragged it, takes the keys when it asks (`Frame::take_keys`), shows the text an input method composes
in a field on Windows, redraws when the host automates a parameter or its data changes, opens the system's menus and
dialogs, and opens windows beside it. Its update is tested
without a window (`Frame::detached`). An app opens the same editor in a window of
its own (`EguiEditor::run`), which takes the files dropped on it. The default feature `default-fonts` carries egui's
fonts.

plugframe 0.1.8 builds for macOS on Apple Silicon and Windows x64 with Rust 1.99 or newer. The
[README](https://github.com/emulette/plugframe/blob/v0.1.8/README.md) has the whole picture, and the [API documentation](https://docs.rs/plugframe-ui/0.1.8/plugframe_ui/) the details.

Licensed under either the Apache License, Version 2.0 or the MIT license, at your option.
