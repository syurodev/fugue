//! What the frame draws above the body of a slot about an agent's request (FUG-515), for every module: the question
//! asked before a draft or an open is shown, and the banner of a page the agent opened or filled. A module writes
//! nothing for them. The words are `fugue_store`'s, the values are the request's and are only ever drawn by the parts of
//! `ui-kit` that write them as one plain line, and the only part of a frame that did not come from this app is the
//! session label the host made.
//!
//! Neither is modal and neither takes the keyboard. Both fold in and out (`ui_kit::fold`); what is leaving takes no
//! press and no key. A question's buttons are its own request's: a press that began on the question before answers
//! nothing, and one that comes right after a question appears or is replaced is ignored (`MOVE_GUARD`).
//!
//! Purpose: draw and answer the two frames. Owner: the app crate (FUG-515). Callers: the slot grid.

use std::rc::Rc;
use std::time::Instant;

use fugue_store::{
    banner_words, question_words, yes_label, AgentFill, AgentRequest, AskReason, FieldChange, Slot, SlotKind, ENDPOINT_MARK, KEEP_MINE,
    MOVE_GUARD, SECRET_DROPPED, TRUST_ANCHOR_MARK,
};
use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{div, AnyElement, Context, ElementId, Pixels, SharedString, Window};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    button, change_table, fold, in_sight, motion_off, one_line, px, screen_px, scroll_y, unfold, warning_line, Banner, BannerTone,
    ButtonKind, ChangeRow, ControlSize, Opening, Press, Retained, SCROLL_MAX_LIST,
};

use crate::frame::AppFrame;
use crate::modules::has_view;
use crate::slot::HEADER_H;

/// The host cuts a session label at this many characters; a longer one is cut here too.
const WHO_MAX: usize = 40;
/// A slot narrower than this stacks the old value over the new one.
const STACK_BELOW: f32 = 520.0;
/// What a question takes beside its table, and what of the form stays in sight, by which the table's height is set.
const QUESTION_H: f32 = 140.0;
const FORM_H: f32 = 96.0;
const TABLE_MIN_H: f32 = 64.0;
/// The most of a slot's body that the frames take before they scroll as a whole.
const SHARE: f32 = 0.75;
/// The space under each block, which folds away with it.
const ROW_GAP: f32 = 8.0;

/// The two blocks, in the order they stand.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Part {
    Question,
    Banner,
}

/// One block as last drawn.
pub(crate) struct Shown {
    request_id: String,
    pub(crate) words: SharedString,
    rows: Vec<ChangeRow>,
    /// Saving would drop the stored secret.
    secret: bool,
    /// What the yes button of a question says; `None` for a banner.
    yes: Option<&'static str>,
}

/// What one slot keeps of its blocks from one frame to the next.
pub(crate) struct SlotNotices {
    rows: Retained<Part, Shown>,
    /// A slot drawn for the first time shows what is there at once.
    started: bool,
    /// The question on show, and from when its buttons take a press.
    asked: Option<(String, Instant)>,
    /// The banner whose table the user opened, or closed again: the request, whether it is open, and the press.
    pub(crate) table: Option<(String, bool, Press)>,
    /// The departed blocks a timer already waits for.
    expiring: Vec<Part>,
}

impl Default for SlotNotices {
    fn default() -> Self {
        Self { rows: Retained::lasting(Opening::NOTICE), started: false, asked: None, table: None, expiring: Vec::new() }
    }
}

fn who(request: &AgentRequest) -> String {
    let (label, cut) = one_line(&request.session_label, WHO_MAX);
    format!("{label}{}", if cut { "\u{2026}" } else { "" })
}

fn change_rows(changes: Vec<FieldChange>) -> Vec<ChangeRow> {
    let rows = changes.into_iter().map(|change| {
        let mut emphasis: Vec<SharedString> = Vec::new();
        if change.trust_anchor {
            emphasis.push(TRUST_ANCHOR_MARK.into());
        }
        if change.endpoint {
            emphasis.push(ENDPOINT_MARK.into());
        }
        ChangeRow { label: change.label.into(), old: change.old, new: change.new, emphasis }
    });
    rows.collect()
}

fn question(request: &AgentRequest, reason: AskReason, fill: &AgentFill) -> Shown {
    Shown {
        request_id: request.request_id.clone(),
        words: question_words(&who(request), reason, fill.filled()).into(),
        rows: change_rows(fill.changes()),
        secret: fill.drops_secret(false),
        yes: Some(yes_label(fill.filled())),
    }
}

fn banner(fill: &AgentFill) -> Shown {
    let request = fill.request();
    Shown {
        request_id: request.request_id.clone(),
        words: banner_words(&who(request), fill.filled()).into(),
        rows: change_rows(fill.changes()),
        secret: fill.drops_secret(false),
        yes: None,
    }
}

impl AppFrame {
    /// The request that a question in the slot of `kind` is about: the oldest that asks there. Others wait their turn,
    /// and run out meanwhile as any request does.
    fn asked_in(&self, kind: SlotKind, cx: &Context<Self>) -> Option<(Rc<AgentRequest>, AskReason)> {
        let requests = self.window_state.read(cx).agent().read(cx);
        let mut asking = requests.asking();
        let here = |request: &AgentRequest| self.agent.of(&request.screen).is_some_and(|screen| screen.kind == kind);
        asking.find(|(request, _)| here(request)).map(|(request, reason)| (request.clone(), reason))
    }

    /// The kinds that have a screen an agent can open.
    fn agent_kinds(&self) -> Vec<SlotKind> {
        let mut kinds: Vec<SlotKind> = self.agent.screens.iter().map(|screen| screen.kind).filter(|kind| has_view(*kind)).collect();
        kinds.dedup();
        kinds
    }

    /// Tells the store which questions are drawn, and forgets what was kept for a slot that is not.
    pub(crate) fn sync_agent_notices(&mut self, cx: &mut Context<Self>) {
        let gated = self.gated(cx);
        let drawn: Vec<SlotKind> = self.agent_kinds().into_iter().filter(|kind| !gated && self.on_screen(*kind)).collect();
        self.agent.notices.retain(|kind, _| drawn.contains(kind));
        let asked: Vec<String> =
            drawn.iter().filter_map(|kind| self.asked_in(*kind, cx)).map(|(request, _)| request.request_id.clone()).collect();
        let requests = self.window_state.read(cx).agent().clone();
        requests.update(cx, |requests, cx| requests.on_screen(&asked, cx));
    }

    /// The blocks there are now for the slot of `kind`.
    pub(crate) fn agent_parts(&self, kind: SlotKind, cx: &Context<Self>) -> Vec<(Part, Shown)> {
        let mut parts = Vec::new();
        if let Some((request, reason)) = self.asked_in(kind, cx) {
            let fill = AgentFill::new(request.clone(), |field| self.agent_saved(&request, field, cx));
            parts.push((Part::Question, question(&request, reason, &fill)));
        }
        let requests = self.window_state.read(cx).agent().read(cx);
        let shown = self.agent_shown(kind, cx, |fill| (!requests.dismissed(&fill.request().request_id)).then(|| banner(fill)));
        parts.extend(shown.flatten().map(|shown| (Part::Banner, shown)));
        parts
    }

    /// `body`, the body of `slot`, under what is to be said about an agent's request there. `width` and `height` are the
    /// slot's, in screen pixels.
    pub(crate) fn with_agent_notices(
        &mut self,
        slot: Slot,
        body: AnyElement,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Asked of the screens first: with none for this kind, which is every kind while no module has registered
        // one, a frame costs nothing here.
        if !self.agent.screens.iter().any(|screen| screen.kind == slot.kind && has_view(screen.kind)) {
            return body;
        }
        let first = self.grid.slots().into_iter().find(|each| each.kind == slot.kind).map(|each| each.id);
        if first != Some(slot.id) {
            return body;
        }
        let blocks = self.agent_blocks(slot.kind, width, height, window, cx);
        let body_h = (height - f32::from(px(HEADER_H))).max(0.0);
        // Above the form, never over it: a slot too short for both scrolls the frames and keeps some of the form.
        let frames = (!blocks.is_empty()).then(|| {
            let id = ("agent-notices", slot.id.get() as usize);
            // Never less than a question without its table takes, also in the frame before the grid has been laid out.
            let most = (body_h * SHARE).max(f32::from(px(QUESTION_H)));
            let area = scroll_y(id, screen_px(most)).child(v_flex().w_full().children(blocks));
            div().flex_shrink_0().w_full().px_3().pt_3().debug_selector(|| "agent-notices".into()).child(area)
        });
        let body = div().flex_1().min_h_0().flex().flex_col().debug_selector(|| "agent-body".into()).child(body);
        div().flex_1().min_h_0().flex().flex_col().children(frames).child(body).into_any_element()
    }

    fn agent_blocks(&mut self, kind: SlotKind, width: f32, height: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let parts = self.agent_parts(kind, cx);
        let still = motion_off(window, cx);
        let now = cx.background_executor().now();
        let held = self.agent.notices.entry(kind).or_default();
        let asked = parts.iter().find(|(part, _)| *part == Part::Question).map(|(_, shown)| shown.request_id.clone());
        if held.asked.as_ref().map(|(id, _)| id) != asked.as_ref() {
            held.asked = asked.map(|id| (id, now + MOVE_GUARD));
        }
        // Seeding makes the rows anew, unmeasured, which asks for one more frame: done for a change only, never on
        // every frame of a window that stands still.
        let changed = !held.rows.keys().eq(parts.iter().map(|(part, _)| part));
        if !std::mem::replace(&mut held.started, true) || (still && changed) {
            held.rows.seed(parts);
        } else {
            held.rows.update(parts);
        }
        let table = held.table.clone();
        let stacked = width < f32::from(px(STACK_BELOW));
        let most = f32::from(px(SCROLL_MAX_LIST));
        let table_h = screen_px((height - f32::from(px(HEADER_H + QUESTION_H + FORM_H))).clamp(f32::from(px(TABLE_MIN_H)), most));
        let rows = held.rows.sample(window, cx);
        let departed: Vec<Part> = rows.iter().filter(|(row, _)| !row.present).map(|(row, _)| row.key).collect();
        let blocks: Vec<AnyElement> = rows
            .into_iter()
            .map(|(row, u)| {
                let (live, part, shown) = (row.present, row.key, &row.value);
                let frame = match shown.yes {
                    Some(yes) => question_frame(kind, shown, yes, live, stacked, table_h, cx),
                    None => banner_frame(kind, shown, table.as_ref(), live, stacked, table_h, cx),
                };
                let name = if part == Part::Question { "agent-question" } else { "agent-banner" };
                let block = div()
                    .id(name)
                    .role(Role::Status)
                    .aria_label(shown.words.clone())
                    .relative()
                    .w_full()
                    .pb(px(ROW_GAP))
                    .child(frame)
                    .when(!live, |el| el.child(div().absolute().top_0().left_0().size_full().occlude()));
                div().w_full().debug_selector(move || name.into()).child(fold(block, u, &row.natural, cx)).into_any_element()
            })
            .collect();
        self.expire_agent_blocks(kind, departed, cx);
        blocks
    }

    /// Starts the timer of the blocks that just left, so they are dropped where no frame is drawn.
    fn expire_agent_blocks(&mut self, kind: SlotKind, departed: Vec<Part>, cx: &mut Context<Self>) {
        let Some(held) = self.agent.notices.get_mut(&kind) else { return };
        held.expiring.retain(|part| departed.contains(part));
        let gone: Vec<Part> = departed.into_iter().filter(|part| !held.expiring.contains(part)).collect();
        if gone.is_empty() {
            return;
        }
        held.expiring.extend(gone.iter().copied());
        let after = held.rows.expiry();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            this.update(cx, |this, cx| {
                let now: Vec<Part> = this.agent_parts(kind, cx).into_iter().map(|(part, _)| part).collect();
                if let Some(held) = this.agent.notices.get_mut(&kind) {
                    held.rows.retain(|part| !gone.contains(part) || now.contains(part));
                    held.expiring.retain(|part| !gone.contains(part));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The user pressed yes or no on the question about `request_id`.
    fn answer_agent(&mut self, kind: SlotKind, request_id: &str, yes: bool, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let asked = self.agent.notices.get(&kind).and_then(|held| held.asked.as_ref());
        if !asked.is_some_and(|(id, armed)| id == request_id && now >= *armed) {
            return;
        }
        let requests = self.window_state.read(cx).agent().clone();
        requests.update(cx, |requests, cx| {
            if yes {
                requests.accept(request_id, cx);
            } else {
                requests.decline(request_id, cx);
            }
        });
        cx.notify();
    }

    pub(crate) fn toggle_agent_table(&mut self, kind: SlotKind, request_id: &str, cx: &mut Context<Self>) {
        if let Some(held) = self.agent.notices.get_mut(&kind) {
            let open = held.table.as_ref().is_some_and(|(id, open, _)| id == request_id && *open);
            held.table = Some((request_id.to_owned(), !open, (Instant::now(), None)));
            cx.notify();
        }
    }
}

/// An id that is this request's alone, so that a press cannot pass from one request's button to another's.
fn own(name: &str, shown: &Shown) -> ElementId {
    ElementId::from(SharedString::from(format!("{name}:{}", shown.request_id)))
}

fn question_frame(
    kind: SlotKind,
    shown: &Shown,
    yes: &'static str,
    live: bool,
    stacked: bool,
    table_h: Pixels,
    cx: &mut Context<AppFrame>,
) -> Banner {
    let answer = |name: &str, label: &'static str, said: bool, cx: &mut Context<AppFrame>| {
        let id = shown.request_id.clone();
        let button = button(own(name, shown), label, ButtonKind::Bordered, ControlSize::Compact).tab_stop(live);
        let button = button.when(live, |el| el.on_click(cx.listener(move |this, _, _, cx| this.answer_agent(kind, &id, said, cx))));
        div()
            .debug_selector({
                let name = name.to_owned();
                move || name
            })
            .child(button)
    };
    let buttons = h_flex().flex_wrap().gap_2().child(answer("agent-yes", yes, true, cx)).child(answer("agent-keep", KEEP_MINE, false, cx));
    let table = (!shown.rows.is_empty()).then(|| change_table(own("agent-asked", shown), &shown.rows, stacked, table_h, cx));
    let body =
        v_flex().w_full().min_w_0().gap_2().children(shown.secret.then(|| warning_line(SECRET_DROPPED, cx))).children(table).child(buttons);
    Banner::new(BannerTone::Warning, shown.words.clone()).body(body).inert(!live)
}

fn banner_frame(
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
    if !shown.secret && shown.rows.is_empty() {
        return banner;
    }
    let control = (!shown.rows.is_empty()).then(|| {
        let id = shown.request_id.clone();
        let label = if open { "Hide changes" } else { "Show changes" };
        let button = button(own("agent-changes", shown), label, ButtonKind::Bordered, ControlSize::Compact).tab_stop(live);
        let button = button.when(live, |el| el.on_click(cx.listener(move |this, _, _, cx| this.toggle_agent_table(kind, &id, cx))));
        h_flex().child(div().debug_selector(|| "agent-changes".into()).child(button))
    });
    let table = (!shown.rows.is_empty() && in_sight(open, press)).then(|| {
        let table = change_table(own("agent-filled", shown), &shown.rows, stacked, table_h, cx);
        unfold(own("agent-table", shown), open, table, press)
    });
    let body = v_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .children(shown.secret.then(|| warning_line(SECRET_DROPPED, cx)))
        .children(control)
        .children(table);
    banner.body(body)
}

#[cfg(test)]
#[path = "agent_notices_tests.rs"]
mod tests;
