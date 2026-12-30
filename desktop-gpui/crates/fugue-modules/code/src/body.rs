//! The body: the path line over the file in view, or the one sentence that says why nothing is shown.

use std::sync::Arc;

use fugue_docview::CodeCopy;
use fugue_store::{FileBody, FileRead};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, IntoElement, SharedString, Window};
use gpui_component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    copy_text, fade_in, fade_time, icon_button, labeled_icon_button, open_approved, px, reveal, scrollbar_for, waiting_rows, ButtonKind,
    ControlSize, EmptyState, HostApproval, LocalPath, SegmentedTabs, TabItem, Tokens, TEXT_BODY, TEXT_SM,
};

use crate::slot::{CodeAction, CodeSlot};
use crate::words;

const PATH_LINE_H: f32 = 44.0;

fn sentence(text: &'static str) -> AnyElement {
    div().size_full().flex().items_center().justify_center().child(EmptyState::new(Lucide::FileCode, text)).into_any_element()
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

    fn workspace_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.workspace_name(cx);
        let name = if name.is_empty() { "Choose a workspace".to_owned() } else { name };
        let workspaces: Vec<(String, String)> =
            self.store.read(cx).tree().workspaces().iter().map(|ws| (ws.id.clone(), ws.name.clone())).collect();
        let shown = self.code.shown().map(str::to_owned);
        let slot = cx.entity();
        let button = labeled_icon_button("code-workspace", name, ButtonKind::Ghost, Lucide::ChevronsUpDown, ControlSize::Compact, cx);
        button.dropdown_menu(move |menu, _, _| {
            workspaces.iter().fold(menu, |menu, (id, name)| {
                let (slot, id) = (slot.clone(), id.clone());
                let item = PopupMenuItem::new(name.clone()).checked(shown.as_deref() == Some(id.as_str()));
                menu.item(item.on_click(move |_, _, cx| slot.update(cx, |_, cx| cx.emit(CodeAction::Workspace(id.clone())))))
            })
        })
    }

    fn path_line(&self, read: Option<&FileRead>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (subtle, border) = (t.fg_subtle, t.border_subtle);
        let tab = self.code.active().map(|(_, tab)| tab);
        // The resolved file, so that a link with another label is seen for what it is.
        let path = SharedString::from(words::full_path(read, tab).to_owned());
        let shown = SharedString::from(words::shown_path(read, tab, &std::env::var("HOME").unwrap_or_default()));
        let mut actions = h_flex().flex_shrink_0().items_center().gap(px(2.0));
        if let (Some(read), Some(tab)) = (read, tab) {
            if words::is_document(&read.language) {
                let slot = cx.entity();
                let items = [
                    TabItem::new(false, "code-reading", "Reading").icon(Lucide::BookOpen).icon_only().tooltip("Reading"),
                    TabItem::new(true, "code-source", "Source").icon(Lucide::Code).icon_only().tooltip("Source"),
                ];
                actions = actions.child(SegmentedTabs::new("code-view", items, tab.source, move |source, _, cx| {
                    let source = *source;
                    slot.update(cx, |_, cx| cx.emit(CodeAction::Source(source)));
                }));
            }
        }
        if !path.is_empty() {
            let copy = path.clone();
            actions = actions.child(icon_button(
                "code-copy-path",
                ButtonKind::Ghost,
                Lucide::Copy,
                "Copy path",
                ControlSize::Compact,
                cx,
                move |_, _, cx| copy_text(copy.to_string(), cx),
            ));
        }
        if let Some((local, may_open)) = read.and_then(|read| Some((LocalPath::new(&read.resolved_path)?, read.may_open))) {
            if may_open {
                let path = read.map(|read| read.resolved_path.clone()).unwrap_or_default();
                actions = actions.child(icon_button(
                    "code-open",
                    ButtonKind::Ghost,
                    Lucide::ExternalLink,
                    "Open with default app",
                    ControlSize::Compact,
                    cx,
                    move |_, _, cx| {
                        if let Some(local) = LocalPath::new(&path) {
                            open_approved(HostApproval::host_said_open(local), cx);
                        }
                    },
                ));
            }
            actions = actions.child(icon_button(
                "code-reveal",
                ButtonKind::Ghost,
                Lucide::FolderOpen,
                "Show in folder",
                ControlSize::Compact,
                cx,
                move |_, _, cx| reveal(&local, cx),
            ));
        }
        let full = path.clone();
        let label = div().id("code-path").min_w_0().truncate().text_size(px(TEXT_SM)).text_color(subtle).child(shown);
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
            .child(self.workspace_button(cx))
            .child(div().flex_1().min_w_0().flex().child(label))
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
                .children((!self.store.read(cx).tree().workspaces().is_empty()).then(|| self.workspace_button(cx)))
                .into_any_element();
        }
        let read = self.reads.shown().cloned();
        let line = self.path_line(read.as_ref(), cx).into_any_element();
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
        v_flex().size_full().min_h_0().child(line).children(notice).child(div().flex_1().min_h_0().child(file)).into_any_element()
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
