//! A file name pressed in a transcript (FUG-710): the host says which files it may mean. One opens, several are
//! offered in a menu, none is said in a notice. An answer that comes after the user went on is dropped.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fugue_module_session::FileTarget;
use fugue_store::{
    CodeUpdate, ComposerEvent, ComposerStore, FoundPath, MenuAnswer, MenuRead, SessionStore, SlotId, SlotKind, MAX_MENU_QUERY_BYTES,
};
use gpui::prelude::*;
use gpui::{canvas, AnyElement, App, Context, Entity, MouseDownEvent, Pixels, Point, ScrollEvent, SharedString, Subscription, Window};
use gpui_component::notification::Notification;
use gpui_component::WindowExt as _;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{ContextMenu, MenuEntry, MenuItem};

#[cfg(test)]
use crate::file_menu::Handed;
use crate::file_menu::{Asked, FileDo};
use crate::frame::AppFrame;

/// The characters of a folder a row of the menu has room for, and of a name a notice says.
const LABEL: usize = 26;
pub(crate) const SAID: usize = 120;
/// An answer later than this does not take the keyboard with a menu.
const PROMPT: Duration = Duration::from_secs(1);
/// How long a late answer is kept for the press that asks again.
const KEPT: Duration = Duration::from_secs(30);

/// What the user has done in the window.
#[derive(Default)]
struct Input {
    /// Keys, button presses and turns of the wheel.
    moves: Cell<u64>,
    /// Where the pointer was last pressed.
    pressed: Cell<Point<Pixels>>,
}

impl Input {
    fn moved(&self) {
        self.moves.set(self.moves.get() + 1);
    }
}

/// Where a file was pressed: an answer for another place is dropped.
#[derive(Clone, PartialEq)]
pub(crate) struct Place {
    slot: SlotId,
    kind: Option<SlotKind>,
    shows: Option<String>,
    workspace: Option<String>,
    open: bool,
    /// A lock in between ends the press, also when no frame drew it.
    vault: (String, u64),
}

/// A late answer, for the press that asks for the same name again: the search would be as slow a second time.
pub(crate) struct Kept {
    session: String,
    item: String,
    path: String,
    place: Place,
    /// A turn that started or ended since may have changed the files.
    turns: u64,
    time: Instant,
    files: Vec<FoundPath>,
    more: bool,
}

/// The press an answer is for.
struct Press {
    session: String,
    item: String,
    file: FileTarget,
    /// What the found file is for.
    act: FileDo,
    moves: u64,
    at: Point<Pixels>,
    time: Instant,
    place: Place,
}

/// The window's one search for a pressed name; a later press takes its place.
pub(crate) struct Finder {
    pub(crate) menu: Entity<ContextMenu>,
    /// The ticket of the search and the watch for its answer.
    pub(crate) waiting: Option<(u64, Subscription)>,
    input: Rc<Input>,
    /// The press on a menu row that waits for the host, and the look of the open menu.
    pub(crate) pressed: Option<Asked>,
    pub(crate) looked: Option<Asked>,
    _checks: Subscription,
    #[cfg(test)]
    pub(crate) handed: Vec<Handed>,
    /// Dropped at a lock.
    pub(crate) kept: Option<Kept>,
    _keys: Subscription,
    /// The notices said, for a test to read.
    #[cfg(test)]
    pub(crate) said: Vec<String>,
}

impl Finder {
    /// How much the user has done in the window: an answer for before the last of it is dropped.
    pub(crate) fn moves(&self) -> u64 {
        self.input.moves.get()
    }

    pub(crate) fn new(store: &Entity<SessionStore>, window: &Window, cx: &mut Context<AppFrame>) -> Self {
        let checks = cx.subscribe(store, |this, _, update: &CodeUpdate, cx| this.file_checked(update, cx));
        let input = Rc::<Input>::default();
        // Before anything handles the key, wherever the focus is.
        let (typed, own) = (Rc::clone(&input), window.window_handle());
        let keys = cx.intercept_keystrokes(move |_, window, _| {
            if window.window_handle() == own {
                typed.moved();
            }
        });
        Self {
            menu: cx.new(ContextMenu::new),
            waiting: None,
            input,
            pressed: None,
            looked: None,
            _checks: checks,
            #[cfg(test)]
            handed: Vec::new(),
            kept: None,
            _keys: keys,
            #[cfg(test)]
            said: Vec::new(),
        }
    }

    /// The menu, and what notes that the user went on.
    pub(crate) fn layers(&self) -> [AnyElement; 2] {
        let input = Rc::clone(&self.input);
        let watch = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let seen = Rc::clone(&input);
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, _| {
                    if phase.capture() {
                        seen.moved();
                        seen.pressed.set(event.position);
                    }
                });
                let seen = Rc::clone(&input);
                window.on_mouse_event(move |_: &ScrollEvent, phase, _, _| {
                    if phase.capture() {
                        seen.moved();
                    }
                });
            },
        );
        [self.menu.clone().into_any_element(), watch.absolute().size_0().into_any_element()]
    }
}

/// The last `keep` characters.
pub(crate) fn tail(text: &str, keep: usize) -> &str {
    text.char_indices().rev().nth(keep.saturating_sub(1)).map_or(text, |(at, _)| &text[at..])
}

/// A long text keeps its first folder and its end.
fn cut(text: &str) -> String {
    if text.chars().count() <= LABEL {
        return text.to_owned();
    }
    let first: String = text.split_inclusive('/').find(|part| *part != "/").unwrap_or_default().chars().take(LABEL / 3).collect();
    format!("{first}…{}", tail(text, LABEL - first.chars().count() - 1))
}

/// A long text around the place from which it differs from the one it starts most alike.
fn apart(text: &str, others: &[&str]) -> String {
    let shared = |other: &&str| text.chars().zip(other.chars()).take_while(|(a, b)| a == b).count();
    let from = others.iter().filter(|other| **other != text).map(shared).max().unwrap_or(0).saturating_sub(LABEL / 4);
    let kept: String = text.chars().skip(from).take(LABEL - 2).collect();
    let more = text.chars().count() > from + LABEL - 2;
    format!("{}{kept}{}", if from > 0 { "…" } else { "" }, if more { "…" } else { "" })
}

/// Which of `labels` another one reads the same as.
fn alike(labels: &[String]) -> Vec<bool> {
    labels.iter().map(|label| labels.iter().filter(|other| *other == label).count() > 1).collect()
}

/// What a row of the menu says of each file: its folder, as the name is what was pressed. No two rows read alike.
pub(crate) fn labels(files: &[FoundPath]) -> Vec<String> {
    let folder = |file: &FoundPath| match (file.path.rsplit_once('/'), file.root_name.as_str()) {
        (Some((folder, _)), _) => folder.to_owned(),
        (None, "") => "./".to_owned(),
        (None, root) => format!("{root}/"),
    };
    let whole: Vec<String> = files
        .iter()
        .map(|file| match file.path.rsplit_once('/') {
            Some((folder, _)) if !file.root_name.is_empty() => format!("{}/{folder}", file.root_name),
            _ => folder(file),
        })
        .collect();
    let mut labels: Vec<String> = files.iter().map(|file| cut(&folder(file))).collect();
    let all: Vec<&str> = whole.iter().map(String::as_str).collect();
    for (at, same) in alike(&labels).into_iter().enumerate() {
        if same {
            labels[at] = cut(&whole[at]);
        }
    }
    for (at, same) in alike(&labels).into_iter().enumerate() {
        if same {
            labels[at] = apart(&whole[at], &all);
        }
    }
    for (at, same) in alike(&labels).into_iter().enumerate() {
        if same {
            labels[at] = format!("{}. {}", at + 1, tail(&labels[at], LABEL - 4));
        }
    }
    labels
}

impl AppFrame {
    fn turns(&self, session: &str, cx: &Context<Self>) -> u64 {
        self.store.read(cx).pane(session).map_or(0, |pane| pane.transcript.read(cx).turn_changes())
    }

    /// The files of an answer that came too late for a menu, when `press` asks for them again.
    fn kept(&self, press: &Press, cx: &Context<Self>) -> Option<(Vec<FoundPath>, bool)> {
        let kept = self.finder.kept.as_ref()?;
        let same = kept.session == press.session && kept.item == press.item && kept.path == press.file.path;
        let fresh = press.time.saturating_duration_since(kept.time) < KEPT;
        let unchanged = kept.place == press.place && kept.turns == self.turns(&press.session, cx);
        (same && fresh && unchanged).then(|| (kept.files.clone(), kept.more))
    }

    pub(crate) fn place(&self, session: &str, cx: &Context<Self>) -> Place {
        let slot = self.grid.active();
        Place {
            slot,
            kind: self.grid.slots().iter().find(|held| held.id == slot).map(|held| held.kind),
            shows: self.grid.session_in(slot).map(str::to_owned),
            workspace: self.session_place(session, cx).map(|(workspace, _)| workspace),
            open: self.store.read(cx).pane(session).is_some(),
            vault: self.store.read(cx).vault().read(cx).state().epoch(),
        }
    }

    /// Asks the host what `file`, named by `item` of the session, may be; false when there is no one to ask.
    pub(crate) fn find_file(&mut self, session: &str, item: &str, file: &FileTarget, act: FileDo, cx: &mut Context<Self>) -> bool {
        let Some(composer) = self.store.read(cx).pane(session).map(|pane| pane.composer.clone()) else { return false };
        // Before the session's facts are read an answer would reach no one: the path opens as written.
        if composer.read(cx).menu_context().is_none() {
            return false;
        }
        let Some((workspace_id, root_name)) = self.session_place(session, cx) else { return false };
        if file.path.len() > MAX_MENU_QUERY_BYTES {
            self.warn(format!("The file name is too long to look for: …{}", tail(&file.path, SAID)), cx);
            return true;
        }
        let ticket = ComposerStore::menu_ticket();
        let press = Press {
            session: session.to_owned(),
            item: item.to_owned(),
            file: file.clone(),
            act,
            moves: self.finder.input.moves.get(),
            at: self.finder.input.pressed.get(),
            time: cx.background_executor().now(),
            place: self.place(session, cx),
        };
        if let Some((files, more)) = self.kept(&press, cx) {
            self.offer(&press, files, more, cx);
            return true;
        }
        let watch = cx.subscribe(&composer, move |this, _, event: &ComposerEvent, cx| {
            let ComposerEvent::Menu { ticket: of, answer } = event else { return };
            if *of != ticket {
                return;
            }
            this.finder.waiting = None;
            this.found(&press, answer.clone(), cx);
        });
        self.finder.waiting = Some((ticket, watch));
        let (session_id, item_id, name) = (session.to_owned(), item.to_owned(), file.path.clone());
        let asker = self.finder.menu.entity_id().as_u64();
        let read = MenuRead::Named { asker, session_id, workspace_id, root_name, item_id, name };
        composer.update(cx, |composer, cx| composer.read_menu(ticket, read, cx));
        true
    }

    fn found(&mut self, press: &Press, answer: Result<MenuAnswer, ()>, cx: &mut Context<Self>) {
        // Nothing is said over the lock screen, and nothing to a user who went on to something else.
        if self.gated(cx) || self.finder.input.moves.get() != press.moves || self.place(&press.session, cx) != press.place {
            return;
        }
        let name = tail(&press.file.path, SAID);
        let found = match answer {
            Ok(MenuAnswer::Found(found)) => found,
            _ => return self.warn(format!("Could not look for the file {name}"), cx),
        };
        let late = cx.background_executor().now().saturating_duration_since(press.time) > PROMPT;
        match found.files.as_slice() {
            [] if found.unfinished => self.warn(format!("Could not finish looking for {name}"), cx),
            [] => self.warn(format!("No file named {name} was found"), cx),
            [only] if !found.confirm && !found.truncated => self.show_found(&press.session, &press.file, only, press.act, cx),
            // A menu takes the keyboard: not from a user who has waited and may be about to type.
            _ if late => {
                self.finder.kept = Some(Kept {
                    session: press.session.clone(),
                    item: press.item.clone(),
                    path: press.file.path.clone(),
                    place: press.place.clone(),
                    turns: self.turns(&press.session, cx),
                    time: cx.background_executor().now(),
                    files: found.files.clone(),
                    more: found.truncated,
                });
                self.warn(format!("Press {name} again to choose its file"), cx);
            }
            _ => self.offer(press, found.files, found.truncated, cx),
        }
    }

    fn show_found(&mut self, session: &str, pressed: &FileTarget, file: &FoundPath, act: FileDo, cx: &mut Context<Self>) {
        let target = FileTarget { path: file.path.clone(), ..pressed.clone() };
        self.act_on_file(session, &target, Some(file.root_name.clone()), act, cx);
    }

    /// The menu of the files, where the name was pressed.
    fn offer(&mut self, press: &Press, files: Vec<FoundPath>, more: bool, cx: &mut Context<Self>) {
        let at = press.at;
        let labels = labels(&files).into_iter().enumerate();
        let row = |(at, label): (usize, String)| MenuItem::new(at.to_string(), label).icon(Lucide::File).into();
        let mut entries: Vec<MenuEntry> = labels.map(row).collect();
        if more {
            entries.push(MenuItem::new("more", "More files match").disabled("Not all are shown").into());
        }
        let (session, pressed, files, act) = (press.session.clone(), press.file.clone(), Rc::new(files), press.act);
        let (frame, menu) = (cx.entity().downgrade(), self.finder.menu.clone());
        let pick = move |id: &SharedString, _: &mut Window, cx: &mut App| {
            let Some(file) = id.parse::<usize>().ok().and_then(|at| files.get(at)) else { return };
            frame.update(cx, |this, cx| this.show_found(&session, &pressed, file, act, cx)).ok();
        };
        in_own_window(cx, move |window, cx| menu.update(cx, |menu, cx| menu.open(at, entries, pick, window, cx)));
    }

    pub(crate) fn warn(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        #[cfg(test)]
        self.finder.said.push(text.to_string());
        in_own_window(cx, move |window, cx| window.push_notification(Notification::warning(text), cx));
    }
}

/// Runs `then` in the frame's own window, in front or not, once the frame's update is over: whichever window is in use
/// when the host answers, a menu or a notice goes there.
pub(crate) fn in_own_window(cx: &mut Context<AppFrame>, then: impl FnOnce(&mut Window, &mut App) + 'static) {
    let frame = cx.entity_id();
    cx.defer(move |cx| {
        let _ = cx.with_window(frame, then);
    });
}

#[cfg(test)]
#[path = "file_find_tests.rs"]
mod tests;
