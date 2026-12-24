//! The prompt library (FUG-581): the session's earlier prompts and the prompt templates, searched in one panel that
//! grows out of its button, as the composer's other panels do. A pick fills the field and sends nothing.

use gpui::prelude::*;
use gpui::{div, AnyElement, Context, Div, Entity, Subscription, Window};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{default_template_title, matches_words, recent_prompts, ComposerLibrary, PromptTemplate};
use ui_kit::{
    button, icon_button, list_row, px, search_input, sliding_segments, text_input, ButtonKind, ControlSize, Segment, Tokens, CONTROL_H,
    ROW_H, SEGMENT_H, SEGMENT_INSET, TEXT_BODY, TEXT_CAPTION,
};

use crate::composer::Composer;
use crate::composer_menus::PANEL_PAD;
use crate::composer_panels::Kind;

const GAP: f32 = 6.0;
const TEMPLATE_ROW_H: f32 = 44.0;
/// The most height the list asks for before it scrolls.
const LIST_MAX_H: f32 = 300.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tab {
    History,
    Templates,
}

pub(crate) struct LibraryUi {
    pub(crate) search: Entity<InputState>,
    pub(crate) title: Entity<InputState>,
    tab: Tab,
    /// The title of the template being saved is asked for.
    saving: bool,
    /// The session's prompts as they were when the panel opened, newest first.
    history: Vec<String>,
}

impl LibraryUi {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Composer>) -> (Self, [Subscription; 2]) {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search prompts"));
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Template title"));
        let on_search = cx.subscribe_in(&search, window, |this: &mut Composer, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                this.panels.cursor = Some(0);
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
        (Self { search, title, tab: Tab::History, saving: false, history: Vec::new() }, [on_search, on_title])
    }

    pub(crate) fn forget(&mut self) {
        self.history.clear();
        self.saving = false;
    }

    pub(crate) fn is_composing(&self, cx: &gpui::App) -> bool {
        self.search.read(cx).is_composing() || self.title.read(cx).is_composing()
    }
}

enum Entry {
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

    fn height(&self) -> f32 {
        match self {
            Self::Prompt(_) => ROW_H,
            Self::Template(_) => TEMPLATE_ROW_H,
        }
    }
}

/// A prompt on one line: its line breaks and runs of spaces become one space, and only its start is laid out.
fn one_line(text: &str) -> String {
    text.split_whitespace().flat_map(|word| [" ", word]).skip(1).collect::<String>().chars().take(200).collect()
}

impl Composer {
    /// Reads what the panel lists, as it opens.
    pub(crate) fn open_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompts = self.transcript.as_ref().map(|t| t.read(cx).user_prompts()).unwrap_or_default();
        self.library.history = recent_prompts(&prompts);
        self.library.tab = if self.library.history.is_empty() { Tab::Templates } else { Tab::History };
        self.library.saving = false;
        self.panels.cursor = Some(0);
        let search = self.library.search.clone();
        search.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
    }

    fn entries(&self, cx: &mut Context<Self>) -> Vec<Entry> {
        let query = self.library.search.read(cx).value().to_string();
        match self.library.tab {
            Tab::History => self.library.history.iter().filter(|p| matches_words(p, &query)).map(|p| Entry::Prompt(p.clone())).collect(),
            Tab::Templates => ComposerLibrary::global(cx)
                .read(cx)
                .templates()
                .into_iter()
                .filter(|t| matches_words(&format!("{}\n{}", t.title, t.body), &query))
                .map(Entry::Template)
                .collect(),
        }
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

    fn pick_entry(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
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
        if self.library.is_composing(cx) || self.status.is_composing(cx) {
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

    fn stop_saving(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library.saving = false;
        let search = self.library.search.clone();
        search.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn start_saving(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = default_template_title(&self.text(cx));
        self.library.saving = true;
        let field = self.library.title.clone();
        field.update(cx, |input, cx| {
            input.set_value(title, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn save_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn library_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel_open(Kind::Library) {
            return;
        }
        self.library.tab = tab;
        self.panels.cursor = Some(0);
        self.stop_saving(window, cx);
    }

    fn entry_row(&self, at: usize, entry: Entry, cursor: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx).clone();
        let height = entry.height();
        let line = |text: String, size: f32, color| div().w_full().truncate().text_size(px(size)).text_color(color).child(text);
        let (spoken, words, delete) = match &entry {
            Entry::Prompt(text) => {
                let shown = one_line(text);
                (shown.clone(), v_flex().child(line(shown, TEXT_BODY, t.fg)), None)
            }
            Entry::Template(template) => {
                let words = v_flex().child(line(template.title.clone(), TEXT_BODY, t.fg)).child(line(
                    one_line(&template.body),
                    TEXT_CAPTION,
                    t.fg_muted,
                ));
                let delete = (!template.builtin).then(|| (template.id.clone(), template.title.clone()));
                (template.title.clone(), words, delete)
            }
        };
        let row = list_row(("composer-library-row", at), spoken, height, cursor, words, cx)
            .on_click(cx.listener(move |this, _, window, cx| this.pick_entry(at, window, cx)));
        let delete = delete.map(|(id, title)| {
            icon_button(
                ("composer-template-delete", at),
                ButtonKind::Ghost,
                Lucide::Trash,
                format!("Delete template {title}"),
                ControlSize::Compact,
                cx,
                move |_, _, cx| ComposerLibrary::global(cx).update(cx, |library, cx| library.delete_template(&id, cx)),
            )
        });
        h_flex()
            .w_full()
            .h(px(height))
            .flex_shrink_0()
            .gap_1()
            .child(div().flex_1().min_w_0().child(row))
            .children(delete)
            .into_any_element()
    }

    /// Under the list of templates: the button that saves the field's text, or the title it is saved under.
    fn template_footer(&self, cx: &mut Context<Self>) -> Div {
        if !self.library.saving {
            let empty = self.text(cx).trim().is_empty();
            let save = button("composer-template-save", "Save prompt as template", ButtonKind::Bordered, ControlSize::Default)
                .w_full()
                .disabled(empty)
                .when(empty, |el| el.tooltip("Type the prompt to save first"))
                .on_click(cx.listener(|this, _, window, cx| this.start_saving(window, cx)));
            return div().child(save);
        }
        let save = button("composer-template-confirm", "Save", ButtonKind::Primary, ControlSize::Default)
            .on_click(cx.listener(|this, _, window, cx| this.save_template(window, cx)));
        let cancel = button("composer-template-cancel", "Cancel", ButtonKind::Ghost, ControlSize::Default)
            .on_click(cx.listener(|this, _, window, cx| this.stop_saving(window, cx)));
        h_flex()
            .gap_1()
            .child(div().flex_1().min_w_0().child(text_input(&self.library.title, ControlSize::Default)))
            .child(save)
            .child(cancel)
    }

    /// The panel's natural height, and its content.
    pub(crate) fn library_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> (f32, Div) {
        // A locked vault holds no prompt: neither does the panel.
        if self.transcript.as_ref().is_some_and(|t| t.read(cx).locked()) {
            self.library.history.clear();
        }
        let entries = self.entries(cx);
        let t = Tokens::of(cx).clone();
        let tab = self.library.tab;
        let templates = ComposerLibrary::global(cx).read(cx).templates().len();
        let segments = vec![
            Segment { label: format!("History ({})", self.library.history.len()).into(), off: None },
            Segment { label: format!("Templates ({templates})").into(), off: None },
        ];
        let selected = usize::from(tab == Tab::Templates);
        let thumb = self.panels.library_thumb.value(selected as f32, window, cx);
        let this = cx.weak_entity();
        let pick = move |ix: usize, window: &mut Window, cx: &mut gpui::App| {
            let tab = if ix == 0 { Tab::History } else { Tab::Templates };
            this.update(cx, |this, cx| this.library_tab(tab, window, cx)).ok();
        };
        let tabs = sliding_segments("composer-library-tabs", segments, Some(selected), thumb, pick, cx);

        let list_h: f32 = entries.iter().map(Entry::height).sum::<f32>().max(ROW_H);
        let list_h = list_h.min(LIST_MAX_H);
        let footer_h = if tab == Tab::Templates { GAP + CONTROL_H } else { 0.0 };
        let natural = 2.0 * PANEL_PAD + SEGMENT_H + 2.0 * SEGMENT_INSET + GAP + CONTROL_H + GAP + list_h + footer_h + 2.0;

        let cursor = self.panels.cursor.map(|at| at.min(entries.len().saturating_sub(1)));
        let none = entries.is_empty();
        let rows: Vec<AnyElement> =
            entries.into_iter().enumerate().map(|(at, entry)| self.entry_row(at, entry, cursor == Some(at), cx)).collect();
        let words = if tab == Tab::History { "No earlier prompt matches." } else { "No template matches." };
        let empty =
            none.then(|| div().h(px(ROW_H)).px_2().flex().items_center().text_size(px(TEXT_CAPTION)).text_color(t.fg_muted).child(words));
        let list = v_flex()
            .id("composer-library-list")
            .flex_1()
            .min_h(px(ROW_H))
            .overflow_y_scroll()
            .track_scroll(&self.panels.pop(Kind::Library).scroll)
            .children(rows)
            .children(empty);
        let footer = (tab == Tab::Templates).then(|| self.template_footer(cx).flex_shrink_0().mt(px(GAP)));
        let content = v_flex()
            .size_full()
            .p(px(PANEL_PAD))
            .child(div().flex_shrink_0().mb(px(GAP)).child(tabs))
            .child(div().flex_shrink_0().mb(px(GAP)).child(search_input(&self.library.search, ControlSize::Default, cx)))
            .child(list)
            .children(footer);
        (natural, div().flex().flex_col().child(content))
    }
}

#[cfg(test)]
mod tests {
    use super::one_line;

    #[test]
    fn a_long_prompt_is_one_line_and_cut() {
        assert_eq!(one_line("  run\n\n the   tests \n"), "run the tests");
        assert_eq!(one_line(&"é ".repeat(400)).chars().count(), 200);
    }
}
