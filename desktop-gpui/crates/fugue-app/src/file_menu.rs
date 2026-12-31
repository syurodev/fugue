//! The menu of a file named in a transcript (FUG-715). The name is the transcript's, so it is untrusted: nothing is
//! opened, copied or added without a press on a row, and whatever leaves the app waits for the host's word on the file
//! as it is at that press. No path is joined or judged here.

use fugue_module_session::{FileTarget, MenuAsk};
use fugue_store::{CodeCommand, CodeUpdate, ComposerStore, FileAt, FileBody, FileRead, MarksAsk, RpcFailure};
use gpui::{Context, SharedString, Window};
use gpui_component::notification::Notification;
use gpui_component::WindowExt as _;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{copy_text, open_approved, reorders_text, reveal, shown_file_name, HostApproval, LocalPath, MenuEntry, MenuItem};
use ui_kit::{COPY_PATH, OPEN_WITH_DEFAULT, SHOW_IN_FILES};

use crate::file_find::{in_own_window, tail, Place, SAID};
use crate::frame::AppFrame;

/// What a row of the menu does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileDo {
    Open,
    OpenApp,
    Reveal,
    CopyPath,
    CopyRelative,
    Add,
}

const CAN_RUN: &str = "This file can run, so it has no default app.";
const GONE: &str = "This file does not exist.";
const FOLDER: &str = "This is a folder.";

impl FileDo {
    const ALL: [Self; 6] = [Self::Open, Self::OpenApp, Self::Reveal, Self::CopyPath, Self::CopyRelative, Self::Add];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::OpenApp => "open-app",
            Self::Reveal => "reveal",
            Self::CopyPath => "copy-path",
            Self::CopyRelative => "copy-relative",
            Self::Add => "add",
        }
    }

    fn face(self) -> (&'static str, Lucide) {
        match self {
            Self::Open => ("Open", Lucide::File),
            Self::OpenApp => (OPEN_WITH_DEFAULT, Lucide::ExternalLink),
            Self::Reveal => (SHOW_IN_FILES, Lucide::FolderOpen),
            Self::CopyPath => (COPY_PATH, Lucide::Copy),
            Self::CopyRelative => ("Copy relative path", Lucide::ClipboardCopy),
            Self::Add => ("Add to message", Lucide::MessageSquarePlus),
        }
    }
}

fn entries(file: &FileTarget, folder: bool) -> Vec<MenuEntry> {
    let item = |act: FileDo| {
        let (label, icon) = act.face();
        MenuEntry::from(MenuItem::new(act.id(), label).icon(icon))
    };
    // A folder is no file to open.
    let opens: &[FileDo] = if folder { &[FileDo::Reveal] } else { &[FileDo::Open, FileDo::OpenApp, FileDo::Reveal] };
    let mut entries = vec![MenuEntry::Heading(file.label().into())];
    entries.extend(opens.iter().copied().map(item));
    entries.push(MenuEntry::Separator);
    entries.extend([FileDo::CopyPath, FileDo::CopyRelative].into_iter().map(item));
    entries.push(MenuEntry::Separator);
    entries.push(item(FileDo::Add));
    entries
}

/// `path` below its workspace root, with its lines.
fn relative(read: &FileRead, file: &FileTarget) -> Option<String> {
    // Empty under a root is the root itself; with no root the file is outside them all.
    let below = match read.root_relative_path.as_str() {
        "" if read.root_name.is_empty() => return None,
        "" => ".",
        below => below,
    };
    // Where there are several roots, the root itself is its name.
    if below == "." && read.several_roots {
        return Some(FileTarget { path: read.root_name.clone(), ..file.clone() }.label());
    }
    let root = Some(read.root_name.as_str()).filter(|root| read.several_roots && !root.is_empty());
    let path = root.map_or_else(|| below.to_owned(), |root| format!("{root}/{below}"));
    Some(FileTarget { path, ..file.clone() }.label())
}

/// A question to the host about one file: at the opening of the menu, or at a press on a row.
pub(crate) struct Asked {
    pub(crate) owner: u64,
    pub(crate) at: FileAt,
    session: String,
    file: FileTarget,
    /// The row pressed; else the opening of the menu that asks.
    act: Result<FileDo, u64>,
    /// What the user had done, and where the file was pressed: a press answered after they went on does nothing.
    moves: u64,
    place: Place,
}

/// How a file goes to the system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hand {
    /// Opened by its default app, on the host's word.
    Open,
    /// Shown in its folder.
    Show,
}

fn hand_of(act: FileDo) -> Hand {
    match act {
        FileDo::OpenApp => Hand::Open,
        _ => Hand::Show,
    }
}

/// What was handed to the system, which a test cannot do.
#[cfg(test)]
pub(crate) type Handed = (Hand, std::path::PathBuf);

/// Whether `text` may be put on the clipboard: a paste of a line break into a terminal runs what is before it.
fn copyable(text: &str) -> bool {
    !text.chars().any(reorders_text)
}

/// A name as a notice says it.
fn said(name: &str) -> String {
    let end = tail(name, SAID);
    let cut = if end.len() < name.len() { "…" } else { "" };
    format!("{cut}{}", shown_file_name(end))
}

impl AppFrame {
    /// The menu of `file`, where it was asked for.
    pub(crate) fn file_menu(&mut self, session: &str, file: &FileTarget, ask: MenuAsk, cx: &mut Context<Self>) {
        let file = FileTarget { menu: None, ..file.clone() };
        let (menu, frame) = (self.finder.menu.clone(), cx.entity().downgrade());
        let entries = entries(&file, ask.folder);
        let (of_session, of_file) = (session.to_owned(), file.clone());
        let pick = move |id: &SharedString, _: &mut Window, cx: &mut gpui::App| {
            let Some(act) = FileDo::ALL.into_iter().find(|act| act.id() == id.as_ref()) else { return };
            frame.update(cx, |this, cx| this.file_do(&of_session, &of_file, act, cx)).ok();
        };
        let (session, frame, folder, at) = (session.to_owned(), cx.entity().downgrade(), ask.folder, ask.at);
        in_own_window(cx, move |window, cx| {
            let opening = menu.update(cx, |menu, cx| {
                menu.open(at, entries, pick, window, cx);
                menu.opening()
            });
            let Some(opening) = opening.filter(|_| !folder) else { return };
            frame.update(cx, |this, cx| this.look(&session, &file, opening, cx)).ok();
        });
    }

    /// Asks the host what the file of the menu just opened is, to take out of use the rows it cannot have. Only a path
    /// that is read as it is written: a name alone would have to be searched for, and the press does that.
    fn look(&mut self, session: &str, file: &FileTarget, opening: u64, cx: &mut Context<Self>) {
        // A relative name of a message is searched for too: which file it is is not known yet.
        if !file.path.contains('/') || (file.item.is_some() && !file.path.starts_with(['/', '~'])) {
            return;
        }
        self.ask_host(session, file.clone(), None, Err(opening), cx);
    }

    fn ask_host(&mut self, session: &str, file: FileTarget, found: Option<String>, act: Result<FileDo, u64>, cx: &mut Context<Self>) {
        let Some((workspace_id, root)) = self.session_place(session, cx) else { return };
        let root = match file.path.starts_with(['/', '~']) {
            true => String::new(),
            false => found.unwrap_or(root),
        };
        let at = FileAt { workspace_id, root, path: file.path.clone() };
        let owner = ComposerStore::menu_ticket();
        let ask = MarksAsk::default();
        self.store.read(cx).send_code([CodeCommand::Check { owner, at: at.clone(), stamp: String::new(), ask }]);
        let (moves, place) = (self.finder.moves(), self.place(session, cx));
        let asked = Asked { owner, at, session: session.to_owned(), file, act, moves, place };
        // The look of an opening never takes the place of a press that waits.
        match act {
            Ok(_) => self.finder.pressed = Some(asked),
            Err(_) => self.finder.looked = Some(asked),
        }
    }

    /// A row of the menu was pressed.
    pub(crate) fn file_do(&mut self, session: &str, file: &FileTarget, act: FileDo, cx: &mut Context<Self>) {
        if self.gated(cx) {
            return;
        }
        self.finder.pressed = None;
        if act == FileDo::Open {
            return self.open_file(session, file, cx);
        }
        let relative = !file.path.starts_with(['/', '~']);
        match file.item.as_deref().filter(|_| relative) {
            Some(item) if self.find_file(session, item, file, act, cx) => {}
            _ => self.act_on_file(session, file, None, act, cx),
        }
    }

    /// `act` on the file as written, below `found` when the host's search gave a root.
    pub(crate) fn act_on_file(&mut self, session: &str, file: &FileTarget, found: Option<String>, act: FileDo, cx: &mut Context<Self>) {
        match act {
            FileDo::Open => self.show_file(session, file, found, cx),
            _ => self.ask_host(session, file.clone(), found, Ok(act), cx),
        }
    }

    pub(crate) fn file_checked(&mut self, update: &CodeUpdate, cx: &mut Context<Self>) {
        let CodeUpdate::Checked { owner, at, result } = update else { return };
        let of = |held: &Option<Asked>| held.as_ref().is_some_and(|held| held.owner == *owner && held.at == *at);
        let asked = if of(&self.finder.pressed) {
            self.finder.pressed.take()
        } else if of(&self.finder.looked) {
            self.finder.looked.take()
        } else {
            return;
        };
        let Some(asked) = asked else { return };
        if self.gated(cx) {
            return;
        }
        if asked.act.is_ok() && (self.finder.moves() != asked.moves || self.place(&asked.session, cx) != asked.place) {
            return;
        }
        match asked.act {
            Ok(act) => self.answered(&asked, act, result, cx),
            Err(opening) => self.bar_rows(&asked, opening, result, cx),
        }
    }

    /// Takes out of use, in the menu still open, the rows the file cannot have.
    fn bar_rows(&mut self, asked: &Asked, opening: u64, result: &Result<Box<FileRead>, RpcFailure>, cx: &mut Context<Self>) {
        let path = &asked.file.path;
        let (rows, why): (&[FileDo], _) = match result {
            Ok(read) if matches!(read.body, FileBody::Directory) => (&[FileDo::Open, FileDo::OpenApp], FOLDER),
            Ok(read) if !read.may_open => (&[FileDo::OpenApp], CAN_RUN),
            // A whole path can still be copied as it is written.
            Err(failure) if failure.code == "workspace.file_not_found" && path.starts_with('/') => {
                (&[FileDo::Open, FileDo::OpenApp, FileDo::Reveal, FileDo::CopyRelative, FileDo::Add], GONE)
            }
            Err(failure) if failure.code == "workspace.file_not_found" => (&FileDo::ALL, GONE),
            _ => return,
        };
        self.finder.menu.update(cx, |menu, cx| {
            if menu.opening() == Some(opening) {
                for row in rows {
                    menu.bar(row.id(), why, cx);
                }
            }
        });
    }

    fn answered(&mut self, asked: &Asked, act: FileDo, result: &Result<Box<FileRead>, RpcFailure>, cx: &mut Context<Self>) {
        let (name, path) = (said(&asked.file.label()), &asked.file.path);
        let read = match result {
            Ok(read) => read,
            Err(failure) if act == FileDo::CopyPath && failure.code == "workspace.file_not_found" && path.starts_with('/') => {
                return match LocalPath::new(path) {
                    Some(_) => self.copied(path.clone(), &name, cx),
                    None => self.warn(format!("The path of {name} cannot be copied."), cx),
                }
            }
            Err(failure) if failure.code == "workspace.file_not_found" => return self.warn(format!("{name} does not exist."), cx),
            Err(_) => return self.warn(format!("Could not read {name}"), cx),
        };
        let Some(path) = LocalPath::new(&read.resolved_path) else { return self.warn(format!("Could not read {name}"), cx) };
        match act {
            FileDo::Open => {}
            FileDo::OpenApp if matches!(read.body, FileBody::Directory) => self.warn(format!("{name}: {FOLDER}"), cx),
            FileDo::OpenApp if !read.may_open => self.warn(format!("{name}: {CAN_RUN} Use {SHOW_IN_FILES}."), cx),
            FileDo::OpenApp | FileDo::Reveal => self.hand(hand_of(act), path, cx),
            FileDo::CopyPath => self.copied(read.resolved_path.clone(), &name, cx),
            FileDo::CopyRelative => match relative(read, &asked.file) {
                Some(path) => self.copied(path, &name, cx),
                None => self.warn(format!("{name} is outside the workspace's folders"), cx),
            },
            FileDo::Add => self.add_to_message(&asked.session, read.resolved_path.clone(), cx),
        }
    }

    fn hand(&mut self, how: Hand, path: LocalPath, cx: &mut Context<Self>) {
        #[cfg(test)]
        {
            self.finder.handed.push((how, path.as_path().to_owned()));
            let _ = (cx, reveal as fn(&LocalPath, &gpui::App), open_approved as fn(HostApproval, &gpui::App));
        }
        #[cfg(not(test))]
        match how {
            // The host said so for this very read.
            Hand::Open => open_approved(HostApproval::host_said_open(path), cx),
            Hand::Show => reveal(&path, cx),
        }
    }

    fn copied(&mut self, text: String, name: &str, cx: &mut Context<Self>) {
        if !copyable(&text) {
            return self.warn(format!("The path of {name} has control or direction characters, so it is not copied."), cx);
        }
        copy_text(text, cx);
        in_own_window(cx, |window, cx| window.push_notification(Notification::success("Path copied"), cx));
    }

    /// A chip of the file in the composer of its session, when this window shows one.
    fn add_to_message(&mut self, session: &str, path: String, cx: &mut Context<Self>) {
        let Some(composer) = self.session_views.get(session).map(|views| views.composer.clone()) else {
            return self.warn("Open the session to add to its message", cx);
        };
        in_own_window(cx, move |window, cx| composer.update(cx, |c, cx| c.add_path(path, window, cx)));
    }
}
