//! The menu of a file named in a transcript (FUG-715). The name is the transcript's, so it is untrusted: nothing is
//! opened, copied or added without a press on a row, and whatever leaves the app waits for the host's word on the file
//! as it is at that press. No path is joined or judged here.

use fugue_module_session::{FileTarget, MenuAsk};
use fugue_store::{CodeCommand, CodeUpdate, ComposerStore, FileAt, FileBody, FileRead, MarksAsk, RpcFailure};
use gpui::{Context, SharedString, Window};
use gpui_component::notification::Notification;
use gpui_component::WindowExt as _;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{copy_text, open_approved, reveal, HostApproval, LocalPath, MenuEntry, MenuItem};

use crate::file_find::in_own_window;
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

const SHOW_IN: &str = if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in Files" };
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
            Self::OpenApp => ("Open with default app", Lucide::ExternalLink),
            Self::Reveal => (SHOW_IN, Lucide::FolderOpen),
            Self::CopyPath => ("Copy path", Lucide::Copy),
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
    let below = Some(read.root_relative_path.as_str()).filter(|path| !path.is_empty())?;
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
}

/// What was handed to the system, which a test cannot do.
#[cfg(test)]
pub(crate) type Handed = (FileDo, std::path::PathBuf);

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
        if !file.path.contains('/') {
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
        let asked = Asked { owner, at, session: session.to_owned(), file, act };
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
        match asked.act {
            Ok(act) => self.answered(&asked, act, result, cx),
            Err(opening) => self.bar_rows(&asked, opening, result, cx),
        }
    }

    /// Takes out of use, in the menu still open, the rows the file cannot have.
    fn bar_rows(&mut self, asked: &Asked, opening: u64, result: &Result<Box<FileRead>, RpcFailure>, cx: &mut Context<Self>) {
        let path = &asked.file.path;
        // A relative name of a message that is not below the session's root may still be found by the search.
        let written = path.starts_with(['/', '~']) || asked.file.item.is_none();
        let (rows, why): (&[FileDo], _) = match result {
            Ok(read) if matches!(read.body, FileBody::Directory) => (&[FileDo::Open, FileDo::OpenApp], FOLDER),
            Ok(read) if !read.may_open => (&[FileDo::OpenApp], CAN_RUN),
            // A whole path can still be copied as it is written.
            Err(failure) if written && failure.code == "workspace.file_not_found" && path.starts_with('/') => {
                (&[FileDo::Open, FileDo::OpenApp, FileDo::Reveal, FileDo::CopyRelative, FileDo::Add], GONE)
            }
            Err(failure) if written && failure.code == "workspace.file_not_found" => (&FileDo::ALL, GONE),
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
        let (name, path) = (asked.file.label(), &asked.file.path);
        let read = match result {
            Ok(read) => read,
            Err(failure) if act == FileDo::CopyPath && failure.code == "workspace.file_not_found" && path.starts_with('/') => {
                return self.copied(path.clone(), cx)
            }
            Err(failure) if failure.code == "workspace.file_not_found" => return self.warn(format!("{name} does not exist."), cx),
            Err(_) => return self.warn(format!("Could not read {name}"), cx),
        };
        let Some(path) = LocalPath::new(&read.resolved_path) else { return self.warn(format!("Could not read {name}"), cx) };
        match act {
            FileDo::Open => {}
            FileDo::OpenApp if matches!(read.body, FileBody::Directory) => self.warn(format!("{name}: {FOLDER}"), cx),
            FileDo::OpenApp if !read.may_open => self.warn(format!("{name}: {CAN_RUN} Use {SHOW_IN}."), cx),
            FileDo::OpenApp => self.hand(act, path, cx),
            FileDo::Reveal => self.hand(act, path, cx),
            FileDo::CopyPath => self.copied(read.resolved_path.clone(), cx),
            FileDo::CopyRelative => match relative(read, &asked.file) {
                Some(path) => self.copied(path, cx),
                None => self.warn(format!("{name} is outside the workspace's folders"), cx),
            },
            FileDo::Add => self.add_to_message(&asked.session, read.resolved_path.clone(), cx),
        }
    }

    fn hand(&mut self, act: FileDo, path: LocalPath, cx: &mut Context<Self>) {
        #[cfg(test)]
        {
            self.finder.handed.push((act, path.as_path().to_owned()));
            let _ = (cx, reveal as fn(&LocalPath, &gpui::App), open_approved as fn(HostApproval, &gpui::App));
        }
        #[cfg(not(test))]
        match act {
            // The host said so for this very read.
            FileDo::OpenApp => open_approved(HostApproval::host_said_open(path), cx),
            _ => reveal(&path, cx),
        }
    }

    fn copied(&mut self, text: String, cx: &mut Context<Self>) {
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
