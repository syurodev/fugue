//! What stands in front of the app while the vault is not known to be unlocked. It is drawn in the frame the lock
//! arrives in, with nothing fading, and nothing of the app is built behind it.

use gpui::prelude::*;
use gpui::{App, Context, Div};
use gpui_component::{h_flex, v_flex};
use ui_kit::{px, Tokens};

use crate::frame::AppFrame;
use crate::grid_view::GAP;

impl AppFrame {
    /// True while the vault stands in front of the app: a real host whose vault is not known to be unlocked. It
    /// does not look at the connection, so a lost link with a locked or unread vault is still closed; the gate
    /// draws the link-state screen in its own place while the link is down.
    pub(crate) fn gated(&self, cx: &App) -> bool {
        let store = self.store.read(cx);
        store.is_live() && store.vault_blocks(cx)
    }

    /// The whole window while gated.
    pub(crate) fn render_gate(&mut self, cx: &mut Context<Self>) -> Div {
        let t = Tokens::of(cx);
        let (app_bg, fg) = (t.app_bg, t.fg);
        // A focus request made just before the lock must not fire after the unlock.
        self.focus_request = false;
        // Nor is a file found or asked for before it offered or opened after it.
        self.finder.kept = None;
        self.finder.waiting = None;
        (self.finder.pressed, self.finder.looked) = (None, None);
        self.slot_motion = None;
        self.switches.clear();
        self.reveal.cover();
        // The vault is not unlocked: only the title bar and the gate are drawn. No rail, sidebar or slot exists
        // to click, and no module view is built or asked to open.
        // While the link is down the gate is replaced by the link-state screen, so the vault form is not drawn
        // over a connection that cannot carry it, and nothing of the app shows through.
        let content = self.render_link_state(cx).unwrap_or_else(|| self.vault_gate.clone().into_any_element());
        let island = ui_kit::island(cx).flex_1().min_w_0().child(content);
        let body = h_flex().items_stretch().flex_1().min_h_0().px(px(GAP)).pb(px(GAP)).child(island);
        // Cmd/Ctrl+K works behind the gate too (it lists only what works there); Cmd/Ctrl+P opens the same list, because Quick Open is not offered there.
        let frame = crate::palette::frame_actions(v_flex().size_full(), cx)
            .track_focus(&self.focus)
            .bg(app_bg)
            .text_color(fg)
            .text_size(px(13.0))
            .child(self.render_title_bar(cx))
            .child(body);
        self.surface(frame)
    }
}
