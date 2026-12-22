//! A list keeps the height it measured for each row, so a change of the text size must have it measure again.

use gpui::{Context, Entity};
use gpui_component::message_scroller::MessageScrollerState;
use gpui_component::Theme;

pub(crate) fn remeasure_on_zoom<T: 'static>(scroller: &Entity<MessageScrollerState>, cx: &mut Context<T>) {
    let scroller = scroller.downgrade();
    let mut size = cx.try_global::<Theme>().map(|theme| theme.font_size);
    cx.observe_global::<Theme>(move |_, cx| {
        let now = cx.try_global::<Theme>().map(|theme| theme.font_size);
        if std::mem::replace(&mut size, now) != now {
            scroller.update(cx, |scroller, cx| scroller.remeasure(cx)).ok();
        }
    })
    .detach();
}
