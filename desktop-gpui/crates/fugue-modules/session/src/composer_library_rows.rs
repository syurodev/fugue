//! The drawing of the prompt library (FUG-607): the tabs and the quiet filter, one row per prompt or template, and the
//! quiet last row that saves the field as a template. Prompts and titles are drawn as plain text, cut with an ellipsis.

use gpui::prelude::*;
use gpui::{div, AnyElement, Context, Div, Window};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::ComposerLibrary;
use ui_kit::{
    button, icon_button, panel_row, panel_tabs, px, ring_room, text_input, ButtonKind, ControlSize, PanelTab, Tokens, CONTROL_H_COMPACT,
    PANEL_PAD, PANEL_ROW2_H, PANEL_ROW_H, PANEL_TAB_H, TEXT_SM,
};

use crate::composer::Composer;
use crate::composer_filter::{filter_header, HEADER_GAP, HEADER_H};
use crate::composer_library_view::{Entry, Tab};
use crate::composer_panels::Kind;

/// The most height the list asks for before it scrolls.
const LIST_MAX_H: f32 = 306.0;
const FOOTER_GAP: f32 = 4.0;

/// A prompt on one line: its line breaks and runs of spaces become one space, and only its start is laid out.
fn one_line(text: &str) -> String {
    text.split_whitespace().flat_map(|word| [" ", word]).skip(1).collect::<String>().chars().take(200).collect()
}

fn height(entry: &Entry) -> f32 {
    match entry {
        Entry::Prompt(_) => PANEL_ROW_H,
        Entry::Template(_) => PANEL_ROW2_H,
    }
}

impl Composer {
    fn entry_row(&self, at: usize, entry: &Entry, cursor: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx).clone();
        let line = |text: String| div().w_full().truncate().child(text);
        let (spoken, words, delete) = match entry {
            Entry::Prompt(text) => {
                let shown = one_line(text);
                (shown.clone(), v_flex().child(line(shown)), None)
            }
            Entry::Template(template) => {
                let words = v_flex()
                    .child(line(one_line(&template.title)))
                    .child(line(one_line(&template.body)).text_size(px(TEXT_SM)).text_color(t.fg_muted));
                let delete = (!template.builtin).then(|| (template.id.clone(), one_line(&template.title)));
                (one_line(&template.title), words, delete)
            }
        };
        let height = height(entry);
        let row = panel_row(("composer-library-row", at), spoken, height, cursor, true, words.w_full().min_w_0(), cx)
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
            .items_center()
            .gap_1()
            .child(div().flex_1().min_w_0().child(row))
            .children(delete)
            .into_any_element()
    }

    /// Under the list of templates: the row that saves the field's text, or the title it is saved under.
    fn template_footer(&self, cx: &mut Context<Self>) -> Div {
        if !self.library.saving {
            let empty = self.text(cx).trim().is_empty();
            let t = Tokens::of(cx);
            let words = div().text_color(t.fg_muted).child("Save prompt as template");
            let save = panel_row("composer-template-save", "Save prompt as template", PANEL_ROW_H, false, !empty, words, cx)
                .when(empty, |el| el.tooltip("Type the prompt to save first"))
                .on_click(cx.listener(|this, _, window, cx| this.start_saving(window, cx)));
            return div().child(save);
        }
        let save = button("composer-template-confirm", "Save", ButtonKind::Primary, ControlSize::Compact)
            .on_click(cx.listener(|this, _, window, cx| this.save_template(window, cx)));
        let cancel = button("composer-template-cancel", "Cancel", ButtonKind::Ghost, ControlSize::Compact)
            .on_click(cx.listener(|this, _, window, cx| this.stop_saving(window, cx)));
        h_flex()
            .h(px(PANEL_ROW_H))
            .items_center()
            .gap_1()
            .child(div().flex_1().min_w_0().child(text_input(&self.library.title, ControlSize::Compact)))
            .child(save)
            .child(cancel)
    }

    /// The panel's natural height, and its content.
    pub(crate) fn library_panel(&mut self, _: &mut Window, cx: &mut Context<Self>) -> (f32, Div) {
        // A locked vault holds no prompt: neither does the panel.
        if self.transcript.as_ref().is_some_and(|t| t.read(cx).locked()) {
            self.library.clear_history();
        }
        let entries = self.entries(cx);
        let t = Tokens::of(cx).clone();
        let tab = self.library.tab;
        let tabs = ["History", "Templates"].map(|label| PanelTab { label: label.into(), off: None }).into();
        let this = cx.weak_entity();
        let pick = move |ix: usize, window: &mut Window, cx: &mut gpui::App| {
            let tab = if ix == 0 { Tab::History } else { Tab::Templates };
            this.update(cx, |this, cx| this.library_tab(tab, window, cx)).ok();
        };
        let tabs = panel_tabs("composer-library-tabs", tabs, Some(usize::from(tab == Tab::Templates)), pick, cx);
        let header = filter_header(tabs, &self.library.search, "Filter prompts", false, cx);

        let list_h: f32 = entries.iter().map(height).sum::<f32>().clamp(PANEL_ROW_H, LIST_MAX_H);
        let footer_h = if tab == Tab::Templates { FOOTER_GAP + PANEL_ROW_H.max(PANEL_TAB_H.max(CONTROL_H_COMPACT)) } else { 0.0 };
        let natural = 2.0 * PANEL_PAD + HEADER_H + HEADER_GAP + list_h + footer_h;

        let cursor = self.panels.cursor.map(|at| at.min(entries.len().saturating_sub(1)));
        let rows: Vec<AnyElement> =
            entries.iter().enumerate().map(|(at, entry)| self.entry_row(at, entry, cursor == Some(at), cx)).collect();
        let words = if tab == Tab::History { "No earlier prompt matches." } else { "No template matches." };
        let empty = entries.is_empty().then(|| {
            div()
                .h(px(PANEL_ROW_H))
                .px(px(ui_kit::PANEL_INSET))
                .flex()
                .items_center()
                .text_size(px(TEXT_SM))
                .text_color(t.fg_muted)
                .child(words)
        });
        let list = ring_room(v_flex())
            .id("composer-library-list")
            .flex_1()
            .min_h(px(PANEL_ROW_H))
            .overflow_y_scroll()
            .track_scroll(&self.panels.pop(Kind::Library).scroll)
            .children(rows)
            .children(empty);
        let footer = (tab == Tab::Templates).then(|| self.template_footer(cx).flex_shrink_0().mt(px(FOOTER_GAP)));
        let content = v_flex().size_full().p(px(PANEL_PAD)).child(header).child(list).children(footer);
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
