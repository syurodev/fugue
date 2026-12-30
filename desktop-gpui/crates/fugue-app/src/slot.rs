//! Slot islands: a header row (icon, title, subtitle, actions) over a body. The header's actions are the slot
//! grid's: Split and More open menus, Maximize and Close act at once, and each is off when the model refuses it.
//! Mirrors `desktop/src/kit/SlotContainer.tsx` and `SlotHeaderActions.tsx`.

use fugue_store::{Direction, GridModel, SlotId, SlotKind, Split};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Div, FontWeight, SharedString, Stateful, WeakEntity};
use gpui_component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_component::{h_flex, v_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;

use ui_kit::{icon_button, lucide, ButtonKind, ControlSize, Tokens, ICON_SM};

use crate::frame::AppFrame;
use crate::grid_drag::{SlotDrag, SlotGhost};
use crate::module_switch::HeaderSwap;
use ui_kit::{px, screen_px};

/// How much faster the workspace name shrinks than the session title when a slot is narrow (the title keeps its room).
const SUBTITLE_SHRINK: f32 = 8.0;

/// The height of a slot's header row, its bottom border included.
pub(crate) const HEADER_H: f32 = 40.0;

/// A slot no wider than this has no room for its title beside every button (three columns beside the sidebar).
const NARROW_W: f32 = 320.0;

/// Whether a slot `width` screen pixels wide has a narrow header; a slot with no width has not.
pub(crate) fn is_narrow(width: f32) -> bool {
    width > 0.0 && width <= f32::from(px(NARROW_W))
}

/// What a slot header shows; the frame builds it from the slot's kind.
pub struct SlotHeader {
    pub icon: Lucide,
    pub title: SharedString,
    pub subtitle: SharedString,
    /// A module's own header buttons, drawn before the slot's (Accounts puts Refresh here).
    pub extra: Option<AnyElement>,
    /// A module's tabs, which take the place of the title and the subtitle.
    pub tabs: Option<AnyElement>,
    /// Set when the header may start a slot drag (not while maximized, not for a lone slot).
    pub drag: Option<SlotDrag>,
    /// A narrow header gives its title the room: Split and Maximize go to the More menu (Close too beside `extra`),
    /// and the icon and the subtitle are left out.
    pub narrow: bool,
    /// Set while the slot changes module: the old icon and names fade out under the new ones.
    pub(crate) swap: Option<HeaderSwap>,
}

/// What the model allows for one slot, read once so the header and its menus agree.
#[derive(Clone, Copy)]
pub struct SlotCaps {
    pub split_right: bool,
    pub split_down: bool,
    pub maximize: bool,
    pub maximized: bool,
    pub close: bool,
    pub moves: [bool; 4],
    pub make_main: bool,
    /// The header may start a drag: more than one slot, none maximized.
    pub draggable: bool,
}

impl SlotCaps {
    pub fn of(grid: &GridModel, id: SlotId) -> Self {
        Self {
            split_right: grid.can_split(id, Split::Right),
            split_down: grid.can_split(id, Split::Down),
            maximize: grid.can_maximize(id),
            maximized: grid.maximized() == Some(id),
            close: grid.can_close(id),
            moves: [Direction::Left, Direction::Right, Direction::Up, Direction::Down].map(|d| grid.can_move(id, d)),
            make_main: grid.can_make_main(id),
            draggable: grid.maximized().is_none() && grid.slots().len() > 1,
        }
    }
}

pub fn kind_icon(kind: SlotKind) -> Lucide {
    match kind {
        SlotKind::Session => Lucide::MessageSquare,
        SlotKind::Inbox => Lucide::Inbox,
        SlotKind::Accounts => Lucide::CircleUser,
        SlotKind::Vault => Lucide::KeyRound,
        SlotKind::Subagents => Lucide::Bot,
        SlotKind::Code => Lucide::FileCode,
        SlotKind::Tasks => Lucide::Users,
        SlotKind::Workitems => Lucide::ListTodo,
        SlotKind::Memory => Lucide::Brain,
        SlotKind::Ssh => Lucide::Server,
        SlotKind::Api => Lucide::Globe,
        SlotKind::Database => Lucide::Database,
        SlotKind::ArgoCd => Lucide::Ship,
        SlotKind::Empty => Lucide::LayoutGrid,
    }
}

/// Runs a grid operation on the frame from a click or a menu item.
fn act(frame: &WeakEntity<AppFrame>, cx: &mut App, f: impl FnOnce(&mut AppFrame, &mut Context<AppFrame>)) {
    frame.update(cx, f).ok();
}

fn item(
    label: &'static str,
    enabled: bool,
    frame: &WeakEntity<AppFrame>,
    f: fn(&mut AppFrame, SlotId, &mut Context<AppFrame>),
    id: SlotId,
) -> PopupMenuItem {
    let frame = frame.clone();
    PopupMenuItem::new(label).disabled(!enabled).on_click(move |_, window, cx| {
        // A menu is also worked with the keyboard, and that change stays instant.
        let pointer = !window.last_input_was_keyboard();
        act(&frame, cx, |this, cx| this.travel(pointer, id, window, cx, |this, cx| f(this, id, cx)))
    })
}

/// A split from the menu: with the pointer the new slot grows from the edge it splits.
fn split_item(label: &'static str, enabled: bool, frame: &WeakEntity<AppFrame>, split: Split, id: SlotId) -> PopupMenuItem {
    let frame = frame.clone();
    PopupMenuItem::new(label).disabled(!enabled).on_click(move |_, window, cx| {
        let pointer = !window.last_input_was_keyboard();
        act(&frame, cx, |this, cx| this.travel(pointer, id, window, cx, |this, cx| this.split_slot(id, split, cx)))
    })
}

/// A header's icon, title and subtitle in a row; a narrow one has the title alone.
fn title_row(icon: Lucide, title: SharedString, subtitle: SharedString, narrow: bool, cx: &App) -> Div {
    let t = Tokens::of(cx);
    let (fg, subtle) = (t.fg, t.fg_subtle);
    let mut under = div().truncate().text_size(px(11.0)).text_color(subtle).child(subtitle);
    // In a narrow slot the workspace name gives way first, so the session's title stays readable.
    under.style().flex_shrink = Some(SUBTITLE_SHRINK);
    h_flex()
        .gap_2()
        .items_center()
        .min_w_0()
        .when(!narrow, |row| row.child(lucide(icon, ICON_SM, cx)))
        .child(div().truncate().text_size(px(12.0)).font_weight(FontWeight::MEDIUM).text_color(fg).child(title))
        .when(!narrow, |row| row.child(under))
}

/// `title_row`, or during a switch the new one on its way in over the old one fading out. Laid out the same either way.
fn names(icon: Lucide, title: SharedString, subtitle: SharedString, narrow: bool, swap: Option<HeaderSwap>, cx: &App) -> Div {
    let new = title_row(icon, title, subtitle, narrow, cx).debug_selector(|| "slot-title".into());
    let room = div().relative().flex_1().min_w_0();
    let Some(swap) = swap else { return room.child(new) };
    let new = new.relative().top(screen_px(f32::from(swap.at.shift))).opacity(swap.at.arriving);
    let gone = swap
        .gone
        .map(|(icon, title, subtitle)| title_row(icon, title, subtitle, narrow, cx).absolute().left_0().right_0().opacity(swap.at.leaving));
    room.children(gone).child(new)
}

/// The part of a header that the slot is dragged by.
fn grip(id: (&'static str, usize), drag: Option<SlotDrag>, frame: &WeakEntity<AppFrame>) -> Stateful<Div> {
    let frame = frame.clone();
    div().id(id).when_some(drag, |el, drag| {
        el.cursor_grab().on_drag(drag, move |drag, grab, _, cx| {
            // A new drag starts with no highlight left from the last one.
            act(&frame, cx, |this, _| this.slot_drop = None);
            cx.new(|_| SlotGhost::new(drag, grab))
        })
    })
}

/// The least of the header that drags the slot when tabs stand in it.
const FREE_W: f32 = 48.0;

/// The left of a header: its names, or a module's tabs and a free stretch after them, so that the slot
/// can still be dragged and a press on a tab never drags it.
#[allow(clippy::too_many_arguments)]
fn left(
    key: u32,
    icon: Lucide,
    title: SharedString,
    subtitle: SharedString,
    tabs: Option<AnyElement>,
    drag: Option<SlotDrag>,
    swap: Option<HeaderSwap>,
    narrow: bool,
    frame: &WeakEntity<AppFrame>,
    cx: &App,
) -> Div {
    let row = h_flex().gap_2().items_center().flex_1().min_w_0().overflow_hidden();
    let Some(tabs) = tabs else {
        let names = names(icon, title, subtitle, narrow, swap, cx);
        return row.child(grip(("slot-grip", key as usize), drag, frame).flex().flex_1().min_w_0().items_center().child(names));
    };
    // A module switch comes into tabs as it does into names: they arrive while the old name leaves.
    let tabs = match swap {
        Some(swap) => {
            let gone = swap.gone.map(|(icon, title, subtitle)| {
                title_row(icon, title, subtitle, narrow, cx).absolute().left_0().right_0().opacity(swap.at.leaving)
            });
            let tabs = div().min_w_0().flex().opacity(swap.at.arriving).child(tabs);
            div().relative().min_w_0().flex().children(gone).child(tabs).into_any_element()
        }
        None => tabs,
    };
    // No icon of the module beside them: it would read as a tab with no name.
    let free = grip(("slot-grip-free", key as usize), drag, frame).flex_1().min_w(px(FREE_W)).h_full();
    row.h_full().child(tabs).child(free)
}

/// The header's four actions, then what stands on the slot's island: the header and `body`.
pub fn slot(id: SlotId, header: SlotHeader, caps: SlotCaps, body: AnyElement, frame: &WeakEntity<AppFrame>, cx: &App) -> Div {
    let t = Tokens::of(cx);
    let border = t.border_subtle;
    let key = id.get();

    let split =
        icon_button(format!("slot-{key}-split"), ButtonKind::Ghost, Lucide::Columns2, "Split", ControlSize::Compact, cx, |_, _, _| {})
            .disabled(!caps.split_right && !caps.split_down)
            .dropdown_menu({
                let frame = frame.clone();
                move |menu, _, _| {
                    menu.item(split_item("Split right", caps.split_right, &frame, Split::Right, id)).item(split_item(
                        "Split down",
                        caps.split_down,
                        &frame,
                        Split::Down,
                        id,
                    ))
                }
            });

    let (max_icon, max_label) = if caps.maximized { (Lucide::Minimize2, "Restore") } else { (Lucide::Maximize2, "Maximize") };
    let maximize = icon_button(format!("slot-{key}-maximize"), ButtonKind::Ghost, max_icon, max_label, ControlSize::Compact, cx, {
        let frame = frame.clone();
        move |_, window, cx| {
            let pointer = !window.last_input_was_keyboard();
            act(&frame, cx, |this, cx| this.travel(pointer, id, window, cx, |this, cx| this.toggle_maximize(id, cx)))
        }
    })
    .disabled(!caps.maximize);

    let narrow = header.narrow;
    // Beside a module's own button (a Session's Resume) a narrow header has no room for Close either.
    let crowded = narrow && header.extra.is_some();
    let more = icon_button(format!("slot-{key}-more"), ButtonKind::Ghost, Lucide::Ellipsis, "More", ControlSize::Compact, cx, |_, _, _| {})
        .disabled(
            !caps.moves.iter().any(|m| *m)
                && !caps.make_main
                && !(narrow && (caps.split_right || caps.split_down || caps.maximize))
                && !(crowded && caps.close),
        )
        .dropdown_menu({
            let frame = frame.clone();
            move |menu, _, _| {
                let [left, right, up, down] = caps.moves;
                let menu = if narrow {
                    let restore = if caps.maximized { "Restore" } else { "Maximize" };
                    menu.item(split_item("Split right", caps.split_right, &frame, Split::Right, id))
                        .item(split_item("Split down", caps.split_down, &frame, Split::Down, id))
                        .item(item(restore, caps.maximize, &frame, |this, id, cx| this.toggle_maximize(id, cx), id))
                        .separator()
                } else {
                    menu
                };
                let menu = menu
                    .item(item("Move left", left, &frame, |this, id, cx| this.move_slot(id, Direction::Left, cx), id))
                    .item(item("Move right", right, &frame, |this, id, cx| this.move_slot(id, Direction::Right, cx), id))
                    .item(item("Move up", up, &frame, |this, id, cx| this.move_slot(id, Direction::Up, cx), id))
                    .item(item("Move down", down, &frame, |this, id, cx| this.move_slot(id, Direction::Down, cx), id))
                    .separator()
                    .item(item("Make main", caps.make_main, &frame, |this, id, cx| this.make_main(id, cx), id));
                if crowded {
                    menu.separator().item(item("Close", caps.close, &frame, |this, id, cx| this.close_slot(id, cx), id))
                } else {
                    menu
                }
            }
        });

    let close = icon_button(format!("slot-{key}-close"), ButtonKind::Ghost, Lucide::X, "Close", ControlSize::Compact, cx, {
        let frame = frame.clone();
        move |_, window, cx| {
            // The button is also worked with the keyboard, and that close stays instant.
            let pointer = !window.last_input_was_keyboard();
            act(&frame, cx, |this, cx| this.travel(pointer, id, window, cx, |this, cx| this.close_slot(id, cx)))
        }
    })
    .disabled(!caps.close);

    let head = h_flex()
        .h(px(HEADER_H))
        .flex_shrink_0()
        .map(|head| if narrow { head.px_2() } else { head.px_4() })
        .gap_2()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(border)
        .child(left(key, header.icon, header.title, header.subtitle, header.tabs, header.drag, header.swap, narrow, frame, cx))
        .child(
            h_flex()
                .flex_shrink_0()
                .gap(px(2.0))
                .items_center()
                .children(header.extra)
                .when(!narrow, |actions| actions.child(split).child(maximize))
                .child(more)
                .when(!crowded, |actions| actions.child(close)),
        );

    v_flex().size_full().min_h_0().child(head).child(body)
}

#[cfg(test)]
#[path = "slot_tests.rs"]
mod tests;
