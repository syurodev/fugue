//! Draws the empty room under a message that was just sent (FUG-656): the last row's least height, and the elements that
//! tell `fugue_store::Room` where the list is and how tall its rows are, as nothing else does.

use std::rc::Rc;

use fugue_store::{Margins, Port, Room, RoomRow, Transcript};
use gpui::prelude::*;
use gpui::{canvas, div, AnyElement, WeakEntity};
use ui_kit::px;

use crate::trow::CONTEXT_ABOVE;

/// What stays free above the message and under the last row, whose room below is `under` design pixels.
pub(crate) fn margins(under: f32) -> Margins {
    Margins { above: f32::from(px(CONTEXT_ABOVE)), under: f32::from(px(under)) }
}

/// Tells the room where the list is. It stands before the list, so the list is laid out with what it said.
pub(crate) fn port(room: Rc<Room>) -> impl IntoElement {
    let tell = move |bounds: gpui::Bounds<gpui::Pixels>, _: &mut gpui::Window, _: &mut gpui::App| {
        room.set_port(Port {
            top: f32::from(bounds.top()),
            width: f32::from(bounds.size.width),
            height: f32::from(bounds.size.height),
            scale: ui_kit::scale(),
        });
    };
    canvas(tell, |_, _, _, _| {}).absolute().top_0().left_0().size_full()
}

/// `drawn`, a row from the message on, with its share of the room.
pub(crate) fn row(drawn: AnyElement, key: String, place: RoomRow, under: f32, transcript: WeakEntity<Transcript>) -> AnyElement {
    let RoomRow { room, last, min_height } = place;
    let tell = move |bounds: gpui::Bounds<gpui::Pixels>, _: &mut gpui::Window, cx: &mut gpui::App| {
        let changed = room.drew(&key, f32::from(bounds.top()), f32::from(bounds.size.height), last, margins(under));
        cx.defer(move |cx| {
            let told = transcript.update(cx, |t, cx| {
                t.keep_message_place(cx);
                if changed {
                    t.room_changed(cx);
                }
            });
            told.ok();
        });
    };
    let measured = div().relative().w_full().child(drawn).child(canvas(tell, |_, _, _, _| {}).absolute().top_0().left_0().size_full());
    div().w_full().min_h(ui_kit::screen_px(min_height)).child(measured).into_any_element()
}
