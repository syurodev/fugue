//! `DatabaseSlot`: which page the slot shows, the list or one connection's form, and the change from one to the
//! other. It asks for the list when the slot is open and the app is not locked.

use fugue_store::{DatabaseStore, DbStatus};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Entity, FocusHandle, Render, ScrollHandle, SharedString, Subscription, Window};
use ui_kit::{screen_px, Swap};

use crate::form::{Form, FormEvent};

enum Page {
    Start,
    Form(Entity<Form>),
}

pub struct DatabaseSlot {
    pub(crate) store: Entity<DatabaseStore>,
    /// The workspace of the selected session: its id and name, both empty with none.
    pub(crate) workspace: (String, SharedString),
    page: Page,
    /// The change of page that is still drawn, and the page that leaves.
    leaving: Option<(Swap, Page)>,
    locked: bool,
    focus: FocusHandle,
    pub(crate) scroll: ScrollHandle,
    form_events: Option<Subscription>,
    _observe: Subscription,
}

impl DatabaseSlot {
    pub fn new(store: Entity<DatabaseStore>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&store, |_, _, cx| cx.notify());
        Self {
            store,
            workspace: Default::default(),
            page: Page::Start,
            leaving: None,
            locked: false,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            form_events: None,
            _observe: observe,
        }
    }

    /// Follows the app: whether the slot is on screen, whether the app is locked and the workspace in view. A form
    /// that is open keeps the workspace it was opened in, and empties its secret fields itself when the vault locks.
    pub fn sync(&mut self, open: bool, locked: bool, workspace: Option<(String, String)>, cx: &mut Context<Self>) {
        let workspace = workspace.map_or_else(Default::default, |(id, name)| (id, SharedString::from(name)));
        let changed = self.workspace != workspace;
        self.workspace = workspace;
        self.locked = locked;
        let unread = *self.store.read(cx).state().list_status(&self.workspace.0) == DbStatus::NotRead;
        if open && (changed || unread) {
            self.read_list(cx);
        }
        if changed {
            cx.notify();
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

    /// Opens the form of a listed connection, or of a new one.
    pub(crate) fn open_form(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.store.read(cx).state();
        let record = id.and_then(|id| state.connection(&self.workspace.0, &id).and_then(|read| read.value()).cloned());
        let (store, workspace) = (self.store.clone(), self.workspace.clone());
        let form = cx.new(|cx| Form::new(store, workspace, record, window, cx));
        self.form_events = Some(cx.subscribe_in(&form, window, |this, _, event: &FormEvent, window, cx| match event {
            FormEvent::Back => {
                this.show(Page::Start, false, window, cx);
                window.focus(&this.focus, cx);
                this.read_list(cx);
            }
            FormEvent::Open(id) => this.open_form(Some(id.clone()), window, cx),
        }));
        self.show(Page::Form(form.clone()), true, window, cx);
        form.update(cx, |form, cx| form.focus(window, cx));
    }

    fn show(&mut self, page: Page, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(page, Page::Start) {
            self.form_events = None;
        }
        let was = std::mem::replace(&mut self.page, page);
        // The keyboard stays instant.
        self.leaving = (!window.last_input_was_keyboard()).then(|| (Swap::new(cx.background_executor().now(), forward), was));
        cx.notify();
    }

    fn draw(&mut self, page_is_leaving: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let page = if page_is_leaving { &self.leaving.as_ref()?.1 } else { &self.page };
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
