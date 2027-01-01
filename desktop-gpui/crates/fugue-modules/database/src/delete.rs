//! The question before a connection is deleted (FUG-530), the same from its form and from the tree (FUG-529).

use fugue_store::DbFailure;
use gpui::{App, SharedString, Task, Window};
use ui_kit::{open_dialog, shown_file_name, DialogSpec};

/// Asks, and on yes calls `delete`. A delete that could not be sent keeps the question up with why.
pub(crate) fn ask_delete(name: &str, delete: impl Fn(&mut App) -> Result<(), DbFailure> + 'static, window: &mut Window, cx: &mut App) {
    let title = format!("Delete \u{201c}{}\u{201d}?", shown_file_name(name));
    let spec = DialogSpec::confirm(title, "Delete Connection")
        .message("The connection and its stored password are removed. The database itself is not touched.")
        .destructive();
    let submit = move |_: &mut Window, cx: &mut App| -> Task<Result<(), SharedString>> {
        Task::ready(delete(cx).map_err(|failure| failure.message.into()))
    };
    open_dialog(spec, submit, window, cx);
}
