//! The "+" menu of the composer (FUG-606): attach files, the prompt history, and the `@` and `/` signs that open the
//! caret menus. A sign goes in by the same edit as typing it, after a space when it would otherwise join a word.

use std::ops::Range;

use gpui::prelude::*;
use gpui::{div, Context, Div, Window};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::ComposerTarget;
use ui_kit::{button_glyph, panel_row, px, Tokens, ICON_MD, PANEL_GAP, PANEL_PAD, PANEL_ROW_H, TEXT_SM};

use crate::composer::Composer;
use crate::composer_panels::Kind;

#[derive(Clone, Copy, Debug)]
enum Item {
    Attach,
    History,
    Mention,
    Commands,
}

/// The mark that starts a row: an icon, or the sign the row types (Lucide has no bare slash).
#[derive(Clone, Copy, Debug)]
enum Mark {
    Icon(Lucide),
    Sign(&'static str),
}

const ITEMS: [(Item, Mark, &str, &str); 4] = [
    (Item::Attach, Mark::Icon(Lucide::Paperclip), "Attach files", ""),
    (Item::History, Mark::Icon(Lucide::Clock), "Prompt history", "Ctrl+R"),
    (Item::Mention, Mark::Icon(Lucide::AtSign), "Mention a file", "@"),
    (Item::Commands, Mark::Sign("/"), "Commands", "/"),
];

/// Where `sign` goes in `value` and what is inserted there so that it opens its menu: after the selection, which is
/// kept, and after a space when it would join a word (the menus read a sign only at the start or after a space).
fn sign_insert(value: &str, selection: Range<usize>, sign: char) -> (usize, String) {
    let at = selection.end;
    let joins = value.get(..at).and_then(|before| before.chars().next_back()).is_some_and(|c| !c.is_whitespace());
    (at, if joins { format!(" {sign}") } else { sign.to_string() })
}

/// The next row the arrows may stand on from `from`, `step` at a time, without wrapping.
pub(crate) fn next_enabled(enabled: &[bool], from: Option<usize>, step: isize) -> Option<usize> {
    let count = enabled.len() as isize;
    let mut at = from.map_or(if step > 0 { -1 } else { count }, |at| at as isize);
    loop {
        at += step;
        if at < 0 || at >= count {
            return from;
        }
        if enabled[at as usize] {
            return Some(at as usize);
        }
    }
}

impl Composer {
    /// Which rows can be picked: attaching needs a target, the history a composer the host did not lock.
    pub(crate) fn add_enabled(&self, cx: &gpui::App) -> [bool; 4] {
        let st = self.store.read(cx).state();
        let target = !matches!(st.target(), ComposerTarget::None);
        let unlocked = st.locked_text().is_none_or(str::is_empty);
        ITEMS.map(|(item, ..)| match item {
            Item::Attach => target,
            Item::History => unlocked,
            Item::Mention | Item::Commands => target,
        })
    }

    pub(crate) fn pick_add(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel_open(Kind::Add) || !self.add_enabled(cx).get(at).copied().unwrap_or(false) {
            return;
        }
        let Some((item, ..)) = ITEMS.get(at).copied() else { return };
        match item {
            Item::Attach => {
                self.close_panels(window, cx);
                self.store.update(cx, |store, cx| store.pick_files(cx));
            }
            Item::History => self.toggle_panel(Kind::Library, window, cx),
            Item::Mention => self.insert_sign('@', window, cx),
            Item::Commands => self.insert_sign('/', window, cx),
        }
    }

    fn insert_sign(&mut self, sign: char, window: &mut Window, cx: &mut Context<Self>) {
        // A composition owns the caret until the IME commits it.
        if self.input.read(cx).is_composing() {
            return;
        }
        self.close_panels(window, cx);
        let field = self.input_focus(cx);
        window.focus(&field, cx);
        self.input.update(cx, |input, cx| {
            let (at, insert) = sign_insert(&input.value(), input.selected_range(), sign);
            input.set_selected_range(at..at, cx);
            input.replace(insert, window, cx);
        });
        self.report_typed(cx);
        self.sync_menu(window, cx);
        cx.notify();
    }

    /// The menu's natural height and its content.
    pub(crate) fn add_panel(&mut self, cx: &mut Context<Self>) -> (f32, Div) {
        let t = Tokens::of(cx).clone();
        let height = 2.0 * PANEL_PAD + ITEMS.len() as f32 * PANEL_ROW_H;
        let enabled = self.add_enabled(cx);
        let cursor = self.panels.cursor;
        let rows: Vec<_> = ITEMS
            .into_iter()
            .zip(enabled)
            .enumerate()
            .map(|(at, ((_, mark, label, key), on))| {
                let slot = div().w(px(ICON_MD)).flex_shrink_0().flex().justify_center().map(|slot| match mark {
                    Mark::Icon(icon) => slot.child(button_glyph(icon, ICON_MD, on, cx)),
                    Mark::Sign(sign) => slot.text_color(t.icon_muted).child(sign),
                });
                let face = h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(PANEL_GAP))
                    .text_color(if on { t.fg } else { t.fg_muted })
                    .child(slot)
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .when(!key.is_empty(), |el| el.child(div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(key)));
                panel_row((Kind::Add.id(), at), label, PANEL_ROW_H, cursor == Some(at), on, face, cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_add(at, window, cx)))
            })
            .collect();
        let focus = &self.panels.pop(Kind::Add).focus;
        let content = v_flex().id(Kind::Add.id()).track_focus(focus).size_full().p(px(PANEL_PAD)).children(rows);
        (height, div().flex().flex_col().child(content))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_never_joins_the_word_before_it() {
        let end = |value: &str, sign| sign_insert(value, value.len()..value.len(), sign).1;
        assert_eq!(end("", '/'), "/");
        assert_eq!(end("run ", '@'), "@");
        assert_eq!(end("run\n", '@'), "@");
        assert_eq!(end("run", '@'), " @");
        assert_eq!(end("chạy", '/'), " /");
    }

    #[test]
    fn a_sign_goes_after_the_selection_and_keeps_it() {
        assert_eq!(sign_insert("fix this now", 4..8, '@'), (8, " @".to_owned()));
        assert_eq!(sign_insert("fix this now", 0..4, '/'), (4, "/".to_owned()));
        assert_eq!(sign_insert("run", 0..0, '@'), (0, "@".to_owned()));
    }

    #[test]
    fn the_arrows_skip_rows_that_are_off() {
        let on = [true, false, true, false];
        assert_eq!(next_enabled(&on, None, 1), Some(0));
        assert_eq!(next_enabled(&on, Some(0), 1), Some(2));
        assert_eq!(next_enabled(&on, Some(2), 1), Some(2));
        assert_eq!(next_enabled(&on, None, -1), Some(2));
    }
}
