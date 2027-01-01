//! `DatabaseSlot`: which page the slot shows, the start page or one connection's form, and the change from one to
//! the other. The connections themselves are in the sidebar (`tree`), which asks this slot to open forms. The list
//! is read when the slot is open and the app is not locked.

use fugue_store::{DatabaseEvent, DatabaseStore, DbStatus};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Render, SharedString, Subscription, Window};
use ui_kit::{screen_px, Leaves, Swap};

use crate::form::{Form, FormEvent};

enum Page {
    Start,
    Form(Entity<Form>),
}

impl Page {
    fn is(&self, other: &Page) -> bool {
        match (self, other) {
            (Self::Start, Self::Start) => true,
            (Self::Form(form), Self::Form(other)) => form == other,
            _ => false,
        }
    }
}

/// What the sidebar asks the slot for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    New,
    Edit(String),
    Duplicate(String),
}

/// What the slot tells the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlotEvent {
    /// The start page asks for the connections in the sidebar.
    ShowConnections,
    /// A save or a copy stands: this connection is the one to show in the tree.
    Saved { workspace: String, id: String },
}

/// A copy the sidebar asked for, on its way.
struct Copying {
    ticket: u64,
    workspace: (String, SharedString),
    _answer: Subscription,
}

pub struct DatabaseSlot {
    pub(crate) store: Entity<DatabaseStore>,
    /// The workspace the slot was opened from: its id and name, both empty with none.
    pub(crate) workspace: (String, SharedString),
    page: Page,
    /// The change of page that is still drawn, and the page that leaves, if one does.
    leaving: Option<(Swap, Option<Page>)>,
    /// The slot is in the grid.
    open: bool,
    locked: bool,
    /// The sidebar shows the connections.
    pub(crate) listed_beside: bool,
    copying: Option<Copying>,
    /// Why a copy asked from the sidebar was not made.
    pub(crate) failure: Option<SharedString>,
    focus: FocusHandle,
    form_events: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SlotEvent> for DatabaseSlot {}

impl DatabaseSlot {
    pub fn new(store: Entity<DatabaseStore>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&store, |_, _, cx| cx.notify());
        Self {
            store,
            workspace: Default::default(),
            page: Page::Start,
            leaving: None,
            open: false,
            locked: false,
            listed_beside: false,
            copying: None,
            failure: None,
            focus: cx.focus_handle(),
            form_events: None,
            _subscriptions: vec![observe],
        }
    }

    /// The workspace the slot was opened from; empty with none.
    pub fn workspace_id(&self) -> &str {
        &self.workspace.0
    }

    /// The saved connection whose form is on screen, with the workspace it was opened in.
    pub fn open_connection(&self, cx: &App) -> Option<(String, String)> {
        let Page::Form(form) = &self.page else { return None };
        let form = self.open.then(|| form.read(cx))?;
        let id = form.connection_id();
        (!id.is_empty()).then(|| (form.workspace().0, id.to_owned()))
    }

    /// Follows the app: whether the slot is on screen, whether the sidebar shows the connections, whether the app
    /// is locked and its workspace. A form that is open keeps the workspace it was opened in, and empties its
    /// secret fields itself when the vault locks.
    pub fn sync(&mut self, open: bool, listed_beside: bool, locked: bool, workspace: Option<(String, String)>, cx: &mut Context<Self>) {
        let workspace = workspace.map_or_else(Default::default, |(id, name)| (id, SharedString::from(name)));
        let changed = self.workspace != workspace;
        // No id is not another workspace: a lost host lists none for a while.
        let moved = !workspace.0.is_empty() && self.workspace.0 != workspace.0;
        self.workspace = workspace;
        self.locked = locked;
        if std::mem::replace(&mut self.listed_beside, listed_beside) != listed_beside {
            cx.notify();
        }
        if moved {
            self.failure = None;
            self.drop_untouched_form(cx);
        }
        // Closed, or given to another module: the form waits as it was, without its secrets.
        if std::mem::replace(&mut self.open, open) != open {
            cx.notify();
            if !open {
                self.leaving = None;
                if let Page::Form(form) = &self.page {
                    form.update(cx, |form, cx| form.hidden(cx));
                }
            }
        }
        let unread = *self.store.read(cx).state().list_status(&self.workspace.0) == DbStatus::NotRead;
        if open && (changed || unread) {
            self.read_list(cx);
        }
        if changed {
            cx.notify();
        }
    }

    /// A form of another workspace with nothing to lose does not stay over this one.
    fn drop_untouched_form(&mut self, cx: &mut Context<Self>) {
        let Page::Form(form) = &self.page else { return };
        if form.read(cx).workspace().0 != self.workspace.0 && form.clone().update(cx, |form, cx| form.discard_if_untouched(cx)) {
            (self.page, self.form_events, self.leaving) = (Page::Start, None, None);
        }
    }

    /// The slot was opened: the list is read again.
    pub fn opened(&mut self, cx: &mut Context<Self>) {
        self.read_list(cx);
    }

    pub(crate) fn read_list(&mut self, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        let workspace = self.workspace.0.clone();
        self.store.update(cx, |store, cx| store.read_list(&workspace, cx));
    }

    /// True while an input method holds uncommitted text in the form.
    pub fn is_composing(&self, cx: &App) -> bool {
        match &self.page {
            Page::Form(form) => form.read(cx).is_composing(cx),
            Page::Start => false,
        }
    }

    /// Opens the form of a new connection.
    pub fn new_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(Ask::New, window, cx);
    }

    /// Opens the form of a saved connection.
    pub fn edit_connection(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(Ask::Edit(id), window, cx);
    }

    /// Copies a saved connection and opens the form of the copy.
    pub fn duplicate_connection(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(Ask::Duplicate(id), window, cx);
    }

    /// A form with something to lose asks before it makes way.
    fn ask(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        self.failure = None;
        let Page::Form(form) = &self.page else { return self.answer(ask, window, cx) };
        let form = form.clone();
        let read = form.read(cx);
        let here = read.workspace().0 == self.workspace.0;
        let on_it = match &ask {
            Ask::New => here && read.is_fresh(cx),
            Ask::Edit(id) => here && read.connection_id() == id,
            Ask::Duplicate(_) => false,
        };
        if on_it {
            form.update(cx, |form, cx| form.focus(window, cx));
        } else {
            form.update(cx, |form, cx| form.leave_for(FormEvent::Then(ask), window, cx));
        }
    }

    /// Does what was asked, with no form in the way.
    fn answer(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        match ask {
            Ask::New => {
                self.open_form_in(self.workspace.clone(), None, true, window, cx);
            }
            Ask::Edit(id) => {
                if !self.open_form_in(self.workspace.clone(), Some(id), true, window, cx) {
                    self.back_to_start(true, window, cx);
                }
            }
            Ask::Duplicate(id) => {
                self.back_to_start(true, window, cx);
                self.copy(id, window, cx);
            }
        }
    }

    fn copy(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        match self.store.update(cx, |store, cx| store.duplicate(&workspace.0, &id, cx)) {
            Ok(ticket) => {
                let answer = cx.subscribe_in(&self.store, window, Self::copied);
                self.copying = Some(Copying { ticket, workspace, _answer: answer });
            }
            Err(failure) => self.failure = Some(failure.message.into()),
        }
        cx.notify();
    }

    fn copied(&mut self, _: &Entity<DatabaseStore>, event: &DatabaseEvent, window: &mut Window, cx: &mut Context<Self>) {
        let DatabaseEvent::Settled { ticket, result, .. } = event else { return };
        let Some(copying) = self.copying.take_if(|copying| copying.ticket == *ticket) else { return };
        match result {
            Ok(id) => {
                cx.emit(SlotEvent::Saved { workspace: copying.workspace.0.clone(), id: id.clone() });
                // A form opened meanwhile stays.
                if self.open && matches!(self.page, Page::Start) {
                    let had = self.focus.contains_focused(window, cx);
                    self.open_form_in(copying.workspace, Some(id.clone()), had, window, cx);
                }
            }
            Err(failure) => self.failure = Some(failure.message.into()),
        }
        cx.notify();
    }

    /// False for a connection whose details are not known: a form of it would save an empty one.
    fn open_form_in(
        &mut self,
        workspace: (String, SharedString),
        id: Option<String>,
        take_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let state = self.store.read(cx).state();
        let record = match id {
            Some(id) => match state.detailed(&workspace.0, &id) {
                Some(record) => Some(record.clone()),
                None => return false,
            },
            None => None,
        };
        let store = self.store.clone();
        let form = cx.new(|cx| Form::new(store, workspace, record, window, cx));
        self.form_events = Some(cx.subscribe_in(&form, window, Self::form_told));
        self.show(Page::Form(form.clone()), true, window, cx);
        if take_focus {
            form.update(cx, |form, cx| form.focus(window, cx));
        }
        true
    }

    fn form_told(&mut self, form: &Entity<Form>, event: &FormEvent, window: &mut Window, cx: &mut Context<Self>) {
        // What ends by itself, once a delete or a copy answers, moves the keyboard only if it was in the form
        // of a slot that is on screen.
        let had = self.open && form.read(cx).holds_focus(window, cx);
        match event {
            FormEvent::Back => self.back_to_start(true, window, cx),
            FormEvent::Removed => self.back_to_start(had, window, cx),
            // The copy opens where its original is, whatever the slot is for by now.
            FormEvent::Open(id) => {
                let workspace = form.read(cx).workspace();
                cx.emit(SlotEvent::Saved { workspace: workspace.0.clone(), id: id.clone() });
                if !self.open_form_in(workspace, Some(id.clone()), had, window, cx) {
                    self.back_to_start(had, window, cx);
                }
            }
            FormEvent::Then(ask) => self.answer(ask.clone(), window, cx),
            FormEvent::Saved(id) => {
                cx.emit(SlotEvent::Saved { workspace: form.read(cx).workspace().0, id: id.clone() });
                cx.notify();
            }
        }
    }

    fn back_to_start(&mut self, take_focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.show(Page::Start, false, window, cx);
        if take_focus {
            window.focus(&self.focus, cx);
        }
        self.read_list(cx);
    }

    fn show(&mut self, page: Page, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(page, Page::Start) {
            self.form_events = None;
        }
        // The start page over itself is not a change.
        if self.page.is(&page) {
            return;
        }
        let was = std::mem::replace(&mut self.page, page);
        // The keyboard stays instant.
        if window.last_input_was_keyboard() {
            self.leaving = None;
        } else {
            let now = cx.background_executor().now();
            self.leaving = Some(match self.leaving.take() {
                None => (Swap::new(now, forward), Some(was)),
                // A change during a change goes on from what is on screen.
                Some((swap, earlier)) => {
                    let back = earlier.as_ref().is_some_and(|earlier| earlier.is(&self.page));
                    let (swap, leaves) = swap.onto(now, back, forward, cx.reduce_motion());
                    let leaving = match leaves {
                        Leaves::Earlier => earlier,
                        Leaves::Newer => Some(was),
                        Leaves::Nothing => None,
                    };
                    (swap, leaving)
                }
            });
        }
        cx.notify();
    }

    fn draw(&mut self, page_is_leaving: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let page = if page_is_leaving { self.leaving.as_ref()?.1.as_ref()? } else { &self.page };
        Some(match page {
            Page::Start => self.start(cx),
            Page::Form(form) => form.clone().into_any_element(),
        })
    }
}

impl Render for DatabaseSlot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let at = self.leaving.as_ref().and_then(|(swap, _)| swap.at(window, cx));
        if at.is_none() {
            self.leaving = None;
        }
        let Some(arriving) = self.draw(false, cx) else { return div().into_any_element() };
        let room = div().relative().flex().flex_col().size_full().min_h_0().overflow_hidden().track_focus(&self.focus);
        let Some(at) = at else { return room.child(arriving).into_any_element() };
        let leaving = self.draw(true, cx).filter(|_| at.leaving > 0.0);
        let under = leaving.map(|page| {
            let held = div().absolute().inset_0().flex().flex_col().opacity(at.leaving).child(page);
            // Over the page that leaves and under the new one: nothing falls through to what is going.
            [held.into_any_element(), div().absolute().inset_0().occlude().into_any_element()]
        });
        let shift = f32::from(at.shift);
        let over = div().absolute().left_0().right_0().top(screen_px(shift)).bottom(screen_px(-shift));
        let over = over.flex().flex_col().opacity(at.arriving).child(arriving);
        room.children(under.into_iter().flatten()).child(over).into_any_element()
    }
}
