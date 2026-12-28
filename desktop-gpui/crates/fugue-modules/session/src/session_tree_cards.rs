//! The two cards that hang on a row of the tree: the team's (FUG-591) and the pull requests' (FUG-685).

use fugue_store::SessionStore;
use gpui::prelude::*;
use gpui::{canvas, Context, WeakEntity, Window};

use super::{lead_of, row_bounds, SessionTreeView};

impl SessionTreeView {
    /// Space on a session's row opens its card, or closes the one already up.
    pub(super) fn open_pull_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_cursor(cx);
        let tree = self.store.read(cx).tree();
        let rows = tree.rows();
        let lit = self.window.read(cx).highlighted().map(str::to_owned);
        let at = rows.iter().position(|row| match tree.cursor() {
            Some(cursor) => row.key == cursor,
            None => row.session_id().is_some() && row.session_id() == lit.as_deref(),
        });
        let Some((ix, session)) = at.and_then(|ix| Some((ix, rows[ix].session_id()?.to_owned()))) else { return };
        match row_bounds(&self.list, ix, rows.len()) {
            Some(bounds) => self.pulls.update(cx, |card, cx| card.open_by_key(&session, Some(bounds), window, cx)),
            // Scrolled out of view: the reveal shows it at the next layout, after which the card opens.
            None => {
                self.reveal = Some(session);
                cx.notify();
            }
        }
    }

    /// Keeps each open card on its row: it runs after the list is laid out, so a scroll, a new row above or a resize
    /// moves the card with the row, and a row that has left the list closes it.
    pub(super) fn follow_row(&mut self, store: WeakEntity<SessionStore>) -> impl IntoElement {
        let (card, pulls, list) = (self.card.clone(), self.pulls.clone(), self.list.clone());
        let reveal = self.reveal.take();
        canvas(
            move |_, window, cx| {
                if let Some(session) = reveal {
                    let rows = store.read_with(cx, |store, _| store.tree().rows()).unwrap_or_default();
                    let at =
                        rows.iter().position(|row| row.session_id() == Some(&session)).and_then(|ix| row_bounds(&list, ix, rows.len()));
                    let pulls = pulls.clone();
                    window.defer(cx, move |window, cx| pulls.update(cx, |card, cx| card.open_by_key(&session, at, window, cx)));
                    return;
                }
                if let Some((session, was)) = pulls.read(cx).tracked().map(|(session, was)| (session.to_owned(), was)) {
                    let rows = store.read_with(cx, |store, _| store.tree().rows()).unwrap_or_default();
                    let at =
                        rows.iter().position(|row| row.session_id() == Some(&session)).and_then(|ix| row_bounds(&list, ix, rows.len()));
                    if at != Some(was) {
                        let pulls = pulls.clone();
                        window.defer(cx, move |window, cx| pulls.update(cx, |card, cx| card.place(at, window, cx)));
                    }
                }
                let Some((lead, was)) = card.read(cx).tracked().map(|(lead, was)| (lead.to_owned(), was)) else { return };
                let rows = store.read_with(cx, |store, _| store.tree().rows()).unwrap_or_default();
                let at = rows.iter().position(|row| lead_of(row) == Some(&lead)).and_then(|ix| row_bounds(&list, ix, rows.len()));
                if at != Some(was) {
                    let card = card.clone();
                    window.defer(cx, move |_, cx| card.update(cx, |card, cx| card.place(at, cx)));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
    }
}
