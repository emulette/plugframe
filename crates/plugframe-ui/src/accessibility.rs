//! The editor's accessibility: egui's AccessKit tree of the editor's widgets, which the platform's adapter gives
//! screen readers and the tools that work a screen through the accessibility API. egui builds the tree only once a
//! reader asks for it, and a reader's actions, as pressing a button, come back to egui as its input.

use std::mem;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use accesskit::{ActionHandler, ActionRequest, ActivationHandler, TreeUpdate};
use egui::{Context, Event, RawInput};

use crate::platform::accessibility::Adapter;
use crate::windowing::{WindowContext, WindowWaker};

/// What a reader asked for, from whichever thread the platform calls the handlers on.
#[derive(Default)]
struct Asked {
    /// The tree, which egui builds from the next frame on.
    tree: AtomicBool,
    /// The actions since the last frame.
    actions: Mutex<Vec<ActionRequest>>,
}

impl Asked {
    /// Has `egui` build the tree from this frame on once a reader asked for it, and gives it a reader's actions in
    /// `input`.
    fn give(&self, egui: &Context, input: &mut RawInput) {
        if self.tree.swap(false, Ordering::Relaxed) {
            egui.enable_accesskit();
        }
        let actions = mem::take(&mut *self.actions.lock().unwrap_or_else(PoisonError::into_inner));
        input
            .events
            .extend(actions.into_iter().map(Event::AccessKitActionRequest));
    }
}

/// A reader asks for the tree: the window draws a frame, which builds it.
struct Activation {
    asked: Arc<Asked>,
    waker: WindowWaker,
}

impl ActivationHandler for Activation {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.asked.tree.store(true, Ordering::Relaxed);
        self.waker.request_redraw();
        None
    }
}

/// A reader acts on a widget: the window draws a frame, which gives egui the action.
struct Actions {
    asked: Arc<Asked>,
    waker: WindowWaker,
}

impl ActionHandler for Actions {
    fn do_action(&mut self, request: ActionRequest) {
        self.asked
            .actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request);
        self.waker.request_redraw();
    }
}

/// One window's accessibility.
pub(crate) struct Accessibility {
    adapter: Adapter,
    asked: Arc<Asked>,
}

impl Accessibility {
    /// The accessibility of `window`, as it opens; `None` where the platform's adapter cannot answer for it, as for a
    /// window already shown.
    pub(crate) fn new(window: &WindowContext) -> Option<Self> {
        let asked = Arc::new(Asked::default());
        let activation = Activation {
            asked: Arc::clone(&asked),
            waker: window.waker(),
        };
        let actions = Actions {
            asked: Arc::clone(&asked),
            waker: window.waker(),
        };
        let Some(adapter) = Adapter::new(window, activation, actions) else {
            log::warn!(
                "screen readers do not see the editor's window: the platform's accessibility adapter could not take it"
            );
            return None;
        };
        Some(Self { adapter, asked })
    }

    /// Before a frame: has `egui` build the tree once a reader asked for it, and gives it a reader's actions in `input`.
    pub(crate) fn before_frame(&self, egui: &Context, input: &mut RawInput) {
        self.asked.give(egui, input);
    }

    /// After a frame: gives the reader the tree egui built, if it built one.
    pub(crate) fn after_frame(&mut self, update: Option<TreeUpdate>) {
        if let Some(update) = update {
            self.adapter.update(update);
        }
    }

    /// Tells the reader whether the window has the keyboard.
    pub(crate) fn focus(&mut self, focused: bool) {
        self.adapter.focus(focused);
    }
}

#[cfg(test)]
mod tests {
    use accesskit::{Action, Role, TreeId};
    use egui::Id;

    use super::*;

    #[test]
    fn a_reader_can_press_a_button_in_the_tree_it_asked_for() {
        let egui = Context::default();
        let asked = Asked::default();
        let frame = || {
            let mut input = RawInput::default();
            asked.give(&egui, &mut input);
            let mut clicked = false;
            let mut output = egui.run_ui(input, |ui| clicked = ui.button("Play").clicked());
            output.textures_delta.clear();
            (output.platform_output.accesskit_update, clicked)
        };
        assert!(frame().0.is_none());
        asked.tree.store(true, Ordering::Relaxed);
        let (update, clicked) = frame();
        assert!(!clicked);
        let tree = update.expect("a reader asked for the tree");
        let &(target_node, _) = tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::Button)
            .expect("the reader sees the button");
        asked
            .actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(ActionRequest {
                action: Action::Click,
                target_tree: tree.tree_id,
                target_node,
                data: None,
            });
        assert!(frame().1);
        assert!(!frame().1);
    }

    #[test]
    fn a_reader_s_actions_reach_egui_in_the_next_frame_s_input_once() {
        let egui = Context::default();
        let asked = Asked::default();
        let request = ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: Id::NULL.accesskit_id(),
            data: None,
        };
        asked
            .actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request.clone());
        let given = || {
            let mut input = RawInput::default();
            asked.give(&egui, &mut input);
            input.events
        };
        assert_eq!(given(), [Event::AccessKitActionRequest(request)]);
        assert!(given().is_empty());
    }
}
