//! The body: the path line over the file in view, or the one sentence that says why nothing is shown.

use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use fugue_docview::CodeCopy;
use fugue_store::{FileBody, FileRead};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Entity, FontWeight, IntoElement, SharedString, WeakEntity, Window};
use gpui_component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    copy_text, fade_in, fade_time, fold, icon_button, labeled_icon_button, px, reveal, scale, small_text_width, waiting_rows, watch_width,
    ButtonKind, ControlSize, EmptyState, LocalPath, SegmentedTabs, TabItem, Tokens, TEXT_SM,
};

use crate::changes_bar::{bar_text, changes_bar};
use crate::slot::{CodeAction, CodeSlot, TabKey};
use crate::words;

const PATH_LINE_H: f32 = 44.0;
/// The bar that says why a link or an open led nowhere.
const NOTICE_H: f32 = 28.0;

fn sentence(text: &'static str) -> AnyElement {
    div().size_full().flex().items_center().justify_center().child(EmptyState::new(Lucide::FileCode, text)).into_any_element()
}

/// Tells the slot how wide it was laid out.
fn keep_width(slot: Entity<CodeSlot>) -> impl IntoElement {
    watch_width(move |width, cx| {
        let width = width.as_f32() / scale();
        let changed = (slot.read(cx).width - width).abs() > 0.5;
        if changed {
            slot.update(cx, |slot, cx| {
                slot.width = width;
                cx.notify();
            });
        }
        changed
    })
}

fn text_width(text: &str, window: &Window, cx: &App) -> f32 {
    small_text_width(text, FontWeight::NORMAL, window, cx)
}

/// The longest cut of `path` that fits `room`. Halved to its answer: a long path is measured a dozen times, not once
/// for each character.
fn fit_path(path: &str, room: f32, window: &Window, cx: &App) -> String {
    let (mut least, mut most) = (4, path.chars().count());
    if most <= least || text_width(path, window, cx) <= room {
        return path.to_owned();
    }
    while least < most {
        let middle = (least + most).div_ceil(2);
        if text_width(&words::cut_path(path, middle), window, cx) <= room {
            least = middle;
        } else {
            most = middle - 1;
        }
    }
    words::cut_path(path, least)
}

/// What may be done with the file in view.
#[derive(Clone)]
enum FileAction {
    Copy(SharedString),
    Open(WeakEntity<CodeSlot>),
    Reveal(LocalPath),
}

impl FileAction {
    fn face(&self) -> (&'static str, Lucide, &'static str) {
        match self {
            Self::Copy(_) => ("code-copy-path", Lucide::Copy, ui_kit::COPY_PATH),
            Self::Open(_) => ("code-open", Lucide::ExternalLink, ui_kit::OPEN_WITH_DEFAULT),
            Self::Reveal(_) => ("code-reveal", Lucide::FolderOpen, ui_kit::SHOW_IN_FILES),
        }
    }

    fn run(&self, cx: &mut App) {
        match self {
            Self::Copy(path) => copy_text(path.to_string(), cx),
            // The host is asked again: the file may have changed since it was read.
            Self::Open(slot) => {
                slot.update(cx, |slot, cx| slot.open_file(cx)).ok();
            }
            Self::Reveal(local) => reveal(local, cx),
        }
    }
}

/// "Open" only when the host said so for this read.
fn file_actions(path: &SharedString, read: Option<&FileRead>, slot: WeakEntity<CodeSlot>) -> Vec<FileAction> {
    let mut actions = Vec::new();
    if !path.is_empty() {
        actions.push(FileAction::Copy(path.clone()));
    }
    if let Some((local, read)) = read.and_then(|read| Some((LocalPath::new(&read.resolved_path)?, read))) {
        if read.may_open {
            actions.push(FileAction::Open(slot));
        }
        actions.push(FileAction::Reveal(local));
    }
    actions
}

fn file_buttons(actions: Vec<FileAction>, cx: &App) -> Vec<AnyElement> {
    let button = |action: FileAction| {
        let (id, icon, label) = action.face();
        icon_button(id, ButtonKind::Ghost, icon, label, ControlSize::Compact, cx, move |_, _, cx| action.run(cx)).into_any_element()
    };
    actions.into_iter().map(button).collect()
}

fn actions_menu(actions: Vec<FileAction>, cx: &App) -> impl IntoElement {
    let button = icon_button("code-actions", ButtonKind::Ghost, Lucide::Ellipsis, "File actions", ControlSize::Compact, cx, |_, _, _| {});
    button.dropdown_menu(move |menu, _, _| {
        actions.iter().fold(menu, |menu, action| {
            let (_, icon, label) = action.face();
            let action = action.clone();
            menu.item(PopupMenuItem::new(label).icon(icon).on_click(move |_, _, cx| action.run(cx)))
        })
    })
}

/// The block keys of one piece of a document: never a transcript item's id, and another for each file and piece.
fn owner(key: &TabKey, piece: usize) -> SharedString {
    SharedString::from(format!("code-doc:{}:{}:{}:{piece}", key.0, key.1, key.2))
}

fn code_copy(key: &TabKey, piece: usize, copied: Arc<Mutex<Option<String>>>, slot: WeakEntity<CodeSlot>) -> CodeCopy {
    CodeCopy {
        copied: Arc::new(move |block, _: &App| copied.lock().unwrap_or_else(PoisonError::into_inner).as_deref() == Some(block)),
        copy: Arc::new(move |block, code, cx: &mut App| {
            copy_text(code, cx);
            slot.update(cx, |slot, cx| slot.was_copied(block, cx)).ok();
        }),
        group: owner(key, piece),
        hold: Arc::new(|_| {}),
        owner: owner(key, piece),
        copied_label: SharedString::default(),
    }
}

impl CodeSlot {
    fn workspace_name(&self, cx: &App) -> String {
        let shown = self.code.shown();
        let workspaces = self.store.read(cx).tree().workspaces();
        workspaces.iter().find(|ws| Some(ws.id.as_str()) == shown).map(|ws| words::plain(&ws.name)).unwrap_or_default()
    }

    /// The name the workspace button shows.
    fn button_name(&self, cx: &App) -> String {
        let name = self.workspace_name(cx);
        if name.is_empty() {
            "Choose a workspace".to_owned()
        } else {
            name
        }
    }

    fn workspace_button(&self, icon_only: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.button_name(cx);
        let workspaces: Vec<(String, String)> =
            self.store.read(cx).tree().workspaces().iter().map(|ws| (ws.id.clone(), words::plain(&ws.name))).collect();
        let shown = self.code.shown().map(str::to_owned);
        let slot = cx.entity();
        let button = if icon_only {
            // Its name is what a reader hears and the tooltip says.
            icon_button("code-workspace", ButtonKind::Ghost, Lucide::ChevronsUpDown, name, ControlSize::Compact, cx, |_, _, _| {})
        } else {
            labeled_icon_button("code-workspace", name, ButtonKind::Ghost, Lucide::ChevronsUpDown, ControlSize::Compact, cx)
        };
        button.dropdown_menu(move |menu, _, _| {
            workspaces.iter().fold(menu, |menu, (id, name)| {
                let (slot, id) = (slot.clone(), id.clone());
                let item = PopupMenuItem::new(name.clone()).checked(shown.as_deref() == Some(id.as_str()));
                menu.item(item.on_click(move |_, _, cx| slot.update(cx, |_, cx| cx.emit(CodeAction::Workspace(id.clone())))))
            })
        })
    }

    fn path_line(&self, read: Option<&FileRead>, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (subtle, border) = (t.fg_subtle, t.border_subtle);
        let tab = self.code.active().map(|(_, tab)| tab);
        // The resolved file, so that a link with another label is seen for what it is.
        let path = SharedString::from(words::full_path(read, tab).to_owned());
        let shown = words::plain(&words::shown_path(read, tab, &std::env::var("HOME").unwrap_or_default()));
        let switch = read.zip(tab).filter(|(read, _)| words::is_document(&read.language)).map(|(_, tab)| tab.source);
        let files = file_actions(&path, read, cx.weak_entity());
        let name_w = text_width(&self.button_name(cx), window, cx);
        let changes = self.reads.marks().and_then(bar_text);
        let changes_w = changes.map_or(0.0, |(text, beside)| text_width(&text, window, cx) + beside);
        let (folded, icon_only, room) = words::fold(self.width, name_w, switch.is_some(), files.len(), changes_w);
        let mut actions = h_flex().flex_shrink_0().items_center().gap(px(2.0));
        let slot = cx.weak_entity();
        let step = move |step, window: &mut Window, cx: &mut gpui::App| {
            slot.update(cx, |slot, cx| slot.step_change(step, window, cx)).ok();
        };
        actions = actions.children(self.reads.marks().and_then(|marks| changes_bar(marks, cx, step)));
        if let Some(source) = switch {
            let slot = cx.entity();
            let unreadable = self.unreadable();
            let (long, why) = (unreadable.is_some(), unreadable.unwrap_or("Reading"));
            let mut reading = TabItem::new(false, "code-reading", "Reading").icon(Lucide::BookOpen).icon_only().tooltip(why);
            reading.disabled = long;
            let items = [reading, TabItem::new(true, "code-source", "Source").icon(Lucide::Code).icon_only().tooltip("Source")];
            let source = source || long;
            actions = actions.child(SegmentedTabs::new("code-view", items, source, move |source, _, cx| {
                let source = *source;
                slot.update(cx, |_, cx| cx.emit(CodeAction::Source(source)));
            }));
        }
        actions = if folded { actions.child(actions_menu(files, cx)) } else { actions.children(file_buttons(files, cx)) };
        let shown = if self.width > 0.0 { fit_path(&shown, room, window, cx) } else { shown };
        let full = SharedString::from(words::plain(&path));
        let label = div().id("code-path").whitespace_nowrap().text_size(px(TEXT_SM)).text_color(subtle).child(SharedString::from(shown));
        let label = label.when(!full.is_empty(), |el| el.tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx)));
        h_flex()
            .flex_shrink_0()
            // One height for every state, with the switch or without, so that nothing below it jumps.
            .h(px(PATH_LINE_H))
            .px_2()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(self.workspace_button(icon_only, cx))
            .child(div().flex_1().min_w_0().flex().overflow_hidden().child(label))
            .child(actions)
    }

    fn file(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(code) = self.reads.failure().filter(|_| self.reads.shown().is_none()) {
            return sentence(words::failure_sentence(code));
        }
        let Some(read) = self.reads.shown() else {
            return waiting_rows("code-waiting", "Reading the file", cx).into_any_element();
        };
        if let Some(text) = words::body_sentence(&read.body) {
            return sentence(text);
        }
        if !matches!(read.body, FileBody::Text { .. }) {
            return sentence("This file cannot be read.");
        }
        if self.reading() {
            let slot = cx.weak_entity();
            let follow: fugue_docview::Follow = Arc::new(move |url, cx| {
                slot.update(cx, |slot, cx| slot.follow(url, cx)).ok();
            });
            let (copied, slot, focus) = (self.copied.clone(), cx.weak_entity(), self.focus.clone());
            let Some(key) = self.active_key() else { return sentence("This file cannot be read.") };
            let copy_key = key.clone();
            let copy = Rc::new(move |piece| code_copy(&copy_key, piece, copied.clone(), slot.clone()));
            self.seek(&key, cx);
            let marks = self.page_marks(window, cx);
            let Some(page) = self.readings.get_mut(&key) else { return sentence("This file cannot be read.") };
            return page.page(&key, copy, follow, marks, &focus, cx);
        }
        let name = self.code.active().map(|(_, tab)| words::plain(&tab.path)).unwrap_or_default();
        let marks = self.code_marks(window, cx);
        match &self.editor {
            Some(shown) => {
                let layer = marks.map(|marks| shown.text.marks_layer(marks));
                div().relative().size_full().child(shown.text.view(name)).children(layer).into_any_element()
            }
            None => waiting_rows("code-waiting", "Reading the file", cx).into_any_element(),
        }
    }

    /// Why the last link or open led nowhere. The bar unfolds and folds away, so the file under it glides.
    fn notice_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(why) = &self.notice {
            self.said = SharedString::from(words::plain(why));
        }
        let shown = self.notice.is_some();
        let u = self.notice_fold.value(if shown { 1.0 } else { 0.0 }, window, cx);
        if u <= 0.0 && !shown {
            return None;
        }
        let t = Tokens::of(cx);
        let said = self.said.clone();
        let bar = div().id("code-notice").h(px(NOTICE_H)).px_3().flex().items_center().border_b_1().border_color(t.border_subtle);
        let bar = bar.text_size(px(TEXT_SM)).text_color(t.fg_muted).child(div().truncate().child(said.clone()));
        let bar = bar.tooltip(move |window, cx| Tooltip::new(said.clone()).build(window, cx));
        Some(div().flex_shrink_0().child(fold(bar, u, &self.notice_h, cx)).into_any_element())
    }
}

impl Render for CodeSlot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh(window, cx);
        let root = v_flex().relative().size_full().min_h_0().track_focus(&self.focus).child(self.menu.clone());
        if self.code.active().is_none() {
            let workspace = self.workspace_name(cx);
            let nothing = if workspace.is_empty() { "No file is open".to_owned() } else { format!("No file of {workspace} is open") };
            let empty = v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(EmptyState::new(Lucide::FileCode, nothing).description("Click a file named in a session to read it here."))
                // With no workspace at all there is nothing to choose.
                .children((!self.store.read(cx).tree().workspaces().is_empty()).then(|| self.workspace_button(false, cx)));
            return root.child(fade_in(empty, "code-empty", fade_time(cx), |t| t)).into_any_element();
        }
        // Its text is shared, so a clone copies none of it.
        let read = self.reads.shown().cloned();
        let line = self.path_line(read.as_ref(), window, cx).into_any_element();
        let notice = self.notice_bar(window, cx);
        let file = self.file(window, cx);
        // Another file, or the other view of this one, fades in where the last stood. No slide.
        let which = self
            .active_key()
            .zip(self.code.active())
            .map(|(key, (_, tab))| format!("code-view:{}:{}:{}:{}", key.0, key.1, key.2, tab.source));
        // The room round the file keeps the editor's own square marks out of the slot's round corners.
        // A document keeps the left one inside its pieces (`reading`).
        let left = if self.reading() { 0.0 } else { 4.0 };
        let room = div().size_full().pl(px(left)).pr(px(4.0)).pb(px(4.0)).child(file);
        let file = fade_in(room, SharedString::from(which.unwrap_or_default()), fade_time(cx), |t| t);
        let page = root.child(keep_width(cx.entity())).child(line).children(notice);
        page.child(div().flex_1().min_h_0().child(file)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_of_a_document_are_its_own_and_no_transcript_items_id() {
        let key = |workspace: &str, root: &str| (workspace.to_owned(), root.to_owned(), "docs/a.md".to_owned());
        let owners = [owner(&key("w1", ""), 0), owner(&key("w2", ""), 0), owner(&key("w1", "web"), 0), owner(&key("w1", ""), 1)];
        assert!(owners.iter().enumerate().all(|(at, one)| owners.iter().skip(at + 1).all(|other| one != other)));
        // Diagram and copy state are kept by owner beside the transcript's, whose owners are item ids.
        assert!(owners.iter().all(|owner| owner.starts_with("code-doc:")));
    }
}
