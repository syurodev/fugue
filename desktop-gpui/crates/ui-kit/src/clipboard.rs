//! The system clipboard as plain text (FUG-452). Modules call these and never gpui's clipboard directly. The
//! text is never logged.

use gpui::{App, ClipboardItem};

/// Puts `text` on the clipboard exactly as given.
pub fn copy_text(text: impl Into<String>, cx: &App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
}

/// The text on the clipboard, `None` when it holds none. It comes from another program: untrusted data.
pub fn clipboard_text(cx: &App) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}
