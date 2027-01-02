//! What the frame draws above the body of a slot about an agent's request (FUG-515), for every module: the question
//! asked before a draft or an open is shown, and the banner of a page the agent opened or filled. A module writes
//! nothing for them. The words are `fugue_store`'s, the values are the request's and the form's and are only ever drawn
//! by the parts of `ui-kit` that write them as one plain line, and the only parts of a sentence that did not come from
//! this app are the session label the host made and, at a place, the names of the fields that moved.
//!
//! Neither is modal and neither takes the keyboard. Both fold in and out (`ui_kit::fold`); what is leaving takes no
//! press and no key. A question's buttons are those of its request and its reason: a press that began on another
//! answers nothing, and one that comes right after a question appears, or after what it shows changes, is ignored
//! (`MOVE_GUARD`). `agent_notices_room.rs` says how much of the slot they take.
//!
//! What they say is worked out when a request, a question or a registered view changes, not on every frame.
//!
//! Purpose: what the two frames say, where they stand and who may answer. `agent_frames.rs` draws them. Owner: the app
//! crate (FUG-515). Callers: the slot grid.

use std::rc::Rc;
use std::time::Instant;

use fugue_store::{
    banner_words, newer_words, question_words, secret_words, yes_label, AgentFill, AgentRequest, AskReason, FieldChange, FieldValue, Slot,
    SlotKind, ENDPOINT_MARK, MAY_MOVE_MARK, MOVE_GUARD, TRUST_ANCHOR_MARK,
};
use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{div, AnyElement, Context, SharedString, Window};
use gpui_component::v_flex;
use ui_kit::{fold, in_sight, motion_off, one_line, px, scrollbar_for, ChangeRow, Opening, Press, Retained};

use crate::agent_frames::{banner_frame, question_frame};
use crate::agent_notices_room::{frames_max, table_max, Reach, TOP_PAD};
use crate::agent_screens::Screen;
use crate::frame::AppFrame;
use crate::modules::has_view;

/// The host cuts a session label at this many characters; a longer one is cut here too.
const WHO_MAX: usize = 40;
/// The most a field's name takes in a sentence.
const NAME_MAX: usize = 40;
/// The most rows a table is given.
const ROWS_MAX: usize = 64;
/// A slot narrower than this stacks the old value over the new one.
const STACK_BELOW: f32 = 520.0;
/// The space under each block, which folds away with it.
const ROW_GAP: f32 = 8.0;

/// The two blocks, in the order they stand.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Part {
    Question,
    Banner,
}

/// One block as last worked out: all that is shown of it.
#[derive(Clone, PartialEq)]
pub(crate) struct Shown {
    pub(crate) request_id: String,
    /// Why a question asks; nothing for a banner.
    pub(crate) reason: AskReason,
    pub(crate) words: SharedString,
    /// That a newer draft took the place of another.
    pub(crate) newer: Option<SharedString>,
    /// How many fields would change; the rows of a banner whose table is closed are not made.
    pub(crate) total: usize,
    pub(crate) rows: Rc<[ChangeRow]>,
    /// That saving drops a stored secret.
    pub(crate) secret: Option<SharedString>,
    /// What the yes button of a question says; `None` for a banner.
    pub(crate) yes: Option<&'static str>,
}

/// What the blocks of a slot were worked out from.
#[derive(PartialEq)]
struct Key {
    asked: Option<(String, AskReason)>,
    banner: Option<String>,
    /// The banner's table is to be drawn.
    open: bool,
    /// `AgentScreens::changed`.
    changed: u64,
}

/// What one slot keeps of its blocks from one frame to the next.
pub(crate) struct SlotNotices {
    rows: Retained<Part, Shown>,
    /// A slot drawn for the first time shows what is there at once.
    started: bool,
    /// The question on show, and from when its buttons take a press.
    asked: Option<(Shown, Instant)>,
    /// The scroll of the blocks and the focus of the question's buttons.
    reach: Reach,
    /// The banner whose table the user opened, or closed again: the request, whether it is open, and the press.
    pub(crate) table: Option<(String, bool, Press)>,
    /// The departed blocks a timer already waits for.
    expiring: Vec<Part>,
    built: Option<(Key, Vec<(Part, Shown)>)>,
}

impl Default for SlotNotices {
    fn default() -> Self {
        let rows = Retained::lasting(Opening::NOTICE);
        Self { rows, started: false, asked: None, reach: Reach::default(), table: None, expiring: Vec::new(), built: None }
    }
}

/// Who asks, as one clean line.
pub(crate) fn who(request: &AgentRequest) -> String {
    let (label, cut) = one_line(&request.session_label, WHO_MAX);
    format!("{label}{}", if cut { "\u{2026}" } else { "" })
}

fn change_rows(changes: Vec<FieldChange>) -> Rc<[ChangeRow]> {
    let rows = changes.into_iter().map(|change| {
        let mut emphasis: Vec<SharedString> = Vec::new();
        if change.trust_anchor {
            emphasis.push(TRUST_ANCHOR_MARK.into());
        }
        if change.endpoint {
            emphasis.push(if change.unsure { MAY_MOVE_MARK } else { ENDPOINT_MARK }.into());
        }
        emphasis.extend(change.notes.into_iter().map(SharedString::from));
        ChangeRow { label: change.label.into(), old: change.old, new: change.new, emphasis }
    });
    rows.collect()
}

/// What is said of the `stored` secrets that saving would drop where the fields `moved` have moved. A place has no
/// table, so its line names them.
fn secret_line_words(fill: &AgentFill, moved: &[&str], stored: usize) -> Option<SharedString> {
    let named = moved.iter().filter(|_| fill.is_at_place()).map(|name| one_line(name, NAME_MAX).0.into_owned());
    secret_words(if moved.is_empty() { 0 } else { stored }, &named.collect::<Vec<_>>()).map(SharedString::from)
}

/// The question about `request`: nothing of it is in the form yet, so the values are the agent's as sent, and what the
/// user has typed does not count for a secret.
fn question(
    screen: &Screen,
    request: &Rc<AgentRequest>,
    reason: AskReason,
    newer: bool,
    workspace: Option<&str>,
    cx: &Context<AppFrame>,
) -> Shown {
    let fill = AgentFill::new(request.clone(), (screen.place)(request, cx));
    let sent = |_: &str| None::<FieldValue>;
    let saved = |field: &str| (screen.saved)(request, field, cx);
    let changes = fill.changes(sent, saved, ROWS_MAX);
    let stored = (screen.secrets)(request, cx).iter().filter(|secret| secret.stored).count();
    let secret = secret_line_words(&fill, &fill.moved(sent, saved), stored);
    Shown {
        request_id: request.request_id.clone(),
        reason,
        words: question_words(&who(request), reason, fill.filled(), workspace).into(),
        newer: newer.then(|| newer_words(&who(request)).into()),
        total: changes.total,
        rows: change_rows(changes.rows),
        secret,
        yes: Some(yes_label(reason, fill.filled())),
    }
}

/// The banner of the page that holds `fill`, judged by what its form holds now.
fn banner(screen: &Screen, fill: &AgentFill, newer: bool, open: bool, cx: &Context<AppFrame>) -> Shown {
    let request = fill.request();
    let holds = |field: &str| (screen.holds)(field, cx);
    let saved = |field: &str| (screen.saved)(request, field, cx);
    let changes = fill.changes(holds, saved, if open { ROWS_MAX } else { 0 });
    let untyped = (screen.secrets)(request, cx).iter().filter(|secret| secret.stored && !secret.typed).count();
    let secret = secret_line_words(fill, &fill.moved(holds, saved), untyped);
    Shown {
        request_id: request.request_id.clone(),
        reason: AskReason::default(),
        words: banner_words(&who(request), fill.filled(), fill.is_at_place()).into(),
        newer: newer.then(|| newer_words(&who(request)).into()),
        total: changes.total,
        rows: change_rows(changes.rows),
        secret,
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
    pub(crate) fn agent_parts(&mut self, kind: SlotKind, cx: &Context<Self>) -> Vec<(Part, Shown)> {
        let requests = self.window_state.read(cx).agent().read(cx);
        let asked = self.asked_in(kind, cx);
        let banner_of =
            self.agent_shown(kind, cx, |_, fill| fill.request().request_id.clone()).filter(|request_id| !requests.dismissed(request_id));
        let table = self.agent.notices.get(&kind).and_then(|held| held.table.as_ref());
        let open = table.is_some_and(|(id, open, press)| banner_of.as_ref() == Some(id) && in_sight(*open, Some(*press)));
        let key = Key {
            asked: asked.as_ref().map(|(request, reason)| (request.request_id.clone(), *reason)),
            banner: banner_of,
            open,
            changed: self.agent.changed,
        };
        if let Some((built, parts)) = self.agent.notices.get(&kind).and_then(|held| held.built.as_ref()) {
            if *built == key {
                return parts.clone();
            }
        }
        let mut parts = Vec::new();
        if let Some((request, reason)) = asked {
            if let Some(screen) = self.agent.of(&request.screen) {
                let newer = requests.newer(&request.request_id);
                let workspace = self.workspace_name(&request.workspace_id, NAME_MAX, cx);
                parts.push((Part::Question, question(&screen, &request, reason, newer, workspace.as_deref(), cx)));
            }
        }
        if key.banner.is_some() {
            let banner =
                self.agent_shown(kind, cx, |screen, fill| banner(screen, fill, requests.newer(&fill.request().request_id), open, cx));
            parts.extend(banner.map(|shown| (Part::Banner, shown)));
        }
        self.agent.notices.entry(kind).or_default().built = Some((key, parts.clone()));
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
        let scroll = self.agent.notices.get(&slot.kind).map(|held| held.reach.scroll.clone()).unwrap_or_default();
        // Above the form, never over it: a slot too short for both scrolls the frames and keeps what it can of the form.
        let frames = (!blocks.is_empty()).then(|| {
            let area = div().id(("agent-notices", slot.id.get() as usize)).w_full().max_h(frames_max(height));
            let column = v_flex().w_full().flex_shrink_0().pt(px(TOP_PAD)).children(blocks);
            let area = scrollbar_for(area.overflow_y_scroll().track_scroll(&scroll).child(column), &scroll);
            div().flex_shrink_0().w_full().px_3().debug_selector(|| "agent-notices".into()).child(area)
        });
        let body = div().flex_1().min_h_0().flex().flex_col().debug_selector(|| "agent-body".into()).child(body);
        div().flex_1().min_h_0().flex().flex_col().children(frames).child(body).into_any_element()
    }

    fn agent_blocks(&mut self, kind: SlotKind, width: f32, height: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let parts = self.agent_parts(kind, cx);
        let still = motion_off(window, cx);
        let now = cx.background_executor().now();
        let held = self.agent.notices.entry(kind).or_default();
        // The guard starts again for another question and for another thing shown of the same one.
        let asked = parts.iter().find(|(part, _)| *part == Part::Question).map(|(_, shown)| shown);
        let before = held.asked.as_ref().map(|(shown, _)| shown);
        if before != asked {
            if before.map(|shown| (&shown.request_id, shown.reason)) != asked.map(|shown| (&shown.request_id, shown.reason)) {
                held.reach.renew();
            }
            held.asked = asked.map(|shown| (shown.clone(), now + MOVE_GUARD));
        }
        let answers = held.reach.answers(window, cx);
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
        let table_h = table_max(height);
        let rows = held.rows.sample(window, cx);
        let departed: Vec<Part> = rows.iter().filter(|(row, _)| !row.present).map(|(row, _)| row.key).collect();
        let blocks: Vec<AnyElement> = rows
            .into_iter()
            .map(|(row, u)| {
                let (live, part, shown) = (row.present, row.key, &row.value);
                let frame = match shown.yes {
                    Some(_) => question_frame(kind, shown, &answers, live, stacked, table_h, cx),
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
                    .when(!live, |el| {
                        el.child(div().absolute().top_0().left_0().size_full().occlude().debug_selector(|| "agent-leaving".into()))
                    });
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

    /// The user pressed yes or no on the question about `request_id` that asked for `reason`. Nothing is answered
    /// unless that very question is the one on show, has been long enough, and is still the store's.
    pub(crate) fn answer_agent(&mut self, kind: SlotKind, request_id: &str, reason: AskReason, yes: bool, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let asked = self.agent.notices.get(&kind).and_then(|held| held.asked.as_ref());
        let armed = asked.is_some_and(|(shown, armed)| shown.request_id == request_id && shown.reason == reason && now >= *armed);
        let requests = self.window_state.read(cx).agent().clone();
        let stands = requests.read(cx).asking().any(|(request, asks)| request.request_id == request_id && asks == reason);
        if !armed || !stands {
            return;
        }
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

#[cfg(test)]
#[path = "agent_notices_page_tests.rs"]
mod page_tests;
#[cfg(test)]
#[path = "agent_notices_room_tests.rs"]
mod room_tests;
#[cfg(test)]
#[path = "agent_notices_tests.rs"]
mod tests;
