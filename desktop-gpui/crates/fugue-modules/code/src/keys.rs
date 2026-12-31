//! The keys of the tabs and of the changes. They are heard by the slot that holds the module while it has a file open, so that the
//! window's own Cmd+W is untouched everywhere else.

use gpui::{actions, App, KeyBinding};
use gpui_component::input::SelectAll;

actions!(code_slot, [CloseTab, NextTab, PreviousTab, NextChange, PreviousChange]);

/// The key context of a slot with a file open.
pub const KEY_CONTEXT: &str = "CodeSlot";

pub fn bind_keys(cx: &mut App) {
    let at = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new(if cfg!(target_os = "macos") { "cmd-w" } else { "ctrl-w" }, CloseTab, at),
        KeyBinding::new("ctrl-tab", NextTab, at),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, at),
        // The changed lines, as in the JetBrains tools.
        KeyBinding::new("f7", NextChange, at),
        KeyBinding::new("shift-f7", PreviousChange, at),
        // Heard by a page that has the focus itself; its text and the editor bind their own, deeper.
        KeyBinding::new(if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" }, SelectAll, at),
    ]);
    if cfg!(target_os = "macos") {
        cx.bind_keys([KeyBinding::new("cmd-shift-]", NextTab, at), KeyBinding::new("cmd-shift-[", PreviousTab, at)]);
    }
}
