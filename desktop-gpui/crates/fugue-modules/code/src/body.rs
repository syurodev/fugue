//! The body: the path line over the file in view, or the one sentence that says why nothing is shown.

use std::sync::Arc;

use fugue_docview::CodeCopy;
use fugue_store::{FileBody, FileRead};
use gpui::prelude::*;
use gpui::{canvas, div, font, AnyElement, App, Bounds, Context, Entity, IntoElement, Pixels, SharedString, TextRun, Window};
use gpui_component::button::Button;
use gpui_component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    copy_text, fade_in, fade_time, icon_button, labeled_icon_button, open_approved, px, reveal, scale, scrollbar_for, waiting_rows,
    ButtonKind, ControlSize, EmptyState, HostApproval, LocalPath, SegmentedTabs, TabItem, Tokens, TEXT_BODY, TEXT_SM,
};

use crate::slot::{CodeAction, CodeSlot};
use crate::words;

const PATH_LINE_H: f32 = 44.0;

fn sentence(text: &'static str) -> AnyElement {
    div().size_full().flex().items_center().justify_center().child(EmptyState::new(Lucide::FileCode, text)).into_any_element()
}

/// Draws nothing: it tells the slot how wide it was laid out, which a render does not know.
fn watch_width(slot: Entity<CodeSlot>) -> impl IntoElement {
    let measure = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        let width = bounds.size.width.as_f32() / scale();
        if (slot.read(cx).width - width).abs() > 0.5 {
            slot.update(cx, |slot, cx| {
                slot.width = width;
                cx.notify();
            });
            window.request_animation_frame();
        }
    };
    canvas(measure, |_, _, _, _| {}).absolute().inset_0()
}

fn text_width(text: &str, window: &Window, cx: &App) -> f32 {
    let line = SharedString::from(text.replace(['\n', '\r'], " "));
    let face = font(cx.theme().font_family.clone());
    let run =
        TextRun { len: line.len(), font: face, color: cx.theme().foreground, background_color: None, underline: None, strikethrough: None };
    window.text_system().shape_line(line, px(TEXT_SM), &[run], None).width.as_f32() / scale()
}

/// The longest cut of `path` that fits `room`.
fn fit_path(path: &str, room: f32, window: &Window, cx: &App) -> String {
    let mut max = path.chars().count();
    loop {
        let cut = words::cut_path(path, max);
        if max <= 4 || text_width(&cut, window, cx) <= room {
            return cut;
        }
        max -= 1;
    }
}

/// What may be done with the file in view.
#[derive(Clone)]
enum FileAction {
    Copy(SharedString),
    Open(String),
    Reveal(LocalPath),
}

impl FileAction {
    fn face(&self) -> (&'static str, Lucide, &'static str) {
        match self {
            Self::Copy(_) => ("code-copy-path", Lucide::Copy, "Copy path"),
            Self::Open(_) => ("code-open", Lucide::ExternalLink, "Open with default app"),
            Self::Reveal(_) => ("code-reveal", Lucide::FolderOpen, "Show in folder"),
        }
    }

    fn run(&self, cx: &mut App) {
        match self {
            Self::Copy(path) => copy_text(path.to_string(), cx),
            Self::Open(path) => {
                if let Some(local) = LocalPath::new(path) {
                    open_approved(HostApproval::host_said_open(local), cx);
                }
            }
            Self::Reveal(local) => reveal(local, cx),
        }
    }
}

/// "Open" only when the host said so for this read.
fn file_actions(path: &SharedString, read: Option<&FileRead>) -> Vec<FileAction> {
    let mut actions = Vec::new();
    if !path.is_empty() {
        actions.push(FileAction::Copy(path.clone()));
    }
    if let Some((local, read)) = read.and_then(|read| Some((LocalPath::new(&read.resolved_path)?, read))) {
        if read.may_open {
            actions.push(FileAction::Open(read.resolved_path.clone()));
        }
        actions.push(FileAction::Reveal(local));
    }
    actions
}

fn file_buttons(actions: Vec<FileAction>, cx: &App) -> Vec<Button> {
    let button = |action: FileAction| {
        let (id, icon, label) = action.face();
        icon_button(id, ButtonKind::Ghost, icon, label, ControlSize::Compact, cx, move |_, _, cx| action.run(cx))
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

/// The block keys of a document: never a transcript item's id.
fn code_copy(path: &str) -> CodeCopy {
    CodeCopy {
        copied: Arc::new(|_, _: &App| false),
        copy: Arc::new(|_, code, cx: &mut App| copy_text(code, cx)),
        group: SharedString::from(format!("code-doc:{path}")),
        hold: Arc::new(|_| {}),
        owner: SharedString::from(format!("code-doc:{path}")),
        copied_label: SharedString::default(),
    }
}

impl CodeSlot {
    fn workspace_name(&self, cx: &App) -> String {
        let shown = self.code.shown();
        let workspaces = self.store.read(cx).tree().workspaces();
        workspaces.iter().find(|ws| Some(ws.id.as_str()) == shown).map(|ws| ws.name.clone()).unwrap_or_default()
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
            self.store.read(cx).tree().workspaces().iter().map(|ws| (ws.id.clone(), ws.name.clone())).collect();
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
        let shown = words::shown_path(read, tab, &std::env::var("HOME").unwrap_or_default());
        let switch = read.zip(tab).filter(|(read, _)| words::is_document(&read.language)).map(|(_, tab)| tab.source);
        let files = file_actions(&path, read);
        let name_w = text_width(&self.button_name(cx), window, cx);
        let (folded, icon_only, room) = words::fold(self.width, name_w, switch.is_some(), files.len());
        let mut actions = h_flex().flex_shrink_0().items_center().gap(px(2.0));
        if let Some(source) = switch {
            let slot = cx.entity();
            let items = [
                TabItem::new(false, "code-reading", "Reading").icon(Lucide::BookOpen).icon_only().tooltip("Reading"),
                TabItem::new(true, "code-source", "Source").icon(Lucide::Code).icon_only().tooltip("Source"),
            ];
            actions = actions.child(SegmentedTabs::new("code-view", items, source, move |source, _, cx| {
                let source = *source;
                slot.update(cx, |_, cx| cx.emit(CodeAction::Source(source)));
            }));
        }
        actions = if folded { actions.child(actions_menu(files, cx)) } else { actions.children(file_buttons(files, cx)) };
        let shown = if self.width > 0.0 { fit_path(&shown, room, window, cx) } else { shown };
        let full = path.clone();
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

    fn file(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(code) = self.reads.failure().filter(|_| self.reads.shown().is_none()) {
            return sentence(words::failure_sentence(code));
        }
        let Some(read) = self.reads.shown() else {
            return waiting_rows("code-waiting", "Reading the file", cx).into_any_element();
        };
        if let Some(text) = words::body_sentence(&read.body) {
            return sentence(text);
        }
        let FileBody::Text { content, .. } = &read.body else { return sentence("This file cannot be read.") };
        let path = self.code.active().map(|(_, tab)| tab.path.clone()).unwrap_or_default();
        if self.reading() {
            let id = SharedString::from(format!("code-doc:{path}"));
            let slot = cx.weak_entity();
            let follow: fugue_docview::Follow = Arc::new(move |url, cx| {
                slot.update(cx, |slot, cx| slot.follow(url, cx)).ok();
            });
            let doc = fugue_docview::markdown(id.clone(), content.clone().into(), None, code_copy(&path)).following(follow);
            let key = self.code.active().map(|(_, tab)| (tab.root.clone(), tab.path.clone())).unwrap_or_default();
            let handle = self.scrolls.entry(key).or_default().clone();
            let page =
                div().id(id).size_full().overflow_y_scroll().track_scroll(&handle).child(div().p_4().text_size(px(TEXT_BODY)).child(doc));
            return scrollbar_for(page, &handle).h_full().into_any_element();
        }
        match &self.editor {
            Some(shown) => div().size_full().child(shown.text.view(path)).into_any_element(),
            None => waiting_rows("code-waiting", "Reading the file", cx).into_any_element(),
        }
    }
}

impl Render for CodeSlot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh(window, cx);
        if self.code.active().is_none() {
            let workspace = self.workspace_name(cx);
            let nothing = if workspace.is_empty() { "No file is open".to_owned() } else { format!("No file of {workspace} is open") };
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(EmptyState::new(Lucide::FileCode, nothing).description("Click a file named in a session to read it here."))
                // With no workspace at all there is nothing to choose.
                .children((!self.store.read(cx).tree().workspaces().is_empty()).then(|| self.workspace_button(false, cx)))
                .into_any_element();
        }
        let read = self.reads.shown().cloned();
        let line = self.path_line(read.as_ref(), window, cx).into_any_element();
        let file = self.file(cx);
        // Another file, or the other view of this one, fades in where the last stood. No slide.
        let which = self.code.active().map(|(_, tab)| format!("code-view:{}:{}:{}", tab.root, tab.path, tab.source));
        // The room round the file keeps the editor's own square marks out of the slot's round corners.
        let room = div().size_full().px(px(4.0)).pb(px(4.0)).child(file);
        let file = fade_in(room, SharedString::from(which.unwrap_or_default()), fade_time(cx), |t| t);
        let t = Tokens::of(cx);
        let notice = self.notice.clone().map(|why| {
            let bar = div().flex_shrink_0().px_3().py_1().border_b_1().border_color(t.border_subtle);
            bar.text_size(px(TEXT_SM)).text_color(t.fg_muted).child(why)
        });
        let page = v_flex().relative().size_full().min_h_0().child(watch_width(cx.entity())).child(line).children(notice);
        page.child(div().flex_1().min_h_0().child(file)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_of_a_document_are_never_a_transcript_items_id() {
        // Diagram and copy state are kept by owner, beside the transcript's, whose owners are item ids.
        let copy = code_copy("0199c3f4-7a2b-7c11-9d5e-2f6a1b3c4d5e");
        assert!(copy.owner.starts_with("code-doc:") && copy.group.starts_with("code-doc:"));
    }
}
