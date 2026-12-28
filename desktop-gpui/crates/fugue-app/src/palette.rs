//! The Command Palette and Quick Open (FUG-431): one overlay with two modes, drawn by the Kit's `Command` inside its
//! `Dialog` (a scrim, Escape and a click outside close it, and the focus it was opened from comes back).
//!
//! Keys. Cmd+K (Ctrl+K elsewhere) opens the commands; Cmd+P (Ctrl+P) opens Quick Open. Both work with the focus
//! anywhere in the main window, the composer included (the Kit's inputs bind neither: Ctrl+K is a Kit input's
//! delete-to-end-of-line only on macOS, where this uses Cmd). They are ignored while one of the frame's own text
//! inputs (the sidebar filter, a composer) has an IME composition. With the palette open the same keys switch
//! its mode, and Cmd/Ctrl+Enter opens the picked session beside the active slot, as Cmd/Ctrl+click does in the sidebar.
//!
//! The list is derived from the frame on every draw (`palette_list.rs`), so a vault that locks while the palette is
//! open empties Quick Open at once; nothing here keeps session or workspace names of its own.

use std::cell::Cell;
use std::rc::Rc;

use fugue_store::RowState;
use gpui::prelude::*;
use gpui::{
    actions, div, point, AnyElement, App, BoxShadow, Context, Entity, FontWeight, HighlightStyle, KeyBinding, Pixels, SharedString,
    StyledText, Subscription, WeakEntity, Window,
};
use gpui_component::command::{Command, CommandItem, CommandState};
use gpui_component::dialog::DialogEntrance;
use gpui_component::{h_flex, v_flex, Disableable as _, Sizable as _, Size, WindowExt as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{lucide, status_dot, Tokens, ICON_SM, LINE_BODY, RADIUS_CARD, TEXT_BODY, TEXT_CAPTION, TEXT_SM};

use crate::frame::AppFrame;
use crate::palette_decide::{opening, ListKey, Opening};
use crate::palette_list::{capped, command_listing, quick_listing, Listing, Mode, Pick, Row};
use crate::shortcuts;
use ui_kit::{px, screen_px};

actions!(fugue, [OpenCommandPalette, OpenQuickOpen]);
actions!(fugue_palette, [SwitchToCommands, SwitchToQuickOpen, OpenBeside]);

const KEY_CONTEXT: &str = "Palette";
const WIDTH: f32 = 640.0;
/// From the window's top edge: the upper third, where Spotlight sits.
const TOP: f32 = 96.0;
const LIST_MAX_H: f32 = 360.0;
/// The height of a row's content, fixed so that the list's height can be a whole number of rows.
const ROW_LINE: f32 = LINE_BODY;
/// What the Kit adds around it, in rems: `py_1p5` on a row, `p_1` on the list.
const ROW_PAD_REMS: f32 = 0.75;
const LIST_PAD_REMS: f32 = 0.5;

/// The tallest list under `max` that ends between two rows, not through one. All in screen pixels; at least one row.
fn whole_rows_h(rem: f32, line: f32, max: f32) -> f32 {
    let (row, pad) = (line + rem * ROW_PAD_REMS, rem * LIST_PAD_REMS);
    ((max - pad) / row).floor().max(1.0) * row + pad
}
/// The query field, the footer and the gap under the sheet, which the list leaves room for.
const CHROME_H: f32 = 140.0;

pub(crate) fn install(cx: &mut App) {
    let (commands, quick, beside) = (shortcuts::COMMAND_PALETTE.keys, shortcuts::QUICK_OPEN.keys, shortcuts::OPEN_BESIDE.keys);
    cx.bind_keys([
        KeyBinding::new(commands, OpenCommandPalette, None),
        KeyBinding::new(quick, OpenQuickOpen, None),
        KeyBinding::new(commands, SwitchToCommands, Some(KEY_CONTEXT)),
        KeyBinding::new(quick, SwitchToQuickOpen, Some(KEY_CONTEXT)),
        // The Kit's input binds Cmd/Ctrl+Enter itself; this one is later and names the palette, so it wins inside it.
        KeyBinding::new(beside, OpenBeside, Some("Palette > Input")),
    ]);
}

/// The frame's two open actions, attached to its root so they work with the focus anywhere inside the window.
pub(crate) fn frame_actions(root: gpui::Div, cx: &mut Context<AppFrame>) -> gpui::Div {
    root.on_action(cx.listener(|this, _: &OpenCommandPalette, window, cx| this.open_palette(Mode::Commands, window, cx)))
        .on_action(cx.listener(|this, _: &OpenQuickOpen, window, cx| this.open_palette(Mode::QuickOpen, window, cx)))
}

/// `TOP`, unless the sheet at its tallest would then run past the window's bottom: it moves up as far as it has to.
fn sheet_top(window_height: Pixels) -> Pixels {
    let room = window_height - px(LIST_MAX_H) - px(CHROME_H);
    px(TOP).min(room.max(window_height * 0.08))
}

/// Opens the overlay in `mode`, unless a dialog is already up.
pub(crate) fn open(frame: WeakEntity<AppFrame>, mode: Mode, window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let view = cx.new(|cx| PaletteView::new(frame, mode, window, cx));
    let focus_once = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if focus_once.replace(false) {
            let state = view.read(cx).state.clone();
            state.update(cx, |state, cx| state.focus(window, cx));
        }
        let t = Tokens::of(cx);
        // A hairline in both appearances and a soft drop shadow (0 8 30): the sheet floats over the scrim.
        let lift = BoxShadow { color: t.shadow, offset: point(px(0.), px(8.)), blur_radius: px(30.), spread_radius: px(0.), inset: false };
        // At a large text size the sheet is held inside the window: narrower, and higher up.
        let view_size = window.viewport_size();
        dialog
            .close_button(false)
            .margin_top(sheet_top(view_size.height))
            .w(px(WIDTH).min(view_size.width - px(32.)))
            .p_0()
            .border_color(t.border_subtle)
            .shadow(vec![lift])
            // Opened by a chord many times a day: it appears and leaves at once (FUG-571).
            .entrance(DialogEntrance::None)
            .child(view.clone())
    });
}

struct PaletteView {
    frame: WeakEntity<AppFrame>,
    mode: Mode,
    state: Entity<CommandState>,
    query: String,
    /// The list and what it was built from. A frame notification that changes none of the key (a transcript row
    /// streaming in) keeps it, so typing and streaming never rebuild thousands of entries per delta.
    listing: Option<(ListKey, Rc<Listing>)>,
    _frame_changed: Option<Subscription>,
    _activated: Subscription,
}

impl PaletteView {
    fn new(frame: WeakEntity<AppFrame>, mode: Mode, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| CommandState::new(window, cx));
        let watch = frame.upgrade().map(|frame| cx.observe(&frame, |_, _, cx| cx.notify()));
        // What a search found is forgotten with the overlay.
        cx.on_release(|this, cx| this.search("", cx)).detach();
        // The windows share one search: the one in front asks again for its own text.
        let _activated = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.search(&this.query, cx);
            }
        });
        Self { frame, mode, state, query: String::new(), listing: None, _frame_changed: watch, _activated }
    }

    /// Quick Open's text goes to the host, for the sessions that are not listed. Not behind the vault gate.
    fn search(&self, text: &str, cx: &mut App) {
        let Some(frame) = self.frame.upgrade() else { return };
        let frame = frame.read(cx);
        let text = if self.mode == Mode::QuickOpen && !frame.palette_facts(cx).gated { text } else { "" };
        let (store, text) = (frame.store.clone(), text.to_owned());
        store.update(cx, |store, cx| store.quick_search(&text, cx));
    }

    fn listing(&mut self, cx: &App) -> Rc<Listing> {
        let Some(frame) = self.frame.upgrade() else { return Rc::default() };
        let frame = frame.read(cx);
        let facts = frame.palette_facts(cx);
        let store = frame.store.read(cx);
        let key = ListKey::new(self.mode, &self.query, facts, store.tree().rev());
        if let Some((built_from, listing)) = &self.listing {
            if *built_from == key {
                return listing.clone();
            }
        }
        let listing = Rc::new(match self.mode {
            Mode::Commands => command_listing(&facts, &self.query),
            Mode::QuickOpen => quick_listing(facts.gated, || store.tree().quick_entries(), &self.query),
        });
        self.listing = Some((key, listing.clone()));
        listing
    }

    fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        if self.query != query {
            self.query = query.to_owned();
            self.search(query, cx);
            cx.notify();
        }
    }

    fn switch(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        // The same rule as opening: behind the vault gate Quick Open is not offered, so the switch stays on commands.
        let Some(frame) = self.frame.upgrade() else { return };
        let facts = frame.read(cx).palette_facts(cx);
        let Opening::Open(mode) = opening(mode, &facts, false) else { return };
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.query.clear();
        self.search("", cx);
        self.state.update(cx, |state, cx| state.set_query("", window, cx));
        cx.notify();
    }

    /// Picks row `ix` of the current list. The overlay closes (which gives the focus back) and, after that, the frame
    /// acts, so what the action focuses is not overwritten by the restore.
    fn pick(&mut self, ix: usize, beside: bool, window: &mut Window, cx: &mut Context<Self>) {
        // No list yet means nothing was drawn to pick from.
        let Some(row) = self.listing.as_ref().and_then(|(_, l)| l.rows.get(ix)).cloned() else { return };
        if row.off.is_some() {
            return;
        }
        let frame = self.frame.clone();
        window.defer(cx, move |window, cx| {
            window.close_dialog(cx);
            frame.update(cx, |frame, cx| frame.run_palette_pick(&row.pick, beside, window, cx)).ok();
        });
    }

    fn pick_selected(&mut self, beside: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.state.read(cx).selected_index() {
            self.pick(path.row, beside, window, cx);
        }
    }
}

impl Render for PaletteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The list gives way first: the input above it and the footer below stay on screen.
        let height = window.viewport_size().height;
        let cap = px(LIST_MAX_H).min(height - sheet_top(height) - px(CHROME_H));
        let list_h = whole_rows_h(window.rem_size().into(), f32::from(px(ROW_LINE)), cap.into());
        let listing = self.listing(cx);
        let mode = self.mode;
        let me = cx.entity().downgrade();
        let t = Tokens::of(cx);
        let (fg_subtle, border) = (t.fg_subtle, t.border_subtle);

        let items = listing.rows.iter().enumerate().map(|(i, row)| {
            let shared = listing.clone();
            CommandItem::new()
                .label(row.title.clone())
                .disabled(row.off.is_some())
                .child(move |_, cx| shared.rows.get(i).map_or_else(|| div().into_any_element(), |row| row_view(row, cx)))
        });
        let (placeholder, none_found) = match mode {
            Mode::Commands => ("Type a command", "No command matches"),
            Mode::QuickOpen => ("Jump to a session or workspace", "No session or workspace matches"),
        };
        let notice = listing.notice;
        let more = capped(&listing);
        // With rows listed the notice goes in the footer; with none it is the list's own text.
        let footer_notice = notice.filter(|_| !listing.rows.is_empty());
        let command = Command::new(&self.state)
            .items(items)
            .filterable(false)
            .bordered(false)
            .with_size(Size::Large)
            .max_h(screen_px(list_h))
            // The Kit paints the whole command in a square `popover` background when it has no border of its own; round it
            // to the surface so that background does not show outside the surface's corners.
            .rounded(px(RADIUS_CARD - 1.0))
            .placeholder(placeholder)
            .on_query({
                let me = me.clone();
                move |query, _, cx| {
                    me.update(cx, |view, cx| view.set_query(query, cx)).ok();
                }
            })
            .on_confirm(move |path, window, cx| {
                me.update(cx, |view, cx| view.pick(path.row, false, window, cx)).ok();
            })
            .empty(move |_, _, _| div().p_3().text_size(px(TEXT_BODY)).text_color(fg_subtle).child(notice.unwrap_or(none_found)))
            .footer(move |_, _, _| footer(mode, notice.is_some(), more, footer_notice, fg_subtle, border));

        div()
            .key_context(KEY_CONTEXT)
            // The surface rounds its corners; square content (the list's rows, the footer rule) is cut to the same
            // radius, inside the 1 px hairline, so nothing shows at the corners.
            .rounded(px(RADIUS_CARD - 1.0))
            .overflow_hidden()
            .on_action(cx.listener(|this, _: &SwitchToCommands, window, cx| this.switch(Mode::Commands, window, cx)))
            .on_action(cx.listener(|this, _: &SwitchToQuickOpen, window, cx| this.switch(Mode::QuickOpen, window, cx)))
            .on_action(cx.listener(|this, _: &OpenBeside, window, cx| this.pick_selected(true, window, cx)))
            .child(command)
    }
}

fn footer(
    mode: Mode,
    locked: bool,
    more: Option<(usize, usize)>,
    notice: Option<&'static str>,
    color: gpui::Hsla,
    border: gpui::Hsla,
) -> impl IntoElement {
    let hint = match (mode, locked) {
        (_, true) => "Esc closes".to_owned(),
        (Mode::Commands, false) => "\u{2191}\u{2193} move   \u{21b5} run   Esc close".to_owned(),
        (Mode::QuickOpen, false) => {
            format!("\u{2191}\u{2193} move   \u{21b5} open   {} open beside   Esc close", shortcuts::OPEN_BESIDE.hint)
        }
    };
    let cap = more.map(|(shown, total)| format!("Showing {shown} of {total}. Keep typing to narrow."));
    v_flex()
        .px_3()
        .py_2()
        .gap_0p5()
        .border_t_1()
        .border_color(border)
        .text_size(px(TEXT_CAPTION))
        .text_color(color)
        .children(notice)
        .children(cap)
        .child(hint)
}

fn row_view(row: &Row, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let (info, warning, danger, subtle) = (t.status_info, t.status_warning, t.status_danger, t.fg_subtle);
    let icon = row.icon.unwrap_or(match &row.pick {
        Pick::Command(_) => Lucide::Command,
        Pick::Session(_) => Lucide::MessageSquare,
        Pick::Workspace(_) => Lucide::FolderTree,
    });
    let match_style = HighlightStyle { font_weight: Some(FontWeight::BOLD), color: Some(info), ..HighlightStyle::default() };
    let (title_marks, detail_marks) = if row.in_detail { (&[][..], &row.positions[..]) } else { (&row.positions[..], &[][..]) };
    let status = row.off.map(str::to_owned).or_else(|| row.shortcut.map(str::to_owned)).unwrap_or_else(|| row.status.clone());
    let status_color = match row.state {
        Some(RowState::NeedsApproval) => warning,
        Some(RowState::Failed) => danger,
        _ => subtle,
    };
    // What waits on the user also gets the sidebar's dot and a heavier word: the colour alone is close to the
    // ordinary status text.
    let attention = matches!(row.state, Some(RowState::NeedsApproval | RowState::Failed));
    h_flex()
        .w_full()
        .min_w_0()
        .h(px(ROW_LINE))
        .line_height(px(ROW_LINE))
        .gap_2()
        .items_center()
        .child(lucide(icon, ICON_SM, cx).flex_shrink_0())
        .child(div().flex_shrink_0().max_w(px(WIDTH * 0.5)).truncate().text_size(px(TEXT_BODY)).child(marked(
            &row.title,
            title_marks,
            match_style,
        )))
        .child(div().flex_1().min_w_0().truncate().opacity(0.7).text_size(px(TEXT_SM)).child(marked(
            &row.detail,
            detail_marks,
            match_style,
        )))
        .when(!status.is_empty(), |el| {
            el.when(attention, |el| el.child(status_dot(status_color))).child(
                div()
                    .flex_shrink_0()
                    .max_w(px(WIDTH * 0.3))
                    .truncate()
                    .mr_1()
                    .text_size(px(TEXT_SM))
                    .text_color(status_color)
                    .when(attention, |el| el.font_weight(FontWeight::MEDIUM))
                    .child(SharedString::from(status)),
            )
        })
        .into_any_element()
}

/// `text` with the chars at `positions` drawn in `style`.
fn marked(text: &str, positions: &[usize], style: HighlightStyle) -> StyledText {
    let mut ranges: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    for (index, (byte, c)) in text.char_indices().enumerate() {
        if positions.binary_search(&index).is_ok() {
            let end = byte + c.len_utf8();
            match ranges.last_mut() {
                Some((range, _)) if range.end == byte => range.end = end,
                _ => ranges.push((byte..end, style)),
            }
        }
    }
    StyledText::new(text.to_owned()).with_highlights(ranges)
}

#[cfg(test)]
#[path = "palette_search_tests.rs"]
mod tests;
