//! What the virtual list draws after its rows are laid out: the header that stays at the top, pushed up by the next
//! one. It is built in prepaint, after the list has settled where it is scrolled to, so it is never a frame behind.

use gpui::prelude::*;
use gpui::{
    canvas, div, point, size, AnyElement, App, AvailableSpace, Bounds, ContentMask, ListOffset, ListState, Pixels, SharedString, Window,
};

use crate::px;
use crate::virtual_list::guess_heights;
use crate::virtual_list_row::{row_element, Frame};

pub(crate) fn after_list(frame: Frame, list: ListState) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            retry_reveal(&frame, &list, window);
            let header = header(&frame, &list, bounds, window, cx);
            // gpui forgets every height when the width changes, and does so inside its layout: guess them again.
            if frame.guessed_at.replace(bounds.size.width) != bounds.size.width {
                guess_heights(&list);
                draw_again(&frame, window);
            }
            header
        },
        |bounds, header, window, cx| {
            if let Some(mut header) = header {
                window.with_content_mask(Some(ContentMask { bounds }), |window| header.paint(window, cx));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// A reveal still pending here was not reached: the row was thought to be in view, and the rows before it turned out
/// taller. It goes to the top, where the next frame draws it and moves it clear of a header. Tried once.
fn retry_reveal(frame: &Frame, list: &ListState, window: &Window) {
    let Some(key) = frame.reveal.borrow_mut().take() else { return };
    let Some(ix) = frame.rows.position(&key).filter(|&ix| ix != list.logical_scroll_top().item_ix) else { return };
    list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(0.0) });
    *frame.reveal.borrow_mut() = Some(key);
    draw_again(frame, window);
}

fn draw_again(frame: &Frame, window: &Window) {
    let view = frame.list.clone();
    window.on_next_frame(move |_, cx| {
        view.update(cx, |_, cx| cx.notify()).ok();
    });
}

fn header(frame: &Frame, list: &ListState, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if !frame.sticky {
        return None;
    }
    let top = list.logical_scroll_top();
    let ix = frame.rows.group_of(top.item_ix)?;
    // The real header is exactly where the copy would be.
    if ix == top.item_ix && top.offset_in_item == px(0.0) {
        return None;
    }
    let row = row_element(frame, ix, true, window, cx);
    let mut header: AnyElement = div()
        .id(SharedString::from("virtual-list-header"))
        // Opaque, and nothing under it is hovered or clicked; the wheel still scrolls the list.
        .bg(frame.surface)
        .block_mouse_except_scroll()
        .child(row)
        .into_any_element();
    let height = header.layout_as_root(size(AvailableSpace::Definite(bounds.size.width), AvailableSpace::MinContent), window, cx).height;
    frame.header_height.set(height);
    let next = frame.rows.next_group(ix).and_then(|next| list.bounds_for_item(next));
    let push = next.map_or(px(0.0), |next| (next.top() - bounds.top() - height).min(px(0.0)));
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        header.prepaint_at(point(bounds.left(), bounds.top() + push), window, cx);
    });
    Some(header)
}
