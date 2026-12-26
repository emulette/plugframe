# plugframe-ui

[egui](https://github.com/emilk/egui) editors for [plugframe](https://github.com/emulette/plugframe/blob/v0.3.9/README.md) plugins, drawn with Metal on macOS,
Direct3D 11 on Windows and OpenGL on Linux, in a host's window or in an app window of their own.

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

- widgets bound to parameters, whose changes reach the host as edits: a slider goes to the pointer, moves finely with
  Shift, ⌘ or Ctrl held, sets the default on a double-click and turns with the wheel
- a pad of two parameters, moved the same way
- a level meter that falls between peaks and holds the last one
- a piano's keyboard that gives the notes played on it and shows those that sound
- the same fine drags and wheel for a knob the plugin draws itself
- zoom, and resizing by the edges within limits
- the system's menus and file dialogs, and windows and popups beside the editor
- files dragged out of the editor, into the host's tracks or a folder
- egui's links, which open in the user's browser
- text fields that show an input method's composition, such as Korean, as it is typed
- the keys the editor names, while the host's other shortcuts go on working
- keys by their place on the keyboard as well as by what they type, for shortcuts on any layout
- the pointer held in its place, hidden, while a knob is dragged past the edge of the screen
- touch on Windows: a finger drags as the mouse does, and two give egui's zoom and pan gestures
- redraws when the host automates a parameter or the plugin's data changes, or at once when another thread wakes it
- the same editor in an app window of its own (`EguiEditor::run`), which takes dropped files

The default feature `default-fonts` carries egui's fonts.

[plugframe](https://github.com/emulette/plugframe/blob/v0.3.9/README.md) · [start guide](https://github.com/emulette/plugframe/blob/v0.3.9/template/README.md) · [API docs](https://docs.rs/plugframe-ui/0.3.9/plugframe_ui/)

Licensed under either the [Apache License, Version 2.0](https://github.com/emulette/plugframe/blob/v0.3.9/LICENSE-APACHE) or the [MIT license](https://github.com/emulette/plugframe/blob/v0.3.9/LICENSE-MIT),
at your option.
