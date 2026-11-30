# A window of its own: the plugin's editor in an app

This example is a gain whose editor opens in two places: in a host's view, as any plugin's, and in a window of its own
that the example's app opens. Both are one editor, with the same screen code, renderer and window code, so an app that
shows what the plugin shows (a meter's app that measures files, say) keeps no copy of them. In the app's window the
editor lists the files dropped on it. The crate, the manifest, the parameter and the formats are as in
[gain](../gain/README.md)'s how-to.

Code: [`src/lib.rs`](src/lib.rs) (the plugin and its editor), [`src/main.rs`](src/main.rs) (the app). Tests:
[`tests/it`](tests/it) (the bundles), and the file names in `src/lib.rs`.

```sh
cargo run -p plugframe-example-window --bin plugframe-window
```

## 1. One editor

The editor is a function of the crate's, so that the plugin and the app make it the same way:

```rust
pub fn editor() -> EguiEditor<Dropped> {
    plugframe_ui::editor(SIZE, Dropped::default(), update)
}

impl Plugin for Windowed {
    fn editor(&self) -> Option<Box<dyn Editor>> {
        Some(Box::new(editor()))
    }
}
```

## 2. The app's window

`EguiEditor::run` opens the editor in a window of its own and runs it, on the main thread, until the user closes the
window. `Standalone` says how the window opens: its title, the least size it takes and whether the user may resize it.
It opens at the editor's size and zoom.

```rust
let window = Standalone::new(Windowed::NAME)
    .with_min_size(SIZE)
    .with_parameters(Arc::new(Parameters::new(Windowed::PARAMETERS)));
editor().run(window)
```

There is no host: without `with_parameters`, `frame.context()` has no parameters to read or change. With them, the
widgets bound to a parameter work as in a host, an edit setting the parameter alone, here in parameters of the app's
own. `frame.resize` resizes the window itself. The app logs to the plugin's log with `logging::start`, as
`src/main.rs` does.

## 3. Files dropped on the window

The app's window gives egui the files dragged over it as `RawInput::hovered_files`, and those dropped on it as
`RawInput::dropped_files`, as egui's own integrations do. The editor reads them with egui, without anything of
plugframe's:

```rust
let (hovering, names) = ui.ctx().input(|input| {
    (!input.raw.hovered_files.is_empty(), file_names(&input.raw.dropped_files))
});
```

A file's `path()` is where it is, and `bytes()` reads it. A host's view takes no files: in a host the editor says to
drop them on the app's window.

## 4. Keys and menus

In a host's view the keys go to the host, so that its shortcuts reach it, except while a field of the editor is typed
in. In the app's window the keys go to egui, not to another window, and on macOS the app's menu bar takes its shortcuts
with ⌘ first, as AppKit offers them. The menu bar, the app's bundle, its files and how it reads them are the app's own:
plugframe-ui opens the editor's window and runs it. An app that shares no screen code with a plugin is better made with
eframe.
