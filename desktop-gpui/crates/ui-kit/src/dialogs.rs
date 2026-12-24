//! The platform's file dialogs (FUG-452). Modules call these and never `cx.prompt_for_paths` or
//! `cx.prompt_for_new_path` directly; a form field with a path uses `PathField`.
//!
//! An answer is data for the client to pass on: nothing here reads or stats what was chosen, the host does.
//! A chosen path may hold any character the file system allows, and may not be UTF-8. It is never logged.
//!
//! Limits of gpui 0.3.0: a dialog cannot be told to show hidden files or where to start. The platform's own key
//! shows hidden files (Ctrl+H in GTK, Cmd+Shift+. on macOS). Linux cannot offer files and folders together.

use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};

use gpui::{App, PathPromptOptions, SharedString};

use crate::system_open::LocalPath;

/// How a dialog ended. Show nothing for `Cancelled` and a calm sentence for `Failed` (on Linux, no desktop
/// portal). `Debug` names the case only, never a path.
#[derive(Clone, PartialEq, Eq)]
pub enum Dialog<T> {
    Chosen(T),
    Cancelled,
    Failed,
}

impl<T> fmt::Debug for Dialog<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Chosen(_) => "Chosen",
            Self::Cancelled => "Cancelled",
            Self::Failed => "Failed",
        })
    }
}

/// What an open dialog offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PickKind {
    #[default]
    File,
    Folder,
}

#[derive(Clone, Debug, Default)]
pub struct PickOptions {
    pub kind: PickKind,
    pub multiple: bool,
    /// The text of the dialog's accept button, where the platform allows one.
    pub accept_label: Option<SharedString>,
}

fn prompt_options(options: PickOptions) -> PathPromptOptions {
    PathPromptOptions {
        files: options.kind == PickKind::File,
        directories: options.kind == PickKind::Folder,
        multiple: options.multiple,
        prompt: options.accept_label,
    }
}

fn answer<T, E, C>(result: Result<Result<Option<T>, E>, C>) -> Dialog<T> {
    match result {
        Ok(Ok(Some(value))) => Dialog::Chosen(value),
        Ok(Ok(None)) => Dialog::Cancelled,
        Ok(Err(_)) | Err(_) => Dialog::Failed,
    }
}

/// A choice with no path in it is a choice the platform could not give as a file (a remote location).
fn some_paths(dialog: Dialog<Vec<PathBuf>>) -> Dialog<Vec<PathBuf>> {
    match dialog {
        Dialog::Chosen(paths) if paths.is_empty() => Dialog::Failed,
        other => other,
    }
}

/// Opens the dialog for existing files or folders now; await the answer in a task. The one who awaits may be
/// gone by then: update a weak entity and ignore the error.
pub fn pick_paths(options: PickOptions, cx: &App) -> impl Future<Output = Dialog<Vec<PathBuf>>> + 'static {
    let chosen = cx.prompt_for_paths(prompt_options(options));
    async move { some_paths(answer(chosen.await)) }
}

/// A suggested name is a bare file name: no separator that would move the dialog elsewhere, no control character.
fn bare_name(name: &str) -> Option<&str> {
    (!name.is_empty() && name != "." && name != ".." && !name.chars().any(|c| c == '/' || c == '\\' || c.is_control())).then_some(name)
}

/// Opens the save dialog in `directory`, which must be a `LocalPath` (the Linux backend panics on a NUL):
/// otherwise no dialog opens and the answer is `Failed`. A suggested name that is not a bare file name is left
/// out. Choosing a path writes nothing, and the client writes nothing either: the path goes to the host.
pub fn pick_new_path(directory: &Path, suggested_name: Option<&str>, cx: &App) -> impl Future<Output = Dialog<PathBuf>> + 'static {
    let chosen = LocalPath::new(directory).map(|dir| cx.prompt_for_new_path(dir.as_path(), suggested_name.and_then(bare_name)));
    async move {
        match chosen {
            Some(chosen) => answer(chosen.await),
            None => Dialog::Failed,
        }
    }
}

#[cfg(test)]
#[path = "dialogs_tests.rs"]
mod tests;
