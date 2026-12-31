//! The state of one composer view's caret menu (FUG-579): which word it is for, what was asked, what is shown, the
//! highlighted row and what a key does. No GPUI and no call: each transition returns the reads to send. Rows, order,
//! groups and disabled reasons of the slash menu are the host's; a request is named by a ticket and only the answer to the
//! last one is taken, so a late answer is never shown for a newer query.
//!
//! While the answer for the current word is not here, the rows of the word before stay drawn (so the menu does not blink)
//! but nothing in them can be picked and Enter is held.

use fugue_hostlink::{CommandQuery, MenuAnswer, MenuRead, VendorKind, MAX_MENU_QUERY_BYTES};

use crate::command_rows::{browse_view, command_view, message_view, search_view};
pub use crate::command_rows::{Item, MenuView, Pick, Section};
use crate::command_text::{folder_edit, split_mention, word_at, word_edit, Edit, MenuKind, Word};

/// What the composer's target lets the menus ask about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuContext {
    /// The open session; `None` for a new session's draft.
    pub session_id: Option<String>,
    pub vendor: Option<VendorKind>,
    pub workspace_id: String,
    /// The folder files are searched in; empty for none, then `@` opens nothing.
    pub root_name: String,
}

/// A key the menu may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKey {
    Up,
    Down,
    Home,
    End,
    Enter,
    Tab,
    Escape,
}

/// What the composer does with a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// The field does what it always does.
    Pass,
    /// Nothing happens: the key must neither act on an old row nor send half a command.
    Swallow,
    Move,
    Pick,
    Dismiss,
}

struct Asked {
    ticket: u64,
    read: MenuRead,
}

type Listing = Result<Vec<fugue_hostlink::DirItem>, ()>;

#[derive(Default)]
pub struct MenuState {
    word: Option<Word>,
    text: String,
    context: MenuContext,
    /// Escape closed the menu for this word start and text.
    dismissed: Option<(usize, String)>,
    /// What is drawn; kept after closing for the closing motion.
    view: Option<MenuView>,
    /// `view` belongs to the current opening.
    opened: bool,
    /// `view` answers the current word.
    fresh: bool,
    cursor: Option<usize>,
    asked: Option<Asked>,
    /// The folder listings of this opening, by path.
    listings: Vec<(String, Listing)>,
    asked_root: Option<u64>,
    found: Option<Result<fugue_hostlink::Found, ()>>,
}

impl MenuState {
    /// The input's text or caret moved. `caret` is `None` while text is selected. Returns the reads to send, each under a
    /// ticket from `ticket`. The caller does not call this while the input method composes.
    pub fn update(
        &mut self,
        text: &str,
        caret: Option<usize>,
        context: Option<MenuContext>,
        ticket: &mut dyn FnMut() -> u64,
    ) -> Vec<(u64, MenuRead)> {
        let word = caret.and_then(|caret| word_at(text, caret)).filter(|w| w.query.len() <= MAX_MENU_QUERY_BYTES);
        let (Some(word), Some(context)) = (word, context) else {
            self.close();
            return Vec::new();
        };
        if word.kind == MenuKind::Mention && (context.workspace_id.is_empty() || context.root_name.is_empty()) {
            self.close();
            return Vec::new();
        }
        if self.word.as_ref() == Some(&word) && self.text == text && self.context == context {
            return Vec::new();
        }
        if self.dismissed.as_ref().is_some_and(|(start, seen)| *start != word.start || seen != text) {
            self.dismissed = None;
        }
        let previous = self.word.replace(word.clone());
        let same_menu = previous.as_ref().is_some_and(|p| p.kind == word.kind && p.start == word.start) && self.context == context;
        let same_query = same_menu && previous.as_ref().is_some_and(|p| p.query == word.query);
        self.text = text.to_owned();
        self.context = context;
        if same_query {
            return Vec::new();
        }
        if !same_menu {
            self.listings.clear();
            self.asked_root = None;
            self.opened = false;
        }
        self.fresh = false;
        self.asked = None;
        self.found = None;
        // A listing that failed is asked again for the new query.
        self.listings.retain(|(_, listing)| listing.is_ok());
        match word.kind {
            MenuKind::Slash => self.ask_commands(&word, ticket),
            MenuKind::Mention => self.ask_mention(&word, ticket),
        }
    }

    fn ask(&mut self, read: MenuRead, ticket: &mut dyn FnMut() -> u64) -> (u64, MenuRead) {
        let ticket = ticket();
        self.asked = Some(Asked { ticket, read: read.clone() });
        (ticket, read)
    }

    fn command_read(&self, word: &Word) -> MenuRead {
        let c = &self.context;
        let draft = c.session_id.is_none();
        MenuRead::Commands(CommandQuery {
            session_id: c.session_id.clone().unwrap_or_default(),
            vendor: c.vendor.filter(|_| draft),
            workspace_id: if draft { c.workspace_id.clone() } else { String::new() },
            root_name: if draft { c.root_name.clone() } else { String::new() },
            query: word.query.clone(),
            mid_prompt: word.start > 0,
        })
    }

    fn ask_commands(&mut self, word: &Word, ticket: &mut dyn FnMut() -> u64) -> Vec<(u64, MenuRead)> {
        let read = self.command_read(word);
        vec![self.ask(read, ticket)]
    }

    fn dir_read(&self, path: &str) -> MenuRead {
        let c = &self.context;
        MenuRead::Dir { workspace_id: c.workspace_id.clone(), root_name: c.root_name.clone(), path: path.to_owned() }
    }

    fn listing(&self, path: &str) -> Option<&Listing> {
        self.listings.iter().find(|(p, _)| p == path).map(|(_, l)| l)
    }

    /// An empty needle, or one after `dir/`, browses that folder; a bare needle searches the whole folder.
    fn ask_mention(&mut self, word: &Word, ticket: &mut dyn FnMut() -> u64) -> Vec<(u64, MenuRead)> {
        let (dir, needle) = split_mention(&word.query);
        let mut reads = Vec::new();
        if needle.is_empty() || !dir.is_empty() {
            if self.listing(dir).is_none() {
                let read = self.dir_read(dir);
                reads.push(self.ask(read, ticket));
            }
        } else {
            let read = MenuRead::Find { workspace_id: self.context.workspace_id.clone(), query: needle.to_owned() };
            reads.push(self.ask(read, ticket));
            if self.listing("").is_none() && self.asked_root.is_none() {
                let ticket = ticket();
                self.asked_root = Some(ticket);
                reads.push((ticket, self.dir_read("")));
            }
        }
        self.build_mention();
        if !self.opened {
            self.show(message_view(MenuKind::Mention, dir, "Loading…"));
            self.fresh = false;
        }
        reads
    }

    /// Draws the mention view when everything it needs has answered.
    fn build_mention(&mut self) {
        let Some(word) = self.word.clone() else { return };
        let (dir, needle) = split_mention(&word.query);
        let view = if needle.is_empty() || !dir.is_empty() {
            self.listing(dir).map(|listing| browse_view(dir, needle, listing.as_deref().ok()))
        } else {
            match (&self.found, self.listing("")) {
                (Some(found), Some(root)) => Some(search_view(needle, &self.context.root_name, found.as_ref().ok(), root.as_deref().ok())),
                _ => None,
            }
        };
        if let Some(view) = view {
            self.show(view);
        }
    }

    fn show(&mut self, view: MenuView) {
        let kept = self.fresh.then(|| self.cursor_key()).flatten();
        let at = kept.and_then(|key| view.items().position(|item| item.key == key && !item.disabled));
        self.cursor = at.or_else(|| view.items().position(|item| !item.disabled));
        self.view = Some(view);
        self.opened = true;
        self.fresh = true;
    }

    /// A read answered. Anything but the last read asked is dropped. True when what is shown may have changed.
    pub fn answer(&mut self, ticket: u64, result: Result<MenuAnswer, ()>) -> bool {
        if self.asked_root == Some(ticket) {
            self.asked_root = None;
            let listing = result.and_then(|answer| match answer {
                MenuAnswer::Dir(items) => Ok(items),
                _ => Err(()),
            });
            self.listings.push((String::new(), listing));
            if !self.fresh {
                self.build_mention();
            }
            return true;
        }
        if self.asked.as_ref().is_none_or(|a| a.ticket != ticket) {
            return false;
        }
        let Some(asked) = self.asked.take() else { return false };
        match (asked.read, result) {
            (MenuRead::Commands(_), Ok(MenuAnswer::Commands(menu))) if menu.show => self.show(command_view(menu)),
            // A refresh (the shown rows still answer the word) that failed leaves them as they are.
            (MenuRead::Commands(_), Err(())) if self.fresh => return false,
            // Nothing to draw, or the read failed: the menu closes and the keys are the field's again.
            (MenuRead::Commands(_), _) => {
                self.view = None;
                self.opened = false;
                self.fresh = true;
                self.cursor = None;
            }
            (MenuRead::Dir { path, .. }, result) => {
                let listing = result.and_then(|answer| match answer {
                    MenuAnswer::Dir(items) => Ok(items),
                    _ => Err(()),
                });
                self.listings.retain(|(p, _)| *p != path);
                self.listings.push((path, listing));
                self.build_mention();
            }
            (MenuRead::Find { .. }, result) => {
                self.found = Some(result.and_then(|answer| match answer {
                    MenuAnswer::Found(found) => Ok(found),
                    _ => Err(()),
                }));
                self.build_mention();
            }
            // The caret menus never ask it.
            (MenuRead::Named { .. }, _) => return false,
        }
        true
    }

    /// The host says a session's command list may have moved: the open slash menu is read again. What is shown stays usable
    /// until the answer replaces it.
    pub fn refresh(&mut self, ticket: &mut dyn FnMut() -> u64) -> Option<(u64, MenuRead)> {
        let word = self.word.clone().filter(|w| w.kind == MenuKind::Slash)?;
        if !self.fresh || self.dismissed.is_some() || self.asked.is_some() {
            return None;
        }
        let read = self.command_read(&word);
        Some(self.ask(read, ticket))
    }

    fn close(&mut self) {
        self.word = None;
        self.text.clear();
        self.dismissed = None;
        self.asked = None;
        self.asked_root = None;
        self.found = None;
        self.listings.clear();
        self.opened = false;
        self.fresh = false;
    }

    /// Escape, a press outside or another panel: closed until the text or the caret word changes.
    pub fn dismiss(&mut self) {
        if let Some(word) = &self.word {
            self.dismissed = Some((word.start, self.text.clone()));
        }
    }

    /// The word the menu stands at.
    pub fn word(&self) -> Option<&Word> {
        self.word.as_ref()
    }

    /// What to draw, also while the menu closes.
    pub fn view(&self) -> Option<&MenuView> {
        self.view.as_ref()
    }

    pub fn is_open(&self) -> bool {
        self.word.is_some() && self.dismissed.is_none() && self.opened
    }

    pub fn cursor(&self) -> Option<usize> {
        self.cursor
    }

    fn cursor_key(&self) -> Option<String> {
        let at = self.cursor?;
        self.view.as_ref()?.items().nth(at).map(|item| item.key.clone())
    }

    /// What a key does now.
    pub fn decide(&self, key: MenuKey) -> Decision {
        if self.word.is_none() || self.dismissed.is_some() {
            return Decision::Pass;
        }
        if !self.fresh {
            return match key {
                MenuKey::Escape => Decision::Dismiss,
                MenuKey::Enter | MenuKey::Tab => Decision::Swallow,
                _ => Decision::Pass,
            };
        }
        let Some(view) = self.view.as_ref().filter(|_| self.opened) else { return Decision::Pass };
        if key == MenuKey::Escape {
            return Decision::Dismiss;
        }
        // Only a line of words: every other key is the field's.
        if view.items().next().is_none() {
            return Decision::Pass;
        }
        match (key, self.cursor) {
            (MenuKey::Enter | MenuKey::Tab, Some(_)) => Decision::Pick,
            (MenuKey::Enter, None) => Decision::Swallow,
            (MenuKey::Up | MenuKey::Down | MenuKey::Home | MenuKey::End, Some(_)) => Decision::Move,
            _ => Decision::Pass,
        }
    }

    /// Moves over the rows that can be picked; the arrows wrap.
    pub fn move_cursor(&mut self, key: MenuKey) {
        let Some(view) = &self.view else { return };
        let enabled: Vec<usize> = view.items().enumerate().filter(|(_, i)| !i.disabled).map(|(at, _)| at).collect();
        let Some(last) = enabled.len().checked_sub(1) else { return };
        let at = self.cursor.and_then(|c| enabled.iter().position(|e| *e == c)).unwrap_or(0);
        let next = match key {
            MenuKey::Up => at.checked_sub(1).unwrap_or(last),
            MenuKey::Down => (at + 1) % enabled.len(),
            MenuKey::Home => 0,
            MenuKey::End => last,
            _ => at,
        };
        self.cursor = Some(enabled[next]);
    }

    /// The pointer stands on a row.
    pub fn hover(&mut self, at: usize) -> bool {
        let usable = self.view.as_ref().and_then(|v| v.items().nth(at)).is_some_and(|i| !i.disabled);
        let moved = usable && self.cursor != Some(at);
        if moved {
            self.cursor = Some(at);
        }
        moved
    }

    /// The edit a pick of row `at` makes; `None` for a row of an old answer, a disabled one or a closed menu.
    pub fn pick(&self, at: usize) -> Option<Edit> {
        if !self.fresh || !self.is_open() {
            return None;
        }
        let word = self.word.as_ref()?;
        let item = self.view.as_ref()?.items().nth(at).filter(|i| !i.disabled)?;
        Some(match &item.pick {
            Pick::Command(name) => word_edit(&self.text, word, &format!("/{name}")),
            Pick::File(path) => word_edit(&self.text, word, &format!("@{path}")),
            Pick::Folder(path) => folder_edit(word, path),
        })
    }
}

#[cfg(test)]
#[path = "command_menu_tests.rs"]
mod tests;
