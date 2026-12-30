//! The grid's key bindings: Cmd/Ctrl+1..6 focus the slot at that place in reading order, Cmd/Ctrl+Shift+Enter
//! maximizes or restores the active slot, Cmd/Ctrl+Shift+M opens the agent panel of its composer. They are GPUI actions bound to the frame's key context, handled by the
//! frame, so they follow focus anywhere inside the window and never need a raw key listener.

use gpui::{actions, App, KeyBinding};

actions!(fugue, [FocusSlot1, FocusSlot2, FocusSlot3, FocusSlot4, FocusSlot5, FocusSlot6, ToggleMaximize, ToggleAgentPanel, CancelSlotDrag]);

/// The key context the frame's root sets; the bindings below apply inside it.
pub(crate) const KEY_CONTEXT: &str = "AppFrame";

pub(crate) fn install(cx: &mut App) {
    fugue_module_code::bind_keys(cx);
    let ctx = Some(KEY_CONTEXT);
    #[cfg(target_os = "macos")]
    let keys = ["cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6"];
    #[cfg(not(target_os = "macos"))]
    let keys = ["ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6"];
    cx.bind_keys([
        KeyBinding::new(keys[0], FocusSlot1, ctx),
        KeyBinding::new(keys[1], FocusSlot2, ctx),
        KeyBinding::new(keys[2], FocusSlot3, ctx),
        KeyBinding::new(keys[3], FocusSlot4, ctx),
        KeyBinding::new(keys[4], FocusSlot5, ctx),
        KeyBinding::new(keys[5], FocusSlot6, ctx),
        KeyBinding::new(crate::shortcuts::MAXIMIZE.keys, ToggleMaximize, ctx),
        KeyBinding::new(crate::shortcuts::AGENT_PANEL.keys, ToggleAgentPanel, ctx),
        KeyBinding::new("escape", CancelSlotDrag, ctx),
    ]);
}
