//! The prompt library (FUG-581): the session's earlier prompts and the prompt templates in one panel that grows out of
//! "+", filtered by typing. A pick fills the field and sends nothing. Its drawing is `composer_library_rows.rs`.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{Context, Entity, Subscription, Window};
use gpui_component::input::{InputEvent, InputState};

use fugue_store::{default_template_title, matches_words, recent_prompts, ComposerLibrary, PromptTemplate};

use crate::composer::Composer;
use crate::composer_panels::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tab {
    History,
    Templates,
}

pub(crate) struct LibraryUi {
    /// The filter: a text input with no face.
    pub(crate) search: Entity<InputState>,
    pub(crate) title: Entity<InputState>,
    pub(crate) tab: Tab,
    /// The title of the template being saved is asked for.
    pub(crate) saving: bool,
    /// The session's prompts as they were when the panel opened, newest first.
    history: Vec<String>,
    /// The rows of the tab under the filter; `None` when they have to be worked out again.
    entries: Option<Rc<Vec<Entry>>>,
}

impl LibraryUi {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Composer>) -> (Self, [Subscription; 3]) {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Type to filter"));
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Template title"));
        let on_search = cx.subscribe_in(&search, window, |this: &mut Composer, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                this.panels.cursor = Some(0);
                this.library.entries = None;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.confirm_library(window, cx),
            _ => {}
        });
        let on_title = cx.subscribe_in(&title, window, |this: &mut Composer, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save_template(window, cx);
            }
        });
        // A template saved or deleted, here or in another window.
        let templates = ComposerLibrary::global(cx);
        let on_templates = cx.observe(&templates, |this: &mut Composer, _, cx| {
            this.library.entries = None;
            cx.notify();
        });
        (Self { search, title, tab: Tab::History, saving: false, history: Vec::new(), entries: None }, [on_search, on_title, on_templates])
    }

    pub(crate) fn forget(&mut self) {
        self.clear_history();
        self.saving = false;
    }

    pub(crate) fn clear_history(&mut self) {
        if !self.history.is_empty() {
            self.history.clear();
            self.entries = None;
        }
    }

    pub(crate) fn is_composing(&self, cx: &gpui::App) -> bool {
        self.search.read(cx).is_composing() || self.title.read(cx).is_composing()
    }
}

pub(crate) enum Entry {
    Prompt(String),
    Template(PromptTemplate),
}

impl Entry {
    fn text(&self) -> &str {
        match self {
            Self::Prompt(text) => text,
            Self::Template(t) => &t.body,
        }
    }
}

impl Composer {
    /// Reads what the panel lists, as it opens.
    pub(crate) fn open_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompts = self.transcript.as_ref().map(|t| t.read(cx).user_prompts()).unwrap_or_default();
        self.library.history = recent_prompts(&prompts);
        self.library.tab = if self.library.history.is_empty() { Tab::Templates } else { Tab::History };
        self.library.saving = false;
        self.library.entries = None;
        self.panels.cursor = Some(0);
        let search = self.library.search.clone();
        search.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
    }

    /// The rows in view. Worked out again only when the tab, the filter or what is listed changed.
    pub(crate) fn entries(&mut self, cx: &mut Context<Self>) -> Rc<Vec<Entry>> {
        if let Some(entries) = &self.library.entries {
            return entries.clone();
        }
        let query = self.library.search.read(cx).value().to_string();
        let entries: Vec<Entry> = match self.library.tab {
            Tab::History => self.library.history.iter().filter(|p| matches_words(p, &query)).map(|p| Entry::Prompt(p.clone())).collect(),
            Tab::Templates => ComposerLibrary::global(cx)
                .read(cx)
                .templates()
                .into_iter()
                .filter(|t| matches_words(&format!("{}\n{}", t.title, t.body), &query))
                .map(Entry::Template)
                .collect(),
        };
        let entries = Rc::new(entries);
        self.library.entries = Some(entries.clone());
        entries
    }

    pub(crate) fn move_library_cursor(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.library.is_composing(cx) {
            return;
        }
        let count = self.entries(cx).len();
        if count == 0 {
            return;
        }
        let at = self.panels.cursor.unwrap_or(0).min(count - 1) as isize;
        let next = (at + by).rem_euclid(count as isize) as usize;
        self.panels.cursor = Some(next);
        self.panels.pop(Kind::Library).scroll.scroll_to_item(next);
    }

    pub(crate) fn confirm_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_entry(self.panels.cursor.unwrap_or(0), window, cx);
    }

    pub(crate) fn pick_entry(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        // A closing panel is still drawn: it must not act any more.
        if !self.panel_open(Kind::Library) || self.library.is_composing(cx) {
            return;
        }
        let Some(text) = self.entries(cx).get(at).map(|e| e.text().to_owned()) else { return };
        self.close_panels(window, cx);
        let field = self.input_focus(cx);
        window.focus(&field, cx);
        self.set_prompt(text, true, window, cx);
    }

    /// Escape in the panel: the title being asked for is given up first, then the panel closes.
    pub(crate) fn dismiss_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.library.is_composing(cx) || self.status.is_composing(cx) || self.panels.is_composing(cx) {
            return;
        }
        if self.panel_open(Kind::Mcp) && self.status.signing_in {
            self.leave_sign_in(window, cx);
        } else if self.panel_open(Kind::Library) && self.library.saving {
            self.stop_saving(window, cx);
        } else {
            self.close_panels(window, cx);
        }
    }

    pub(crate) fn stop_saving(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library.saving = false;
        let search = self.library.search.clone();
        search.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn start_saving(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = default_template_title(&self.text(cx));
        self.library.saving = true;
        let field = self.library.title.clone();
        field.update(cx, |input, cx| {
            input.set_value(title, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn save_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel_open(Kind::Library) || !self.library.saving || self.library.is_composing(cx) {
            return;
        }
        let body = self.text(cx);
        let typed = self.library.title.read(cx).value().trim().to_owned();
        let title = if typed.is_empty() { default_template_title(&body) } else { typed };
        ComposerLibrary::global(cx).update(cx, |library, cx| library.save_template(&title, &body, cx));
        self.panels.cursor = Some(0);
        self.stop_saving(window, cx);
    }

    pub(crate) fn library_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel_open(Kind::Library) {
            return;
        }
        self.library.tab = tab;
        self.library.entries = None;
        self.panels.cursor = Some(0);
        self.stop_saving(window, cx);
    }
}
