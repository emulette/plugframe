// Copyright 2022 The AccessKit Authors. All rights reserved.
// Licensed under the Apache License, Version 2.0 (found in
// the LICENSE-APACHE file) or the MIT license (found in
// the LICENSE-MIT file), at your option.

use accesskit::{Color, Point, Rect};
use accesskit_consumer::{NodeRef, TextPosition, TextRange};
use objc2_app_kit_v02::*;
use objc2_foundation_v02::{NSPoint, NSRange, NSRect, NSSize};
use objc2_v05::encode::{Encoding, RefEncode};
use objc2_v05::{msg_send, rc::Id, runtime::AnyObject};

pub(crate) fn from_ns_range<'a>(node: &'a NodeRef<'a>, ns_range: NSRange) -> Option<TextRange<'a>> {
    let pos = node.text_position_from_global_utf16_index(ns_range.location)?;
    let mut range = pos.to_degenerate_range();
    if ns_range.length > 0 {
        let end = ns_range.location.checked_add(ns_range.length)?;
        let end = node.text_position_from_global_utf16_index(end)?;
        range.set_end(end);
    }
    Some(range)
}

pub(crate) fn to_ns_range(range: &TextRange) -> NSRange {
    let start = range.start().to_global_utf16_index();
    let end = range.end().to_global_utf16_index();
    NSRange::from(start..end)
}

pub(crate) fn to_ns_range_for_character(pos: &TextPosition) -> NSRange {
    let mut range = pos.to_degenerate_range();
    if !pos.is_document_end() {
        range.set_end(pos.forward_to_character_end());
    }
    to_ns_range(&range)
}

/// `point` on the screen in `node`'s coordinates; `None` while the view is in no window.
pub(crate) fn from_ns_point(view: &NSView, node: &NodeRef, point: NSPoint) -> Option<Point> {
    let window = view.window()?;
    let point = window.convertPointFromScreen(point);
    let point = view.convertPoint_fromView(point, None);
    // AccessKit coordinates are in physical (DPI-dependent) pixels, but
    // macOS provides logical (DPI-independent) coordinates here.
    let factor = window.backingScaleFactor();
    let point = Point::new(
        point.x * factor,
        if view.isFlipped() {
            point.y * factor
        } else {
            let view_bounds = view.bounds();
            (view_bounds.size.height - point.y) * factor
        },
    );
    Some(node.transform().inverse() * point)
}

/// `rect` in the view on the screen; `None` while the view is in no window.
pub(crate) fn to_ns_rect(view: &NSView, rect: Rect) -> Option<NSRect> {
    let window = view.window()?;
    // AccessKit coordinates are in physical (DPI-dependent)
    // pixels, but macOS expects logical (DPI-independent)
    // coordinates here.
    let factor = window.backingScaleFactor();
    let rect = NSRect {
        origin: NSPoint {
            x: rect.x0 / factor,
            y: if view.isFlipped() {
                rect.y0 / factor
            } else {
                let view_bounds = view.bounds();
                view_bounds.size.height - rect.y1 / factor
            },
        },
        size: NSSize {
            width: rect.width() / factor,
            height: rect.height() / factor,
        },
    };
    let rect = view.convertRect_toView(rect, None);
    Some(window.convertRectToScreen(rect))
}

fn color_channel_to_f64(channel: u8) -> f64 {
    (channel as f64) / 255.0
}

// TODO: can be removed after updating objc2 to 0.6 which has proper `CGColor` support
#[repr(C)]
struct CGColor {
    _private: [u8; 0],
}

// SAFETY: a `CGColorRef` is a pointer to an opaque struct named CGColor, as the encoding says.
unsafe impl RefEncode for CGColor {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGColor", &[]));
}

pub(crate) fn to_color_attribute(color: Color) -> Id<AnyObject> {
    // SAFETY: each channel is within 0 to 1, as `color_channel_to_f64` gives it.
    let ns_color = unsafe {
        NSColor::colorWithSRGBRed_green_blue_alpha(
            color_channel_to_f64(color.red),
            color_channel_to_f64(color.green),
            color_channel_to_f64(color.blue),
            color_channel_to_f64(color.alpha),
        )
    };
    // SAFETY: NSColor's `CGColor` takes nothing and gives a `CGColorRef` that the color owns.
    let cg_color: *const CGColor = unsafe { msg_send![&ns_color, CGColor] };
    // SAFETY: a `CGColorRef` is a Core Foundation object, which an Objective-C retain retains, from the color, still
    // alive.
    unsafe { Id::retain(cg_color as *mut AnyObject) }.expect("a color has its CGColor")
}

#[cfg(test)]
mod tests {
    use accesskit::{Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate};
    use accesskit_consumer::Tree;

    use super::*;

    #[test]
    fn a_range_that_ends_past_the_text_or_the_largest_number_is_none() {
        let (field, run) = (NodeId(0), NodeId(1));
        let mut text = Node::new(Role::TextRun);
        text.set_value("abc");
        text.set_character_lengths([1, 1, 1]);
        let mut input = Node::new(Role::TextInput);
        input.set_children(vec![run]);
        let update = TreeUpdate {
            nodes: vec![(field, input), (run, text)],
            tree: Some(TreeInfo::new(field)),
            tree_id: TreeId::ROOT,
            focus: field,
        };
        let tree = Tree::new(update, false);
        let field = tree.state().root();
        for (location, length, text) in [(1, 2, Some("bc")), (1, 3, None), (1, usize::MAX, None)] {
            let range = from_ns_range(&field, NSRange::new(location, length));
            assert_eq!(
                range.map(|range| range.text()).as_deref(),
                text,
                "{length} from {location}"
            );
        }
    }
}
