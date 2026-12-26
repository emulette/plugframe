//! The editor in a host's window on Windows, which the test shows and takes the messages of.

#![cfg(windows)]

mod host;

use std::cell::Cell;
use std::rc::Rc;

use plugframe_ui::editor;
use plugframe_ui::egui::vec2;
use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_DPICHANGED_AFTERPARENT};

use host::{Host, place};

#[test]
fn an_editor_larger_than_the_host_s_window_draws_when_asked_and_leaves_the_queue_empty() {
    let host = Host::new((100, 60));
    let (drawn, asked) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
    let (draws, asks) = (Rc::clone(&drawn), Rc::clone(&asked));
    let editor = editor(vec2(400.0, 300.0), (), move |_, (), _| {
        draws.set(draws.get() + 1);
    })
    .redraw_when(move |()| asks.take());
    let open = host.open(editor);
    for _ in 0..10 {
        let before = drawn.get();
        asked.set(true);
        host.until(|| !asked.get() && drawn.get() > before);
    }
    drop(open);
}

#[test]
fn an_editor_told_of_its_host_s_dpi_keeps_its_place_and_size_at_the_same_one() {
    let host = Host::new((400, 300));
    let shown = Rc::new(Cell::new((0.0, vec2(0.0, 0.0))));
    let shows = Rc::clone(&shown);
    let open = host.open(editor(vec2(200.0, 100.0), (), move |ui, (), frame| {
        shows.set((ui.ctx().pixels_per_point(), frame.size()));
    }));
    let window = host.editor_window();
    let before = (shown.get(), place(window));
    // SAFETY: the window is this thread's, and the message has no arguments.
    unsafe { SendMessageW(window, WM_DPICHANGED_AFTERPARENT, None, None) };
    assert_eq!((shown.get(), place(window)), before);
    drop(open);
}
