//! The form's top line: the way back, what is being edited and what can be done with it.

use gpui::prelude::*;
use gpui::{div, AnyElement, Context, FontWeight};
use gpui_component::{h_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{button, icon_button, lucide, px, shown_file_name, ButtonKind, ControlSize, Tokens, ICON_SM, TEXT_BODY, TEXT_SM};

use super::Form;
use crate::chip::env_chip;

/// A quiet word that the save was made.
fn saved_note(cx: &gpui::App) -> AnyElement {
    let t = Tokens::of(cx);
    let (tone, muted) = (t.tone_success.fg, t.fg_muted);
    h_flex()
        .flex_shrink_0()
        .gap_1()
        .items_center()
        .child(lucide(Lucide::Check, ICON_SM, cx).text_color(tone))
        .child(div().text_size(px(TEXT_SM)).text_color(muted).child("Saved"))
        .into_any_element()
}

impl Form {
    /// `narrow` leaves the environment out, so that the name can be read; the form below says it.
    pub(super) fn header(&self, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let saved = self.draft.saved();
        let title = if saved { shown_file_name(&self.base.name) } else { "New Connection".to_owned() };
        let label = self.base.env_label.clone();
        let back = icon_button(
            "database-back",
            ButtonKind::Ghost,
            Lucide::ArrowLeft,
            "Back to Connections",
            ControlSize::Compact,
            cx,
            cx.listener(|this, _, window, cx| this.back(window, cx)),
        )
        .disabled(!self.draft.may_leave());
        let fg = Tokens::of(cx).fg;
        let name = h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .items_center()
            .child(div().min_w_0().truncate().text_size(px(TEXT_BODY)).font_weight(FontWeight::MEDIUM).text_color(fg).child(title))
            .when(!label.is_empty() && !narrow, |row| row.child(div().flex_shrink_0().child(env_chip("database-header-env", &label, cx))));
        let busy = self.saving.is_some();
        // Beside the button and in the name's room, so nothing moves when it comes or goes.
        let done = self.saved_note.then(|| saved_note(cx));
        let save = button("database-save", "Save", ButtonKind::Primary, ControlSize::Compact)
            .loading(busy)
            .disabled(!self.can_save(cx))
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
            .debug_selector(|| "database-save".into());
        h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap_2()
            .items_center()
            .px_3()
            .py_2()
            .child(back)
            .child(name)
            .children(done)
            .children((saved && !self.said_gone()).then(|| self.record_actions(cx)))
            .child(save)
            .into_any_element()
    }

    /// Duplicate and Delete, for a saved connection.
    fn record_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = self.store.read(cx).state();
        let free = state.busy().is_none() && !state.is_withheld(&self.workspace.0);
        let dirty = self.draft.is_dirty(&self.base);
        let copy_label = if dirty { "Save or discard the changes to duplicate" } else { "Duplicate" };
        let copy = icon_button(
            "database-duplicate",
            ButtonKind::Ghost,
            Lucide::Copy,
            copy_label,
            ControlSize::Compact,
            cx,
            cx.listener(|this, _, _, cx| this.duplicate(cx)),
        )
        .disabled(dirty || !free)
        .loading(self.copying.is_some());
        let delete = icon_button(
            "database-delete",
            ButtonKind::Ghost,
            Lucide::Trash,
            "Delete Connection",
            ControlSize::Compact,
            cx,
            cx.listener(|this, _, window, cx| this.ask_delete(window, cx)),
        )
        .disabled(!free)
        .loading(self.deleting.is_some());
        h_flex().flex_shrink_0().gap_1().child(copy).child(delete).into_any_element()
    }
}
