//! What the sidebar asks the slot to open (FUG-529): a new form, that of a connection, or a copy. A form with
//! something to lose is asked about first, and what cannot be done is said before anything is left for it.

use fugue_store::{DatabaseEvent, DatabaseStore};
use gpui::{App, Context, Entity, SharedString, Subscription, Window};

use super::{Ask, DatabaseSlot, Page, SlotEvent};
use crate::form::FormEvent;

const NOT_OPENED: &str = "Not opened";
const NOT_DUPLICATED: &str = "Not duplicated";
const GONE: &str = "That connection is no longer there.";
const GONE_KEPT: &str = "That connection is no longer there, so this form stays.";
const MOVED: &str = "The workspace changed since you asked, so this form stays.";
const HELD: &str = "This connection is still being saved or copied. Try again when that is done.";

/// A copy the sidebar asked for, on its way.
pub(super) struct Copying {
    ticket: u64,
    workspace: (String, SharedString),
    _answer: Subscription,
}

impl DatabaseSlot {
    /// Whether what is asked is of a connection this workspace does not have.
    fn gone(&self, ask: &Ask, cx: &App) -> bool {
        match ask {
            Ask::New => false,
            Ask::Edit(id) | Ask::Duplicate(id) => self.store.read(cx).state().detailed(&self.workspace.0, id).is_none(),
            Ask::OpenTable(target) => self.store.read(cx).state().detailed(&self.workspace.0, &target.connection_id).is_none(),
        }
    }

    /// Why what was asked in `workspace` no longer holds, once the question about the open form is answered.
    fn stale(&self, ask: &Ask, workspace: &str, cx: &App) -> Option<&'static str> {
        if self.workspace.0 != workspace {
            Some(MOVED)
        } else {
            self.gone(ask, cx).then_some(GONE_KEPT)
        }
    }

    /// A form with something to lose asks before it makes way.
    pub(super) fn ask(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        self.failure = None;
        let gone = self.gone(&ask, cx);
        let Page::Form(form) = &self.page else { return self.answer(ask, window, cx) };
        let form = form.clone();
        let read = form.read(cx);
        let here = read.workspace().0 == self.workspace.0;
        let on_it = match &ask {
            Ask::New => here && read.is_fresh(cx),
            Ask::Edit(id) => here && read.connection_id() == id,
            Ask::Duplicate(_) => false,
            Ask::OpenTable(_) => false,
        };
        let held = read.is_held();
        let (slot, asked) = (cx.weak_entity(), self.workspace.0.clone());
        form.update(cx, |form, cx| {
            if on_it {
                form.focus(window, cx);
            } else if gone {
                form.refuse(GONE_KEPT, cx);
            } else if held {
                form.refuse(HELD, cx);
            } else {
                let then = FormEvent::Then(ask.clone());
                let refused = move |cx: &App| slot.upgrade().and_then(|slot| slot.read(cx).stale(&ask, &asked, cx));
                form.leave_unless(then, refused, window, cx);
            }
        });
    }

    /// Does what was asked, with no form in the way.
    pub(super) fn answer(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        // Also one that went while the form was asked about.
        if self.gone(&ask, cx) {
            self.back_to_start(true, window, cx);
            let title = if matches!(ask, Ask::Duplicate(_)) { NOT_DUPLICATED } else { NOT_OPENED };
            self.failure = Some((title, GONE.into()));
            return cx.notify();
        }
        match ask {
            Ask::New => {
                self.open_form_in(self.workspace.clone(), None, true, window, cx);
            }
            Ask::Edit(id) => {
                self.open_form_in(self.workspace.clone(), Some(id), true, window, cx);
            }
            Ask::Duplicate(id) => {
                self.back_to_start(true, window, cx);
                self.copy(id, window, cx);
            }
            Ask::OpenTable(target) => {
                self.show_table(target, window, cx);
            }
        }
    }

    fn copy(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        // Listening first: a send that fails ends the write inside the call, and a subscription made after it would
        // not hear of that.
        let answer = cx.subscribe_in(&self.store, window, Self::copied);
        match self.store.update(cx, |store, cx| store.duplicate(&workspace.0, &id, cx)) {
            Ok(ticket) => {
                self.copying = Some(Copying { ticket, workspace, _answer: answer });
            }
            Err(failure) => self.failure = Some((NOT_DUPLICATED, failure.message.into())),
        }
        cx.notify();
    }

    fn copied(&mut self, _: &Entity<DatabaseStore>, event: &DatabaseEvent, window: &mut Window, cx: &mut Context<Self>) {
        let DatabaseEvent::Settled { ticket, result, .. } = event else { return };
        let Some(copying) = self.copying.take_if(|copying| copying.ticket == *ticket) else { return };
        match result {
            Ok(id) => {
                cx.emit(SlotEvent::Saved { workspace: copying.workspace.0.clone(), id: id.clone() });
                // A form opened meanwhile stays, and a slot that is for another workspace by now opens none.
                let here = self.workspace.0 == copying.workspace.0;
                if self.open && here && matches!(self.page, Page::Start) {
                    let had = self.focus.contains_focused(window, cx);
                    self.open_form_in(copying.workspace, Some(id.clone()), had, window, cx);
                }
            }
            Err(failure) => self.failure = Some((NOT_DUPLICATED, failure.message.into())),
        }
        cx.notify();
    }
}
