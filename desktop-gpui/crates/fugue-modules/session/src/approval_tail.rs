//! The approvals region after the last row of a transcript (FUG-416), and how its cards come and go (FUG-635).
//!
//! A card takes its whole room in the first frame and only fades in, so no button moves under the pointer. One the host no
//! longer lists folds away as it was last drawn: its buttons hold nothing to press and a cover takes the pointer. What was
//! pending when the region was first read is no arrival. A locked vault or another session drops the departing cards at
//! once, and a timer drops them where no frame is drawn, so none keeps its input longer than its fold.

use fugue_store::{ApprovalEntry, ApprovalsState, ApprovalsStore};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Div, Entity, SharedString, WeakEntity, Window};
use std::time::Duration;
use ui_kit::{fade_in_place, fold, fold_room, px, screen_px, scroll_y, Opening, Retained, Tokens, COLUMN, GUTTER, TEXT_SM};

use crate::approval_card;
use crate::transcript_view::{TranscriptEvent, TranscriptView};

/// The most of the pane's height the pending approvals may take before they scroll, and the least they are given.
const CARDS_MAX_SHARE: f32 = 0.7;
const REGION_MIN_H: f32 = 200.0;

/// The space above each card. It is part of the card's row, so it folds away with it.
const CARDS_TOP_PAD: f32 = 12.0;

/// The room under the region, which goes with the last card.
const CARDS_BOTTOM_PAD: f32 = 8.0;

/// The least a card may be capped to, so a tiny pane never asks for a negative or empty box.
const CARD_MIN_H: f32 = 160.0;

/// A request and its incarnation: the same id asked again is another card.
pub(crate) type CardKey = (String, String);

fn key(entry: &ApprovalEntry) -> CardKey {
    (entry.request.request_id.clone(), entry.request.incarnation.clone())
}

fn listed(state: &ApprovalsState, (request_id, incarnation): &CardKey) -> bool {
    state.entry(request_id).is_some_and(|e| e.request.incarnation == *incarnation)
}

pub(crate) struct ApprovalTail {
    cards: Retained<CardKey, ApprovalEntry>,
    /// The line that counts the requests below the first.
    count: Retained<(), SharedString>,
    session: Option<String>,
    /// The cards of a read list have been taken: what comes after is an arrival.
    seeded: bool,
    /// The store's vault locks when last looked at.
    locks: u64,
    /// The departed cards a timer already waits for.
    expiring: Vec<CardKey>,
}

impl Default for ApprovalTail {
    fn default() -> Self {
        Self {
            cards: Retained::lasting(Opening::NOTICE),
            count: Retained::lasting(Opening::NOTICE),
            session: None,
            seeded: false,
            locks: 0,
            expiring: Vec::new(),
        }
    }
}

impl ApprovalTail {
    /// Looks at the store after it changed. The cards that just left the list are returned with how long their fold
    /// may take; the caller drops them with `expire` then.
    pub(crate) fn follow(&mut self, store: &ApprovalsStore) -> Option<(Vec<CardKey>, Duration)> {
        if store.locks() != self.locks {
            *self = Self { locks: store.locks(), ..Self::default() };
            return None;
        }
        let gone: Vec<CardKey> = self.cards.keys().filter(|k| !listed(store.state(), k) && !self.expiring.contains(k)).cloned().collect();
        if gone.is_empty() {
            return None;
        }
        self.expiring.extend(gone.iter().cloned());
        Some((gone, self.cards.expiry()))
    }

    /// Drops those of `gone` that are still not listed.
    pub(crate) fn expire(&mut self, gone: &[CardKey], state: &ApprovalsState) {
        self.cards.retain(|k| !gone.contains(k) || listed(state, k));
        self.expiring.retain(|k| !gone.contains(k));
    }

    /// Takes the cards of `session` as the store has them now.
    fn take(&mut self, session: Option<&str>, state: &ApprovalsState) {
        if self.session.as_deref() != session {
            *self = Self { locks: self.locks, session: session.map(str::to_owned), ..Self::default() };
        }
        if !state.loaded() {
            return;
        }
        let mut entries: Vec<_> = session.map(|id| state.for_session(id).collect()).unwrap_or_default();
        entries.sort_by_key(|e: &&ApprovalEntry| e.request.is_read_only());
        let count = match entries.len().saturating_sub(1) {
            0 => None,
            1 => Some("1 other request waiting".into()),
            below => Some(format!("{below} other requests waiting").into()),
        };
        let cards = entries.into_iter().map(|e| (key(e), e.snapshot())).collect();
        let count = count.into_iter().map(|text| ((), text)).collect();
        if std::mem::replace(&mut self.seeded, true) {
            self.cards.update(cards);
            self.count.update(count);
        } else {
            self.cards.seed(cards);
            self.count.seed(count);
        }
    }

    /// The region, or nothing while it has no card, pending or folding away.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render(
        &mut self,
        session: Option<&str>,
        store: &Entity<ApprovalsStore>,
        view: &WeakEntity<TranscriptView>,
        pane_h: f32,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.take(session, store.read(cx).state());
        let cards = self.cards.sample(window, cx);
        let counts = self.count.sample(window, cx);
        // Keyed by the first card drawn: once it has gone the region starts again at the top, on the next one.
        let region_id = format!("approvals-tail-{}", cards.first()?.0.key.0);
        // The floor never exceeds the pane itself.
        // `pane_h` was measured: it is screen pixels already, so only the design sizes around it are scaled.
        let max_h = screen_px((pane_h * CARDS_MAX_SHARE).max(f32::from(px(REGION_MIN_H)).min(pane_h)));
        // A card is never taller than the region, so its action row is in view from the top; the region scrolls between cards.
        let card_max = (max_h - px(CARDS_TOP_PAD)).max(px(CARD_MIN_H).min(max_h));
        let room = cards.iter().map(|(held, u)| if held.present { 1.0 } else { fold_room(*u, cx) }).fold(0.0, f32::max);
        let rows: Vec<Div> = cards
            .into_iter()
            .map(|(held, u)| {
                let (entry, live) = (&held.value, held.present);
                let card = if entry.request.is_read_only() {
                    let open = live.then(|| {
                        let (view, id) = (view.clone(), entry.request.request_id.clone());
                        let open: approval_card::OpenInbox = Box::new(move |_, _, cx| {
                            view.update(cx, |_, cx| cx.emit(TranscriptEvent::OpenInbox(id.clone()))).ok();
                        });
                        open
                    });
                    approval_card::read_only(entry, open, cx)
                } else {
                    approval_card::card(entry, store, Some(card_max), live, cx)
                };
                let row = div()
                    .relative()
                    .w_full()
                    .pt(px(CARDS_TOP_PAD))
                    .child(card)
                    .when(!live, |el| el.child(div().absolute().top_0().left_0().size_full().occlude()));
                let row = if live { fade_in_place(row, u, &held.natural) } else { fold(row, u, &held.natural, cx) };
                let id = entry.request.request_id.clone();
                div().w_full().flex_shrink_0().debug_selector(move || format!("approval-row-{id}")).child(row)
            })
            .collect();
        let column = div().w_full().max_w(px(COLUMN)).flex().flex_col().children(rows);
        let region = scroll_y(region_id, max_h).flex_shrink_0().px(px(GUTTER)).flex().justify_center().child(column);
        let muted = Tokens::of(cx).fg_muted;
        let count = counts.into_iter().map(|(held, u)| {
            let line = div()
                .w_full()
                .px(px(GUTTER))
                .pt_1()
                .flex()
                .justify_center()
                .text_size(px(TEXT_SM))
                .text_color(muted)
                .child(div().w_full().max_w(px(COLUMN)).child(held.value.clone()));
            if held.present {
                fade_in_place(line, u, &held.natural)
            } else {
                fold(line, u, &held.natural, cx)
            }
        });
        Some(div().flex_shrink_0().pb(px(CARDS_BOTTOM_PAD * room)).child(region).children(count).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fugue_store::SessionStore;
    use gpui::TestAppContext;

    #[gpui::test]
    fn a_departed_card_is_dropped_by_the_timer_or_a_lock_with_no_frame_drawn(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let approvals = store.read_with(cx, |store, _| store.approvals().clone());
        let pend = |seq, numbers: &[usize], cx: &mut TestAppContext| {
            store.update(cx, |store, cx| store.demo_pending(seq, "s", numbers, cx));
        };
        let held = |tail: &ApprovalTail| tail.cards.keys().count();
        let mut tail = ApprovalTail::default();
        pend(1, &[1, 2], cx);
        approvals.read_with(cx, |a, _| tail.take(Some("s"), a.state()));
        assert_eq!(held(&tail), 2);
        pend(2, &[2], cx);
        let (gone, _) = approvals.read_with(cx, |a, _| tail.follow(a)).unwrap();
        assert_eq!(gone.len(), 1);
        assert!(approvals.read_with(cx, |a, _| tail.follow(a)).is_none(), "one timer for one departure");
        approvals.read_with(cx, |a, _| tail.expire(&gone, a.state()));
        assert_eq!(held(&tail), 1);
        approvals.update(cx, |a, cx| a.vault_locked(cx));
        approvals.read_with(cx, |a, _| tail.follow(a));
        assert_eq!(held(&tail), 0);
    }
}
