//! What a user message was sent with, above its text (FUG-683): images as thumbnails, everything else as quiet file
//! chips. The names and the size words are the host's. A thumbnail opens its image over the window (`trow_viewer.rs`),
//! a file sent by its path opens in the Code slot.

use gpui::prelude::*;
use gpui::{div, img, AnyElement, AnyView, App, Div, ElementId, Empty, ImageSource, ObjectFit, Role, SharedString, Stateful, Window};
use gpui_component::notification::Notification;
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, WindowExt as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_docview::{menu_on_key, menu_on_press, FileTarget, OpenFile};
use fugue_store::{image_shape, is_picture, ImageShape, ImageState, TranscriptMessageAttachment};
use ui_kit::{
    copy_text, lucide, middle, path_icon, pressable, px, screen_px, shown_name, spinner, Tokens, CONTROL_H, ICON_MD, ICON_SM, LINE_CAPTION,
    RADIUS_MD, TEXT_CAPTION,
};

use crate::trow::{Ctx, RowList};
use crate::trow_viewer::Opened;

/// The box one image alone is fitted in.
const SINGLE: (f32, f32) = (220.0, 160.0);
/// What stands for one image alone until its size is known: close to most screenshots, so the row moves little.
const WAITING: (f32, f32) = (160.0, 120.0);
/// The side of one of several.
const SQUARE: f32 = 120.0;
const GAP: f32 = 8.0;
/// The most characters of a file name on its chip.
const NAME_CHARS: usize = 32;

/// How one file stands above its message.
#[derive(Debug, PartialEq)]
pub(crate) enum Tile {
    Picture { width: f32, height: f32 },
    Chip,
}

/// `width` by `height` fitted in the box, never scaled up.
pub(crate) fn fit(width: u32, height: u32, within: (f32, f32)) -> (f32, f32) {
    let (width, height) = (width.max(1) as f32, height.max(1) as f32);
    let scale = (within.0 / width).min(within.1 / height).min(1.0);
    ((width * scale).round().max(1.0), (height * scale).round().max(1.0))
}

pub(crate) fn tile(file: &TranscriptMessageAttachment, shape: ImageShape, state: &ImageState) -> Tile {
    if !is_picture(file) || matches!(state, ImageState::Failed) {
        return Tile::Chip;
    }
    let (width, height) = match (shape, state) {
        (ImageShape::Square, _) => (SQUARE, SQUARE),
        (ImageShape::Single, ImageState::Thumb { width, height, .. }) => fit(*width, *height, SINGLE),
        (ImageShape::Single, _) => WAITING,
    };
    Tile::Picture { width, height }
}

#[derive(IntoElement)]
struct Attachments {
    item_id: SharedString,
    files: Vec<(TranscriptMessageAttachment, ImageState)>,
    shape: ImageShape,
    list: RowList,
    open: OpenFile,
}

/// The files of the message of `item_id`, or nothing. A run's rows ask for no picture, so theirs are all chips.
pub(crate) fn attachments(item_id: &str, files: &[TranscriptMessageAttachment], ctx: &Ctx) -> Option<AnyElement> {
    if files.is_empty() {
        return None;
    }
    let state = |file: &TranscriptMessageAttachment| match ctx.run {
        None => ctx.state.image_state_attachment(item_id, file.index),
        Some(_) => ImageState::Failed,
    };
    let files: Vec<_> = files.iter().map(|file| (file.clone(), state(file))).collect();
    let shape = image_shape(&files.iter().map(|(file, _)| file.clone()).collect::<Vec<_>>());
    Some(
        Attachments { item_id: SharedString::from(item_id), files, shape, list: ctx.list(), open: ctx.open_file.clone() }
            .into_any_element(),
    )
}

impl RenderOnce for Attachments {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let wanted: Vec<u32> = self
            .files
            .iter()
            .filter(|(file, state)| is_picture(file) && matches!(state, ImageState::Idle))
            .map(|(file, _)| file.index)
            .collect();
        if !wanted.is_empty() {
            let (list, item_id) = (self.list.clone(), self.item_id.to_string());
            window.defer(cx, move |_, cx| list.request_attachments(&item_id, &wanted, cx));
        }
        // Pictures in rows of their own, then the chips: a small chip beside a tall picture reads as its caption.
        let (mut pictures, mut chips) = (Vec::new(), Vec::new());
        for (file, state) in &self.files {
            let key = SharedString::from(format!("attachment:{}:{}", self.item_id, file.index));
            match tile(file, self.shape, state) {
                Tile::Chip if file.path.is_empty() => chips.push(chip(key.into(), file, cx)),
                Tile::Chip => chips.push(named(key.into(), file, &self.open, window, cx)),
                Tile::Picture { width, height } => {
                    let opened = Opened::of(&self.list, &self.item_id, file, state);
                    pictures.push(thumbnail(key, file, state, (width, height), opened, window, cx));
                }
            }
        }
        let row = |tiles: Vec<AnyElement>| {
            let row = div().max_w_full().flex().flex_wrap().justify_end().items_end().gap(px(GAP));
            (!tiles.is_empty()).then(|| row.children(tiles))
        };
        let rows = div().max_w(gpui::relative(0.8)).flex().flex_col().items_end().gap(px(GAP));
        div().w_full().flex().justify_end().pb_1().child(rows.children(row(pictures)).children(row(chips)))
    }
}

fn thumbnail(
    key: SharedString,
    file: &TranscriptMessageAttachment,
    state: &ImageState,
    (width, height): (f32, f32),
    opened: Option<Opened>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = Tokens::of(cx);
    let name = SharedString::from(file.name.clone());
    let picture = match state {
        ImageState::Thumb { thumb, .. } => img(ImageSource::Render(thumb.clone()))
            .w(px(width))
            .h(px(height))
            // Inside the frame's border.
            .rounded(px(RADIUS_MD) - screen_px(1.0))
            .object_fit(ObjectFit::Contain)
            // `pressable` has the frame's hover; the picture says it too, as the wash is behind it.
            .group_hover(key.clone(), |s| s.opacity(0.88))
            .into_any_element(),
        // Nothing is on its way, so nothing turns.
        ImageState::Held => lucide(Lucide::Image, ICON_MD, cx).into_any_element(),
        _ => spinner(ICON_MD, t.icon_muted).into_any_element(),
    };
    // A small image keeps a box large enough to press, with itself in the middle.
    let side = |side: f32| px(side.max(CONTROL_H)) + screen_px(2.0);
    let frame = div().id(ElementId::from(key.clone())).group(key).flex().flex_none().items_center().justify_center();
    let frame = frame.w(side(width)).h(side(height)).child(picture);
    let tip = name.clone();
    let tooltip = move |w: &mut Window, cx: &mut App| -> AnyView {
        // The press that opened the image leaves the pointer here; its name would stand over the viewer.
        if w.has_active_dialog(cx) {
            return cx.new(|_| Empty).into();
        }
        Tooltip::new(tip.clone()).build(w, cx)
    };
    let border = t.border_subtle;
    let fill = t.fill_soft;
    match opened {
        None => frame.rounded(px(RADIUS_MD)).border_1().border_color(border).bg(fill).tooltip(tooltip).into_any_element(),
        Some(opened) => {
            let handle = window.window_handle();
            let open = move |cx: &mut App| {
                let opened = opened.clone();
                // Deferred: the window is handling the press now.
                cx.defer(move |cx| drop(handle.update(cx, |_, window, cx| opened.open(window, cx))));
            };
            pressable(frame.role(Role::Button).aria_label(name).bg(fill), open, cx)
                .rounded(px(RADIUS_MD))
                .border_color(border)
                .tooltip(tooltip)
                .into_any_element()
        }
    }
}

fn chip(id: ElementId, file: &TranscriptMessageAttachment, cx: &App) -> AnyElement {
    let icon = match file.kind.as_str() {
        "image" => Lucide::Image,
        "text" => Lucide::FileText,
        _ => Lucide::File,
    };
    let name = SharedString::from(file.name.clone());
    let tip = name.clone();
    chip_face(id, file, icon, cx)
        .role(Role::Label)
        .aria_label(name)
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .into_any_element()
}

/// A file or folder sent by its path: the same chip, which can be pressed. A file opens; a folder's path is copied.
fn named(id: ElementId, file: &TranscriptMessageAttachment, open: &OpenFile, window: &mut Window, cx: &App) -> AnyElement {
    let folder = file.kind == "folder";
    let icon = path_icon(&file.name, folder);
    let (handle, path, open) = (window.window_handle(), file.path.clone(), open.clone());
    let menu = open.clone();
    let press = move |cx: &mut App| {
        if !folder {
            return open(FileTarget::new(&path, 0, 0), cx);
        }
        let path = path.clone();
        // Deferred: the window is handling the press now.
        cx.defer(move |cx| drop(handle.update(cx, |_, window, cx| copy_path(&path, window, cx))));
    };
    let label = SharedString::from(press_label(file));
    let tip = SharedString::from(file.path.clone());
    let chip = chip_face(id, file, icon, cx).role(Role::Button).aria_label(label);
    let target = FileTarget::new(&file.path, 0, 0);
    let chip = menu_on_press(pressable(chip, press, cx), target.clone(), folder, menu.clone());
    menu_on_key(chip, target, folder, menu)
        .rounded(px(RADIUS_MD))
        .border_color(Tokens::of(cx).border_subtle)
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .into_any_element()
}

/// What a press does, with the whole path: two files of one name differ only by their folder.
fn press_label(file: &TranscriptMessageAttachment) -> String {
    let what = if file.kind == "folder" { "Copy the path of folder" } else { "Open" };
    format!("{what} {}", file.path)
}

fn copy_path(path: &str, window: &mut Window, cx: &mut App) {
    copy_text(path, cx);
    window.push_notification(Notification::success("Path copied"), cx);
}

fn chip_face(id: ElementId, file: &TranscriptMessageAttachment, icon: Lucide, cx: &App) -> Stateful<Div> {
    let t = Tokens::of(cx);
    h_flex()
        .id(id)
        .flex_none()
        .min_h(px(CONTROL_H))
        .px_2()
        .py_1()
        .gap_2()
        .items_center()
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(t.border_subtle)
        .text_size(px(TEXT_CAPTION))
        .line_height(px(LINE_CAPTION))
        .child(lucide(icon, ICON_SM, cx))
        .child(div().text_color(t.fg).child(SharedString::from(middle(&shown_name(&file.name), NAME_CHARS))))
        .child(div().text_color(t.fg_subtle).child(SharedString::from(file.size_label.clone())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(kind: &str, readable: bool) -> TranscriptMessageAttachment {
        TranscriptMessageAttachment { kind: kind.into(), readable, ..Default::default() }
    }

    #[test]
    fn two_files_of_one_name_are_named_apart_by_their_folder() {
        let at = |kind: &str, path: &str| TranscriptMessageAttachment { path: path.into(), ..file(kind, false) };
        assert_eq!(press_label(&at("file", "/a/index.ts")), "Open /a/index.ts");
        assert_eq!(press_label(&at("folder", "/b/index.ts")), "Copy the path of folder /b/index.ts");
    }

    #[test]
    fn an_image_is_fitted_in_its_box_and_never_scaled_up() {
        assert_eq!(fit(1280, 720, SINGLE), (220.0, 124.0));
        assert_eq!(fit(600, 900, SINGLE), (107.0, 160.0));
        assert_eq!(fit(40, 30, SINGLE), (40.0, 30.0));
        assert_eq!(fit(16_384, 1, SINGLE), (220.0, 1.0));
    }

    #[test]
    fn a_file_stands_as_a_picture_only_while_it_can_be_one() {
        let waiting = Tile::Picture { width: WAITING.0, height: WAITING.1 };
        assert_eq!(tile(&file("image", true), ImageShape::Single, &ImageState::Loading), waiting);
        let square = Tile::Picture { width: SQUARE, height: SQUARE };
        assert_eq!(tile(&file("image", true), ImageShape::Square, &ImageState::Idle), square);
        for (kind, readable) in [("pdf", false), ("text", false), ("image", false)] {
            assert_eq!(tile(&file(kind, readable), ImageShape::Single, &ImageState::Idle), Tile::Chip, "{kind}");
        }
        assert_eq!(tile(&file("image", true), ImageShape::Square, &ImageState::Failed), Tile::Chip);
    }
}
