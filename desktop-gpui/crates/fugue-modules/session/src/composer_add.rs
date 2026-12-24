//! The "+" menu of the composer (FUG-606): attach files, the prompt history, and the `@` and `/` signs that open the
//! caret menus. A sign goes in by the same edit as typing it, after a space when it would otherwise join a word.

use std::ops::Range;

use gpui::prelude::*;
use gpui::{div, Context, Div, Window};
use gpui_component::v_flex;
use gpui_kit_assets::IconName as Lucide;

use fugue_store::ComposerTarget;
use ui_kit::{action_row, px, ActionMark, ROW_H};

use crate::composer::Composer;
use crate::composer_menus::PANEL_PAD;
use crate::composer_panels::Kind;

#[derive(Clone, Copy, Debug)]
enum Item {
    Attach,
    History,
    Mention,
    Commands,
}

const ITEMS: [(Item, ActionMark, &str, &str); 4] = [
    (Item::Attach, ActionMark::Icon(Lucide::Paperclip), "Attach files", ""),
    (Item::History, ActionMark::Icon(Lucide::Clock), "Prompt history", "Ctrl+R"),
    (Item::Mention, ActionMark::Icon(Lucide::AtSign), "Mention a file", "@"),
    (Item::Commands, ActionMark::Sign("/"), "Commands", "/"),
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
        let height = 2.0 * PANEL_PAD + ITEMS.len() as f32 * ROW_H + 2.0;
        let enabled = self.add_enabled(cx);
        let cursor = self.panels.cursor;
        let focus = self.panels.pop(Kind::Add).focus.clone();
        let rows: Vec<_> = ITEMS
            .into_iter()
            .zip(enabled)
            .enumerate()
            .map(|(at, ((_, icon, label, key), on))| {
                action_row((Kind::Add.id(), at), icon, label, key, cursor == Some(at), on, cx)
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_add(at, window, cx)))
            })
            .collect();
        let content = v_flex().id(Kind::Add.id()).track_focus(&focus).size_full().p(px(PANEL_PAD)).children(rows);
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
