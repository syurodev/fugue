//! The two cards that hang on a row of the tree: the team's (FUG-591) and the pull requests' (FUG-685).

use fugue_store::SessionStore;
use gpui::prelude::*;
use gpui::{canvas, Context, WeakEntity, Window};

use super::{lead_of, row_bounds, SessionTreeView};

impl SessionTreeView {
    /// Space on a session's row opens its pull requests' card.
    pub(super) fn open_pull_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_list(cx);
        let tree = self.store.read(cx).tree();
        let rows = tree.rows();
        let lit = self.window.read(cx).highlighted().map(str::to_owned);
        let at = rows.iter().position(|row| match tree.cursor() {
            Some(cursor) => row.key == cursor,
            None => row.session_id().is_some() && row.session_id() == lit.as_deref(),
        });
        // The row that is used, which is the highlighted one while there is no cursor.
        if let Some(ix) = at {
            self.list.scroll_to_reveal_item(ix);
        }
        let found = at.and_then(|ix| Some((rows[ix].session_id()?.to_owned(), row_bounds(&self.list, ix, rows.len())?)));
        if let Some((session, bounds)) = found {
            self.pulls.update(cx, |card, cx| card.open_by_key(&session, Some(bounds), window, cx));
        }
    }

    /// Keeps each open card on its row: it runs after the list is laid out, so a scroll, a new row above or a resize
    /// moves the card with the row, and a row that has left the list closes it.
    pub(super) fn follow_row(&self, store: WeakEntity<SessionStore>) -> impl IntoElement {
        let (card, pulls, list) = (self.card.clone(), self.pulls.clone(), self.list.clone());
        canvas(
            move |_, window, cx| {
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
