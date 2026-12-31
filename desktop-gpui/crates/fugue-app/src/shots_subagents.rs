//! Offscreen screenshots of FUG-555 subagent slot, header button, detail view, nested fold,
//! empty state, and vault-locked state in Dark and Light. Compiled only with `--features shots`.

use std::path::Path;

use fugue_module_session::{SubagentCard, SubagentsSlotView, TranscriptView};
use fugue_store::{subagents_fold_transcript, subagents_store_scene, SessionStore, SubagentsScene};
use gpui::prelude::*;
use gpui::{div, size, VisualTestAppContext};
use gpui_component::{v_flex, Root};
use ui_kit::px;
use ui_kit::Tokens;

pub(crate) fn run(cx: &mut VisualTestAppContext, dir: &Path, suffix: &str) {
    capture_header_and_list(cx, &dir.join(format!("subagents-header-and-list-{suffix}.png")));
    capture_detail(cx, &dir.join(format!("subagents-detail-{suffix}.png")));
    capture_jump(cx, &dir.join(format!("subagents-jump-{suffix}.png")));
    capture_fold(cx, &dir.join(format!("subagents-main-fold-{suffix}.png")));
    capture_empty_locked(cx, &dir.join(format!("subagents-empty-locked-{suffix}.png")));
}

fn capture_header_and_list(cx: &mut VisualTestAppContext, path: &Path) {
    let opened = cx.open_offscreen_window(size(px(760.0), px(420.0)), |window, cx| {
        let (store, tr) = subagents_store_scene(SubagentsScene::List, cx);
        let list_view = cx.new(|cx| {
            SubagentsSlotView::new(
                store.clone(),
                tr,
                cx.new(|_| fugue_store::ApprovalsStore::new(None)),
                |_, _| {},
                std::sync::Arc::new(|_, _| {}),
                |_, _, _| {},
                cx,
            )
        });
        let sessions = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let card = cx.new(|cx| SubagentCard::new(store, sessions, "shot-subagents".into(), |_, _, _| {}, cx.focus_handle(), window, cx));
        let wrapper = cx.new(|_| HeaderAndList { card, list_view });
        cx.new(|cx| Root::new(wrapper, window, cx))
    });
    save(cx, opened, path, "subagents-header-and-list");
}

struct HeaderAndList {
    card: gpui::Entity<SubagentCard>,
    list_view: gpui::Entity<SubagentsSlotView>,
}

impl Render for HeaderAndList {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        v_flex()
            .size_full()
            .bg(t.canvas_bg)
            .child(
                div()
                    .flex_shrink_0()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(t.border_subtle)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(12.0)).text_color(t.fg_muted).child("Composer header bar"))
                    .child(self.card.clone()),
            )
            .child(div().flex_1().min_h_0().child(self.list_view.clone()))
    }
}

fn capture_detail(cx: &mut VisualTestAppContext, path: &Path) {
    let opened = cx.open_offscreen_window(size(px(760.0), px(480.0)), |window, cx| {
        let (store, tr) = subagents_store_scene(SubagentsScene::Detail, cx);
        let view = cx.new(|cx| {
            SubagentsSlotView::new(
                store,
                tr,
                cx.new(|_| fugue_store::ApprovalsStore::new(None)),
                |_, _| {},
                std::sync::Arc::new(|_, _| {}),
                |_, _, _| {},
                cx,
            )
        });
        cx.new(|cx| Root::new(view, window, cx))
    });
    save(cx, opened, path, "subagents-detail");
}

/// A reader at the start of a running subagent's rows, with "Jump to latest" over them.
fn capture_jump(cx: &mut VisualTestAppContext, path: &Path) {
    let opened = cx.open_offscreen_window(size(px(760.0), px(260.0)), |window, cx| {
        let (store, tr) = subagents_store_scene(SubagentsScene::Detail, cx);
        let scroller = store.read(cx).scroller().clone();
        scroller.update(cx, |s, cx| s.scroll_to_item(0, cx));
        let view = cx.new(|cx| {
            SubagentsSlotView::new(
                store,
                tr,
                cx.new(|_| fugue_store::ApprovalsStore::new(None)),
                |_, _| {},
                std::sync::Arc::new(|_, _| {}),
                |_, _, _| {},
                cx,
            )
        });
        cx.new(|cx| Root::new(view, window, cx))
    });
    // How far the rows reach is known after the first draw, and the button shows in the next.
    if let Ok(handle) = &opened {
        cx.run_until_parked();
        let _ = cx.update_window((*handle).into(), |_, window, _| window.refresh());
    }
    save(cx, opened, path, "subagents-jump");
}

fn capture_fold(cx: &mut VisualTestAppContext, path: &Path) {
    let opened = cx.open_offscreen_window(size(px(760.0), px(220.0)), |window, cx| {
        let store = cx.new(|cx| SessionStore::demo(Vec::new(), "", cx));
        let approvals = store.read(cx).approvals().clone();
        let model = subagents_fold_transcript(cx);
        let view = cx.new(|cx| TranscriptView::new(model, approvals, cx));
        cx.new(|cx| Root::new(view, window, cx))
    });
    save(cx, opened, path, "subagents-main-fold");
}

fn capture_empty_locked(cx: &mut VisualTestAppContext, path: &Path) {
    let opened = cx.open_offscreen_window(size(px(760.0), px(440.0)), |window, cx| {
        let (empty_store, tr) = subagents_store_scene(SubagentsScene::Empty, cx);
        let (locked_store, _) = subagents_store_scene(SubagentsScene::Locked, cx);
        let empty = cx.new(|cx| {
            SubagentsSlotView::new(
                empty_store,
                tr.clone(),
                cx.new(|_| fugue_store::ApprovalsStore::new(None)),
                |_, _| {},
                std::sync::Arc::new(|_, _| {}),
                |_, _, _| {},
                cx,
            )
        });
        let locked = cx.new(|cx| {
            SubagentsSlotView::new(
                locked_store,
                tr,
                cx.new(|_| fugue_store::ApprovalsStore::new(None)),
                |_, _| {},
                std::sync::Arc::new(|_, _| {}),
                |_, _, _| {},
                cx,
            )
        });
        let view = cx.new(|_| StackedPair { top: empty, bottom: locked });
        cx.new(|cx| Root::new(view, window, cx))
    });
    save(cx, opened, path, "subagents-empty-locked");
}

struct StackedPair {
    top: gpui::Entity<SubagentsSlotView>,
    bottom: gpui::Entity<SubagentsSlotView>,
}

impl Render for StackedPair {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        v_flex()
            .size_full()
            .bg(t.canvas_bg)
            .child(div().flex_1().min_h_0().border_b_1().border_color(t.border_subtle).child(self.top.clone()))
            .child(div().flex_1().min_h_0().child(self.bottom.clone()))
    }
}

fn save(cx: &mut VisualTestAppContext, opened: gpui::Result<gpui::WindowHandle<Root>>, path: &Path, name: &str) {
    let Ok(handle) = opened else {
        eprintln!("could not open a window for {name}");
        return;
    };
    cx.run_until_parked();
    match cx.capture_screenshot(handle.into()) {
        Ok(image) => match image.save(path) {
            Ok(()) => println!("{}", path.display()),
            Err(err) => eprintln!("could not write {}: {err}", path.display()),
        },
        Err(err) => eprintln!("could not capture {name}: {err}"),
    }
    let _ = cx.update_window(handle.into(), |_, window, _| window.remove_window());
}
