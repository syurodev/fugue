//! The two frames of `agent_notices.rs` as they are drawn: the question with its buttons, and the banner with its
//! dismiss button and the table behind "Show changes". Ids carry the request, and a question's its reason, so that a
//! press on one is never a press on another.
//!
//! Purpose: draw. Owner: the app crate (FUG-515). Callers: `agent_notices.rs`.

use fugue_store::{SlotKind, KEEP_MINE};
use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{div, App, Context, ElementId, Pixels, SharedString, Stateful};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    button, in_sight, px, unfold, warning_line, Banner, BannerTone, ButtonKind, ChangeTable, ControlSize, Press, Tokens, TEXT_SM,
};

use crate::agent_notices::Shown;
use crate::agent_notices_room::Answers;
use crate::frame::AppFrame;

/// An id that is this block's alone, so that a press cannot pass from one request's button to another's, nor from a
/// question to the one that takes its place.
fn own(name: &str, shown: &Shown) -> ElementId {
    let (unsaved, saved_item) = (u8::from(shown.reason.unsaved), u8::from(shown.reason.saved_item));
    ElementId::from(SharedString::from(format!("{name}:{}:{unsaved}{saved_item}", shown.request_id)))
}

/// That saving drops a stored secret, or several.
fn secret_line(shown: &Shown, cx: &App) -> Option<impl IntoElement> {
    Some(warning_line(own("agent-secret", shown), shown.secret.clone()?, cx))
}

/// The line that says a newer draft took the place of another.
fn newer_line(shown: &Shown, cx: &App) -> Option<Stateful<gpui::Div>> {
    let words = shown.newer.clone()?;
    let colour = Tokens::of(cx).fg;
    let line = div().id(own("agent-newer", shown)).role(Role::Label).aria_label(words.clone()).w_full().min_w_0();
    Some(line.text_size(px(TEXT_SM)).text_color(colour).debug_selector(|| "agent-newer".into()).child(words))
}

pub(crate) fn question_frame(
    kind: SlotKind,
    shown: &Shown,
    answers: &Answers,
    live: bool,
    stacked: bool,
    table_h: Pixels,
    cx: &mut Context<AppFrame>,
) -> Banner {
    let answer = |name: &str, label: &'static str, said: bool, cx: &mut Context<AppFrame>| {
        let (id, reason) = (shown.request_id.clone(), shown.reason);
        let at = usize::from(!said);
        let button = button(own(name, shown), label, ButtonKind::Bordered, ControlSize::Compact).tab_stop(live);
        let button = button.when(live, |el| {
            el.track_focus(&answers.handles[at]).on_click(cx.listener(move |this, _, _, cx| this.answer_agent(kind, &id, reason, said, cx)))
        });
        div()
            .relative()
            .debug_selector({
                let name = name.to_owned();
                move || name
            })
            .child(button)
            .children(live.then(|| answers.seek(at)).flatten())
    };
    let yes = shown.yes.unwrap_or_default();
    let buttons = h_flex().flex_wrap().gap_2().child(answer("agent-yes", yes, true, cx)).child(answer("agent-keep", KEEP_MINE, false, cx));
    let secret = secret_line(shown, cx);
    let table = (!shown.rows.is_empty()).then(|| {
        let table = ChangeTable::new(own("agent-asked", shown), shown.rows.clone(), table_h);
        table.total(shown.total).stacked(stacked).live(live)
    });
    let body = v_flex().w_full().min_w_0().gap_2().children(newer_line(shown, cx)).children(secret).children(table).child(buttons);
    Banner::new(BannerTone::Warning, shown.words.clone()).body(body).inert(!live)
}

pub(crate) fn banner_frame(
    kind: SlotKind,
    shown: &Shown,
    table: Option<&(String, bool, Press)>,
    live: bool,
    stacked: bool,
    table_h: Pixels,
    cx: &mut Context<AppFrame>,
) -> Banner {
    let (open, press) = match table {
        Some((id, open, press)) if *id == shown.request_id => (*open, Some(*press)),
        _ => (false, None),
    };
    let mut banner = Banner::new(BannerTone::Info, shown.words.clone()).icon(Lucide::Bot).inert(!live);
    let id = shown.request_id.clone();
    let frame = cx.weak_entity();
    banner = banner.on_dismiss(own("agent-dismiss", shown), "Dismiss", move |_, _, cx| {
        let id = id.clone();
        frame
            .update(cx, |this, cx| {
                let requests = this.window_state.read(cx).agent().clone();
                requests.update(cx, |requests, cx| requests.dismiss(&id, cx));
            })
            .ok();
    });
    if shown.secret.is_none() && shown.total == 0 && shown.newer.is_none() {
        return banner;
    }
    let control = (shown.total > 0).then(|| {
        let id = shown.request_id.clone();
        let label = if open { "Hide changes" } else { "Show changes" };
        let button = button(own("agent-changes", shown), label, ButtonKind::Bordered, ControlSize::Compact).aria_expanded(open);
        let button =
            button.tab_stop(live).when(live, |el| el.on_click(cx.listener(move |this, _, _, cx| this.toggle_agent_table(kind, &id, cx))));
        h_flex().child(div().debug_selector(|| "agent-changes".into()).child(button))
    });
    let table = (!shown.rows.is_empty() && in_sight(open, press)).then(|| {
        let table = ChangeTable::new(own("agent-filled", shown), shown.rows.clone(), table_h);
        unfold(own("agent-table", shown), open, table.total(shown.total).stacked(stacked).live(live && open), press)
    });
    let secret = secret_line(shown, cx);
    let body = v_flex().w_full().min_w_0().gap_2().children(newer_line(shown, cx)).children(secret).children(control).children(table);
    banner.body(body)
}
