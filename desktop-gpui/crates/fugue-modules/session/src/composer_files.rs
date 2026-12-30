//! Attachments as the composer draws them (FUG-580): the chips above the text, a paste of an image
//! or of files, and the drop of files anywhere over the slot. The files and their rules are the store's; adding them is
//! `composer_paths.rs`.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    canvas, div, AnyElement, App, ClipboardEntry, ClipboardItem, Context, DragMoveEvent, Entity, ExternalPaths, FocusHandle,
    Focusable as _, IntoElement, Pixels, RenderImage, ScrollHandle, Window,
};
use gpui_component::{h_flex, Disableable as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{Attached, FileKind, FileState, Paste, Picked};
use ui_kit::{
    attachment_chip, content_alpha, ease_in_out, fold, icon_button, lucide, path_icon, px, scrollbar_for, shape_at, size_label, ButtonKind,
    ChipFace, ControlSize, Morph, Opening, Retained, Tokens, ATTACHMENT_CHIP_W, ATTACHMENT_GAP, ATTACHMENT_STRIP_MAX_H, ICON_MD,
    RADIUS_ISLAND, RADIUS_MD, TEXT_BODY,
};

use crate::composer::Composer;

/// How a press of Send goes. The demo has no host, so its transcript takes the words itself.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Store,
    /// Only the demo transcript: words with no file.
    Echo,
    /// The store takes the files; the demo transcript shows the words once it has.
    StoreThenEcho,
}

pub(crate) fn route(demo_send: bool, words: bool, files: bool) -> Route {
    match (demo_send && words, files) {
        (false, _) => Route::Store,
        (true, false) => Route::Echo,
        (true, true) => Route::StoreThenEcho,
    }
}

/// One chip as last drawn: kept while it folds away.
#[derive(Clone)]
pub(crate) struct Chip {
    id: u64,
    name: String,
    detail: String,
    kind: FileKind,
    state: FileState,
    thumb: Option<Arc<RenderImage>>,
    /// The full path and whether it is a folder, for one that goes by its path.
    path: Option<(String, bool)>,
}

impl Chip {
    fn of(file: &Attached) -> Self {
        let path = file.reference.as_ref().map(|r| (r.path.clone(), r.folder));
        let detail = match file.state() {
            _ if path.as_ref().is_some_and(|(_, folder)| *folder) => "Folder".to_owned(),
            FileState::Checking => "Checking\u{2026}".to_owned(),
            FileState::Reading => "Reading\u{2026}".to_owned(),
            FileState::Refused => "Not accepted".to_owned(),
            FileState::Ready => size_label(file.size),
        };
        let (state, thumb) = (file.state(), file.thumb.clone());
        Self { id: file.id, name: file.name.clone(), detail, kind: file.kind, state, thumb, path }
    }

    /// The chip of a long paste (FUG-581): text that goes with the prompt.
    fn pasted(paste: &Paste) -> Self {
        let detail = format!("{} lines \u{b7} {}", paste.lines(), size_label(paste.text.len() as u64));
        let (kind, state) = (FileKind::Text, FileState::Ready);
        Self { id: paste.id, name: "Pasted text".to_owned(), detail, kind, state, thumb: None, path: None }
    }
}

/// What the composer keeps to draw its files.
pub(crate) struct FileViews {
    chips: Retained<u64, Chip>,
    strip: Morph,
    natural: Rc<Cell<Pixels>>,
    scroll: ScrollHandle,
    /// The focus of each chip, so the strip scrolls to the one the keyboard is in.
    focus: HashMap<u64, FocusHandle>,
    focused: Option<u64>,
    /// Thumbnails drawn and still on the GPU.
    drawn: Vec<Arc<RenderImage>>,
    over: bool,
    highlight: Morph,
}

impl Default for FileViews {
    fn default() -> Self {
        Self {
            chips: Retained::default(),
            strip: Morph::lasting(Opening::FOLD),
            natural: Rc::default(),
            scroll: ScrollHandle::new(),
            focus: HashMap::new(),
            focused: None,
            drawn: Vec::new(),
            over: false,
            highlight: Morph::lasting(Opening::DROP_HIGHLIGHT),
        }
    }
}

impl FileViews {
    /// What was folding belongs to the target left.
    pub(crate) fn reset(&mut self) {
        self.chips.clear();
        self.strip = Morph::lasting(Opening::FOLD);
        self.natural = Rc::default();
    }
}

impl Composer {
    /// A paste into the field that holds files or an image goes to the files; true when it was taken. Text is left to
    /// the field, also when the clipboard holds an image beside it.
    pub(crate) fn paste_files(&mut self, item: &ClipboardItem, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let paths: Vec<Picked> = item
            .entries()
            .iter()
            .filter_map(|entry| match entry {
                ClipboardEntry::ExternalPaths(paths) => Some(paths.paths()),
                _ => None,
            })
            .flatten()
            .map(|path| Picked::Path(path.clone()))
            .collect();
        let has_text = item.entries().iter().any(|e| matches!(e, ClipboardEntry::String(s) if !s.text().is_empty()));
        let picked = if !paths.is_empty() {
            paths
        } else if has_text {
            Vec::new()
        } else {
            item.entries()
                .iter()
                .filter_map(|entry| match entry {
                    ClipboardEntry::Image(image) => Some(Picked::Image { format: image.format, bytes: image.bytes.clone() }),
                    _ => None,
                })
                .collect()
        };
        if picked.is_empty() {
            return false;
        }
        self.add_files(picked, window, cx);
        true
    }

    fn chip(&mut self, chip: &Chip, present: bool, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (store, id, field) = (self.store.clone(), chip.id, self.input.clone());
        let remove = icon_button(
            ("composer-file-remove", id as usize),
            ButtonKind::Ghost,
            Lucide::X,
            remove_label(&chip.name, chip.path.as_ref()),
            ControlSize::Compact,
            cx,
            move |_, window, cx| {
                store.update(cx, |store, cx| store.remove_file(id, cx));
                // The button is leaving: the keyboard goes back to the field.
                window.focus(&field.focus_handle(cx), cx);
            },
        )
        // A chip folding away is gone, and a file of a write in flight stays until the host answers.
        .disabled(!present || busy);
        let icon = match (&chip.path, chip.kind) {
            (Some((_, folder)), _) => path_icon(&chip.name, *folder),
            (None, FileKind::Image) => Lucide::Image,
            (None, FileKind::Pdf | FileKind::Text) => Lucide::FileText,
            (None, FileKind::Other) => Lucide::File,
        };
        let face = ChipFace {
            name: chip.name.clone().into(),
            detail: chip.detail.clone().into(),
            icon,
            thumb: chip.thumb.clone(),
            busy: matches!(chip.state, FileState::Checking | FileState::Reading),
            refused: chip.state == FileState::Refused,
            tip: chip.path.as_ref().map(|(path, _)| path.clone().into()),
        };
        // In the box, a fill sets the chip apart, not an edge.
        attachment_chip(("composer-file", id as usize), face, remove).border_0().bg(Tokens::of(cx).composer_hover)
    }

    /// Releases from the GPU the thumbnails no chip draws any more.
    fn release_thumbs(&mut self, shown: Vec<Arc<RenderImage>>, window: &mut Window, cx: &mut App) {
        for old in std::mem::replace(&mut self.files.drawn, shown) {
            if !self.files.drawn.iter().any(|new| new.id == old.id) {
                cx.drop_image(old, Some(window));
            }
        }
    }

    /// The chips over the text, or nothing while there is no file, on screen or folding away. A chip grows into its
    /// place and shrinks out of it; under reduced motion it only fades.
    pub(crate) fn file_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.store.read(cx).state();
        let busy = state.busy();
        let files = state.attached().iter().filter(|f| f.state() != FileState::Checking).map(|f| (f.id, Chip::of(f)));
        let chips: Vec<(u64, Chip)> = files.chain(state.pastes().iter().map(|p| (p.id, Chip::pasted(p)))).collect();
        if !self.retired {
            self.files.chips.update(chips);
        }
        let shown: Vec<(Chip, f32, bool)> =
            self.files.chips.sample(window, cx).into_iter().map(|(held, u)| (held.value.clone(), u, held.present)).collect();
        let present = shown.iter().any(|(_, _, here)| *here);
        let strip = self.files.strip.progress(present, window, cx);
        self.release_thumbs(shown.iter().filter_map(|(c, _, _)| c.thumb.clone()).collect(), window, cx);
        self.files.focus.retain(|id, _| shown.iter().any(|(c, _, _)| c.id == *id));
        if shown.is_empty() && strip <= 0.0 {
            self.files.focused = None;
            return None;
        }
        let mut focused = None;
        let mut items = Vec::new();
        for (at, (chip, u, here)) in shown.into_iter().enumerate() {
            let handle = self.files.focus.entry(chip.id).or_insert_with(|| cx.focus_handle()).clone();
            if handle.contains_focused(window, cx) {
                focused = Some((chip.id, at));
            }
            let width = (ATTACHMENT_CHIP_W + ATTACHMENT_GAP) * ease_in_out(shape_at(u, cx));
            let drawn = self.chip(&chip, here, busy, cx);
            items.push(
                div()
                    .track_focus(&handle)
                    // A press on the chip leaves the keyboard in the field.
                    .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.prevent_default())
                    .flex_shrink_0()
                    .w(px(width))
                    .max_w_full()
                    .overflow_hidden()
                    .pb(px(ATTACHMENT_GAP))
                    .opacity(content_alpha(u, cx))
                    .child(drawn),
            );
        }
        if focused.map(|(id, _)| id) != self.files.focused {
            self.files.focused = focused.map(|(id, _)| id);
            if let Some((_, at)) = focused {
                self.files.scroll.scroll_to_item(at);
            }
        }
        let list = div()
            .id("composer-files")
            .w_full()
            .flex()
            .flex_wrap()
            // Clear of the box's corners.
            .px_1()
            .pt_1()
            .max_h(px(ATTACHMENT_STRIP_MAX_H))
            .overflow_y_scroll()
            .track_scroll(&self.files.scroll)
            .children(items);
        Some(fold(scrollbar_for(list, &self.files.scroll), strip, &self.files.natural, cx))
    }

    /// `content` as a place to drop files on: lit, with a short label, while files are dragged over it, so of several
    /// slots only the one under the pointer lights and takes them.
    fn drop_target(&mut self, content: AnyElement, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // A drag that left the window ends without a move over anything.
        if !cx.has_active_drag() {
            self.files.over = false;
        }
        let u = self.files.highlight.progress(self.files.over, window, cx);
        let lit = (u > 0.0).then(|| drop_highlight(u, cx));
        let (slot_h, id) = (self.keys.slot_h.clone(), cx.entity_id());
        let measure = canvas(
            move |drawn, window, cx| {
                if slot_h.replace(drawn.size.height) != drawn.size.height {
                    window.defer(cx, move |_, cx| cx.notify(id));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        div()
            .id(("composer-drop", cx.entity_id()))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .on_drag_move::<ExternalPaths>(cx.listener(|this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                let over = event.bounds.contains(&event.event.position);
                if this.files.over != over {
                    this.files.over = over;
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.files.over = false;
                let picked = paths.paths().iter().map(|p| Picked::Path(p.clone())).collect();
                this.add_files(picked, window, cx);
                cx.notify();
            }))
            .child(content)
            .child(measure)
            .children(lit)
            .into_any_element()
    }
}

fn drop_highlight(u: f32, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let mut wash = t.canvas_bg;
    wash.a = 0.82;
    let label = h_flex()
        .gap_2()
        .items_center()
        .px_4()
        .py_2()
        .rounded(px(RADIUS_MD))
        .bg(t.surface_base)
        .border_1()
        .border_color(t.border_subtle)
        .shadow_md()
        .text_size(px(TEXT_BODY))
        .text_color(t.fg)
        .child(lucide(Lucide::Paperclip, ICON_MD, cx))
        .child("Drop to attach or add a path");
    div().absolute().top_0().left_0().size_full().p_2().opacity(u).child(
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RADIUS_ISLAND))
            .border_2()
            .border_dashed()
            .border_color(t.fg_muted)
            .bg(wash)
            .child(label),
    )
}

/// `content` of a session slot or of a new session, taking files dropped anywhere on it for this composer.
pub fn drop_zone(composer: &Entity<Composer>, content: impl IntoElement, window: &mut Window, cx: &mut App) -> AnyElement {
    let content = content.into_any_element();
    composer.update(cx, |composer, cx| composer.drop_target(content, window, cx))
}

/// A file sent by its path is named by all of it: two of one name differ only by their folder.
fn remove_label(name: &str, path: Option<&(String, bool)>) -> String {
    format!("Remove {}", path.map_or(name, |(path, _)| path))
}

#[cfg(test)]
mod tests {
    use super::{remove_label, route, Route};

    #[test]
    fn a_file_by_its_path_is_named_by_all_of_it() {
        assert_eq!(remove_label("index.ts", Some(&("/a/index.ts".to_owned(), false))), "Remove /a/index.ts");
        assert_eq!(remove_label("shot.png", None), "Remove shot.png");
    }

    #[test]
    fn a_demo_send_with_files_still_shows_its_words() {
        assert_eq!(route(true, true, true), Route::StoreThenEcho);
        assert_eq!(route(true, true, false), Route::Echo);
        assert_eq!(route(true, false, true), Route::Store);
        assert_eq!(route(false, true, true), Route::Store);
    }
}
