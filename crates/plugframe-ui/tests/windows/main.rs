//! The editor in a host's window on Windows, which the test shows and takes the messages of.

#![cfg(windows)]

mod host;

use std::cell::Cell;
use std::rc::Rc;

use plugframe_ui::editor;
use plugframe_ui::egui::vec2;

use host::Host;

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
