//! An image of a message opened over the window (FUG-683): fitted with a margin, never over 100 percent. Escape, a
//! click outside and the close button close it, and the focus goes back to its thumbnail.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{div, img, size, App, Context, Entity, ImageSource, ObjectFit, Pixels, RenderImage, Role, SharedString, Size, Window};
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{ImageState, Transcript, TranscriptMessageAttachment, ViewState};
use ui_kit::{
    icon_button, middle, open_lightbox, px, screen_px, spinner, ButtonKind, ControlSize, Lightbox, Tokens, CONTROL_H, ICON_MD,
    LINE_CAPTION, TEXT_BODY, TEXT_CAPTION,
};

use crate::trow::RowList;
use crate::trow_attach::fit;

/// The room kept between the surface and the window's edges.
const MARGIN: f32 = 40.0;
const PAD: f32 = 8.0;
/// The narrowest surface, so that a small image still has room for its name and the close button.
const MIN_WIDTH: f32 = 280.0;
const NAME_CHARS: usize = 48;

/// Which image a thumbnail opens.
#[derive(Clone)]
pub(crate) struct Opened {
    list: RowList,
    item_id: SharedString,
    index: u32,
    name: SharedString,
    detail: SharedString,
    width: u32,
    height: u32,
}

impl Opened {
    /// `None` until the thumbnail is there, which is what says how large the image is.
    pub(crate) fn of(list: &RowList, item_id: &SharedString, file: &TranscriptMessageAttachment, state: &ImageState) -> Option<Self> {
        let ImageState::Thumb { width, height, .. } = state else { return None };
        Some(Self {
            list: list.clone(),
            item_id: item_id.clone(),
            index: file.index,
            name: file.name.clone().into(),
            detail: file.size_label.clone().into(),
            width: *width,
            height: *height,
        })
    }

    pub(crate) fn open(self, window: &mut Window, cx: &mut App) {
        static OPENINGS: AtomicU64 = AtomicU64::new(1);
        let Some(transcript) = self.list.transcript.upgrade() else { return };
        let opening = OPENINGS.fetch_add(1, Ordering::Relaxed);
        let viewer = cx.new(|cx| Viewer::new(transcript.clone(), opening, self.clone(), cx));
        let (width, height) = (self.width, self.height);
        let surface = move |window: &mut Window, _: &mut App| surface(width, height, window);
        let content = viewer.clone();
        if let Some(lightbox) = open_lightbox(surface, move |_, _| content.clone().into_any_element(), window, cx) {
            viewer.update(cx, |v, _| v.lightbox = Some(lightbox));
            transcript.update(cx, |t, cx| t.open_attachment(opening, &self.item_id, self.index, cx));
        }
    }
}

/// The height of the line with the name and the close button.
fn header() -> Pixels {
    px(CONTROL_H)
}

/// The image's own size fitted in the window: one image pixel is one screen pixel at most, at any zoom.
fn image_size(width: u32, height: u32, window: &Window) -> Size<Pixels> {
    let view = window.viewport_size();
    let around = px(2.0 * (MARGIN + PAD));
    let room = |side: Pixels| f32::from((side - around).max(px(1.0))) / f32::from(screen_px(1.0));
    let (width, height) = fit(width, height, (room(view.width), room(view.height - header())));
    size(screen_px(width), screen_px(height))
}

fn surface(width: u32, height: u32, window: &Window) -> Size<Pixels> {
    let image = image_size(width, height, window);
    let around = px(2.0 * PAD) + screen_px(2.0);
    let widest = window.viewport_size().width - px(MARGIN);
    size((image.width + around).max(px(MIN_WIDTH).min(widest)), image.height + header() + around)
}

struct Viewer {
    transcript: Entity<Transcript>,
    opened: Opened,
    /// Held here, so that the closing fade still has it when the store has let it go.
    shown: Option<Arc<RenderImage>>,
    failed: bool,
    closing: bool,
    /// Its own surface, which is the one it closes.
    lightbox: Option<Lightbox>,
}

impl Viewer {
    fn new(transcript: Entity<Transcript>, opening: u64, opened: Opened, cx: &mut Context<Self>) -> Self {
        cx.observe(&transcript, |_, _, cx| cx.notify()).detach();
        cx.on_release(move |this, cx| {
            this.transcript.update(cx, |t, _| t.close_attachment(opening));
            if let Some(image) = this.shown.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        Self { transcript, opened, shown: None, failed: false, closing: false, lightbox: None }
    }

    /// Takes what the store has for this image, and closes when the vault locked or the store let the image go: the
    /// pane of its session was let go.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let transcript = self.transcript.read(cx);
        let viewed = transcript.viewed_attachment(&self.opened.item_id, self.opened.index);
        if transcript.locked() || viewed.is_none() {
            if let Some(image) = self.shown.take() {
                cx.defer(move |cx| cx.drop_image(image, None));
            }
            if let Some(lightbox) = self.lightbox.filter(|_| !self.closing) {
                self.closing = true;
                window.defer(cx, move |window, cx| lightbox.close(window, cx));
            }
            return;
        }
        match viewed {
            Some(ViewState::Loaded(image)) => self.shown = Some(image),
            Some(ViewState::Failed) => self.failed = true,
            // Asked again: the link came back.
            Some(ViewState::Loading) => self.failed = false,
            None => {}
        }
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow(window, cx);
        let t = Tokens::of(cx);
        let size = image_size(self.opened.width, self.opened.height, window);
        let image = match (&self.shown, self.failed) {
            (Some(image), _) => {
                img(ImageSource::Render(image.clone())).w(size.width).h(size.height).object_fit(ObjectFit::Contain).into_any_element()
            }
            (None, true) => div().text_size(px(TEXT_BODY)).text_color(t.fg_muted).child("The image could not be read.").into_any_element(),
            (None, false) if self.closing => div().into_any_element(),
            (None, false) => spinner(ICON_MD, t.icon_muted).into_any_element(),
        };
        let name = div()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(px(TEXT_BODY))
            .text_color(t.fg)
            .child(SharedString::from(middle(&self.opened.name, NAME_CHARS)));
        let detail = div()
            .flex_none()
            .text_size(px(TEXT_CAPTION))
            .line_height(px(LINE_CAPTION))
            .text_color(t.fg_subtle)
            .child(self.opened.detail.clone());
        let lightbox = self.lightbox;
        let close =
            icon_button("attachment-close", ButtonKind::Ghost, Lucide::X, "Close", ControlSize::Compact, cx, move |_, window, cx| {
                if let Some(lightbox) = lightbox {
                    lightbox.close(window, cx);
                }
            });
        // The Kit names a dialog only by a title it draws, so the image's name is on what the dialog holds.
        v_flex()
            .id("attachment-viewer")
            .role(Role::Group)
            .aria_label(self.opened.name.clone())
            .p(px(PAD))
            .child(
                h_flex()
                    .h(header())
                    .gap_2()
                    .items_center()
                    .pl_1()
                    .child(h_flex().flex_1().min_w_0().gap_2().items_center().child(name).child(detail))
                    .child(close),
            )
            .child(div().w_full().h(size.height).flex().items_center().justify_center().child(image))
    }
}
