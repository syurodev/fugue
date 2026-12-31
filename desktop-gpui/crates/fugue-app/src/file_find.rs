//! A file name pressed in a transcript (FUG-710): the host says which files it may mean. One opens, several are
//! offered in a menu, none is said in a notice.

use std::rc::Rc;

use fugue_module_session::FileTarget;
use fugue_store::{ComposerEvent, ComposerStore, FoundPath, MenuAnswer, MenuRead};
use gpui::{AnyWindowHandle, AppContext as _, Context, Entity, SharedString, Subscription, Window};
use gpui_component::notification::Notification;
use gpui_component::WindowExt as _;
use ui_kit::{ContextMenu, MenuEntry, MenuItem};

use crate::frame::AppFrame;

/// The characters of a folder a row of the menu has room for, and of a name a notice says.
const LABEL: usize = 26;
const SAID: usize = 120;

/// The window's one search for a pressed name; a later press takes its place.
pub(crate) struct Finder {
    pub(crate) menu: Entity<ContextMenu>,
    waiting: Option<Subscription>,
    /// The frame's own window: the menu and the notices go there, whichever window is in use when the host answers.
    window: AnyWindowHandle,
    /// The notices said, for a test to count.
    #[cfg(test)]
    pub(crate) said: usize,
}

impl Finder {
    pub(crate) fn new(window: &Window, cx: &mut Context<AppFrame>) -> Self {
        Self {
            menu: cx.new(ContextMenu::new),
            waiting: None,
            window: window.window_handle(),
            #[cfg(test)]
            said: 0,
        }
    }
}

/// The last `keep` characters.
fn tail(text: &str, keep: usize) -> &str {
    text.char_indices().rev().nth(keep.saturating_sub(1)).map_or(text, |(at, _)| &text[at..])
}

/// What a row of the menu says of each file: its folder, as the name is what was pressed. A long one keeps its first
/// folder and its end. Folders that would then read alike are said whole, with their root.
pub(crate) fn labels(files: &[FoundPath]) -> Vec<String> {
    let folder = |file: &FoundPath| match file.path.rsplit_once('/') {
        Some((folder, _)) => folder.to_owned(),
        None => format!("{}/", file.root_name),
    };
    let short = |path: String| {
        if path.chars().count() <= LABEL {
            return path;
        }
        let first: String = path.split_inclusive('/').find(|part| *part != "/").unwrap_or_default().chars().take(LABEL / 3).collect();
        format!("{first}…{}", tail(&path, LABEL - first.chars().count() - 1))
    };
    let shown: Vec<String> = files.iter().map(|file| short(folder(file))).collect();
    let alike = |at: usize| shown.iter().filter(|other| **other == shown[at]).count() > 1;
    let whole = |at: usize| format!("{}/{}", files[at].root_name, folder(&files[at]).trim_end_matches('/'));
    (0..shown.len()).map(|at| if alike(at) { whole(at) } else { shown[at].clone() }).collect()
}

impl AppFrame {
    /// Asks the host what `file`, named by `item` of the session, may be; false when there is no one to ask.
    pub(crate) fn find_file(&mut self, session: &str, item: &str, file: &FileTarget, cx: &mut Context<Self>) -> bool {
        let Some(composer) = self.store.read(cx).pane(session).map(|pane| pane.composer.clone()) else { return false };
        let Some((workspace_id, root_name)) = self.session_place(session, cx) else { return false };
        let ticket = ComposerStore::menu_ticket();
        let (asked, pressed) = (session.to_owned(), file.clone());
        self.finder.waiting = Some(cx.subscribe(&composer, move |this, _, event: &ComposerEvent, cx| {
            let ComposerEvent::Menu { ticket: of, answer } = event else { return };
            if *of != ticket {
                return;
            }
            this.finder.waiting = None;
            this.found(&asked, &pressed, answer.clone(), cx);
        }));
        let (session_id, item_id, name) = (session.to_owned(), item.to_owned(), file.path.clone());
        let read = MenuRead::Named { session_id, workspace_id, root_name, item_id, name };
        composer.update(cx, |composer, cx| composer.read_menu(ticket, read, cx));
        true
    }

    fn found(&mut self, session: &str, pressed: &FileTarget, answer: Result<MenuAnswer, ()>, cx: &mut Context<Self>) {
        let name = tail(&pressed.path, SAID);
        let files = match answer {
            Ok(MenuAnswer::Found(found)) => found.files,
            _ => return self.warn(format!("Could not look for the file {name}"), cx),
        };
        match files.as_slice() {
            [] => self.warn(format!("No file named {name} was found"), cx),
            [only] => self.show_found(session, pressed, only, cx),
            _ => self.offer(session, pressed, files, cx),
        }
    }

    fn show_found(&mut self, session: &str, pressed: &FileTarget, file: &FoundPath, cx: &mut Context<Self>) {
        let target = FileTarget { path: file.path.clone(), ..pressed.clone() };
        self.show_file(session, &target, Some(file.root_name.clone()), cx);
    }

    /// The menu of the files, at the pointer.
    fn offer(&mut self, session: &str, pressed: &FileTarget, files: Vec<FoundPath>, cx: &mut Context<Self>) {
        let window = self.finder.window;
        let labels = labels(&files).into_iter().enumerate();
        let entries: Vec<MenuEntry> = labels.map(|(at, label)| MenuItem::new(at.to_string(), label).into()).collect();
        let (session, pressed, files) = (session.to_owned(), pressed.clone(), Rc::new(files));
        let (frame, menu) = (cx.entity().downgrade(), self.finder.menu.clone());
        let pick = move |id: &SharedString, _: &mut Window, cx: &mut gpui::App| {
            let Some(file) = id.parse::<usize>().ok().and_then(|at| files.get(at)) else { return };
            frame.update(cx, |this, cx| this.show_found(&session, &pressed, file, cx)).ok();
        };
        // The frame is being updated: the window is free after it.
        cx.defer(move |cx| {
            drop(window.update(cx, |_, window, cx| {
                let at = window.mouse_position();
                menu.update(cx, |menu, cx| menu.open(at, entries, pick, window, cx));
            }))
        });
    }

    pub(crate) fn warn(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        #[cfg(test)]
        {
            self.finder.said += 1;
        }
        let (window, text) = (self.finder.window, text.into());
        cx.defer(move |cx| drop(window.update(cx, |_, window, cx| window.push_notification(Notification::warning(text), cx))));
    }
}

#[cfg(test)]
#[path = "file_find_tests.rs"]
mod tests;
