//! The New session button at the end of a workspace's row (FUG-692): there on hover, with the cursor on the row and
//! with the focus on it. It lies over the end of the name, which gives way only while the button shows.

use std::collections::HashMap;

use fugue_store::{Row, RowKind, WindowState};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, FocusHandle, MouseButton, SharedString, WeakEntity, Window};
use gpui_component::{tooltip::Tooltip, Disableable as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{px, row_icon_button, ICON_SM, ROW_BUTTON};

use crate::session_tree_view::SessionTreeView;
use crate::tree_row::OnHover;

/// What a workspace's button needs of the tree it is in.
pub(crate) struct Buttons {
    pub(crate) focus: HashMap<String, FocusHandle>,
    /// The workspace row under the pointer.
    pub(crate) hovered: Option<String>,
    pub(crate) window: WeakEntity<WindowState>,
}

/// The button of a workspace's row and whether it shows; `None` for any other row.
pub(crate) fn of_row(row: &Row, buttons: &Buttons, cursor: bool, window: &Window, cx: &App) -> Option<(AnyElement, bool)> {
    let RowKind::Workspace { id, name, blocked, .. } = &row.kind else { return None };
    let focus = buttons.focus.get(&row.key)?;
    let shown = cursor || buttons.hovered.as_deref() == Some(row.key.as_str()) || focus.contains_focused(window, cx);
    let (workspace, asked) = (id.clone(), buttons.window.clone());
    let press = move |_: &mut Window, cx: &mut App| {
        asked.update(cx, |w, cx| w.new_session_asked(workspace.clone(), cx)).ok();
    };
    Some((button(&row.key, (name, blocked), focus, shown, press, cx), shown))
}

/// Tells the tree when the pointer is on a workspace's row.
pub(crate) fn hover(view: WeakEntity<SessionTreeView>, key: String) -> OnHover {
    Box::new(move |over, _, cx| {
        view.update(cx, |view, cx| {
            if *over {
                view.hovered = Some(key.clone());
            } else if view.hovered.as_ref() == Some(&key) {
                view.hovered = None;
            }
            cx.notify();
        })
        .ok();
    })
}

/// What the button is called, and what its tooltip says: the reason while it is off.
pub(crate) fn words(workspace: &str, blocked: &str) -> (String, String) {
    let label = format!("New session in {workspace}");
    match blocked {
        "" => (label.clone(), label),
        reason => (format!("{label}. {reason}"), reason.to_owned()),
    }
}

fn button(
    row: &str,
    (workspace, blocked): (&str, &str),
    focus: &FocusHandle,
    shown: bool,
    on_press: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let (label, tip) = words(workspace, blocked);
    let id = SharedString::from(format!("new-session:{row}"));
    let inner = row_icon_button(id.clone(), Lucide::SquarePen, label, cx, move |_, window, cx| {
        cx.stop_propagation();
        on_press(window, cx);
    })
    .disabled(!blocked.is_empty());
    let tip = SharedString::from(tip);
    div()
        .id(SharedString::from(format!("slot:{id}")))
        .track_focus(focus)
        // The width is the button's; the height is that of a line, so the row is no taller with it.
        .w(px(ROW_BUTTON))
        .h(px(ICON_SM))
        .flex()
        .items_center()
        .justify_center()
        // A press here is the button's alone: the row neither folds nor takes the cursor.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        // On the wrapper, so that a button that is off still says why.
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .when(!shown, |el| el.opacity(0.0))
        .child(inner)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::words;

    #[test]
    fn the_button_names_its_workspace_and_says_why_it_is_off() {
        assert_eq!(words("fugue", ""), ("New session in fugue".to_owned(), "New session in fugue".to_owned()));
        let (label, tip) = words("fugue", "This workspace has no source folder.");
        assert_eq!(label, "New session in fugue. This workspace has no source folder.");
        assert_eq!(tip, "This workspace has no source folder.");
    }
}
