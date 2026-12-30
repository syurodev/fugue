//! What one diagram block knows and asks for (FUG-701). How it is drawn: `diagram_view`.

use std::time::Duration;

use gpui::{Context, Entity, Pixels, ScrollHandle, SharedString, Subscription};

use fugue_store::{DiagramKey, DiagramLook, DiagramPicture, DiagramRoom, Diagrams, Drawing, INLINE_LEAST};
use ui_kit::{px, screen_px, HEIGHT_TIME};

/// A picture that comes sooner than this replaces the code with no skeleton between.
const SKELETON_AFTER: Duration = Duration::from_millis(100);
/// Widths are asked in steps, so that a window being resized does not draw at every pixel.
pub(crate) const WIDTH_STEP: f32 = 64.0;
/// The most an inline picture is high (design pixels); the zoom view shows the rest.
pub(crate) const INLINE_MAX_H: f32 = 640.0;
const NO_ROOM: &str = "Too many diagrams on screen to draw this one.";

/// Where a block is: what is drawn for it, and in what order, goes by this.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Place {
    /// In view or within a window's height of it.
    pub(crate) near: bool,
    pub(crate) seen: bool,
}

impl Place {
    /// Where a block from `top` to `bottom` is in a window `view` high. By all of it, not by its top: in a list that
    /// follows its end a block's top moves with its own height, and its bottom does not.
    pub(crate) fn of(top: Pixels, bottom: Pixels, view: Pixels) -> Self {
        Self { near: top < view * 2.0 && bottom > view * -1.0, seen: top < view && bottom > screen_px(0.0) }
    }
}

pub(crate) struct Block {
    owner: u64,
    /// The room the block has for a picture.
    pub(crate) width: Option<Pixels>,
    pub(crate) place: Place,
    /// What was last asked for, with the count of pictures let go at that moment, and what came of it. A block asks
    /// again only when this changes or while the answer is pending.
    asked: Option<(DiagramKey, u64)>,
    pub(crate) answer: Drawing<()>,
    /// Why there is no picture. It stays while the block is far away and while it is asked for anew: what a block shows,
    /// and how high it is, must not depend on whether it is near, or a list that moves with the height draws for ever.
    pub(crate) failure: Option<SharedString>,
    /// How far a wide picture is scrolled; kept here, so that it is still there when the picture comes back.
    pub(crate) scroll: ScrollHandle,
    /// The picture shown, with the window's scale it was drawn for: it stays while another colour or size is drawn.
    pub(crate) picture: Option<(DiagramPicture, f32)>,
    /// The vault's locks before the picture was taken.
    generation: u64,
    /// 100 ms passed without a picture.
    pub(crate) waited: bool,
    timer: bool,
    /// The height of the skeleton that was shown, until the picture has grown out of it.
    pub(crate) skeleton: Option<f32>,
    /// The height the picture is growing from, until it has grown.
    pub(crate) growing: Option<f32>,
    _observe: Subscription,
}

impl Block {
    pub(crate) fn new(store: &Entity<Diagrams>, cx: &mut Context<Self>) -> Self {
        let owner = store.update(cx, |d, _| d.owner());
        let held = store.clone();
        cx.on_release(move |this, cx| held.update(cx, |d, cx| d.release(this.owner, cx))).detach();
        let _observe = cx.observe(store, |_, _, cx| cx.notify());
        let store = store.read(cx);
        let width = store.width().map(screen_px);
        let generation = store.generation();
        let place = Place { near: width.is_some(), seen: false };
        let (asked, answer, picture, timer, waited) = (None, Drawing::Pending, None, false, false);
        let (failure, scroll, skeleton, growing) = (None, ScrollHandle::new(), None, None);
        Self { owner, width, place, asked, answer, failure, scroll, picture, generation, waited, timer, skeleton, growing, _observe }
    }

    fn wait(&mut self, cx: &mut Context<Self>) {
        if self.timer || self.waited {
            return;
        }
        self.timer = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SKELETON_AFTER).await;
            this.update(cx, |block, cx| {
                block.waited = true;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Lays the block out once more when the picture has grown: until then its height is not the one to keep.
    fn grown(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HEIGHT_TIME).await;
            this.update(cx, |block, cx| {
                block.growing = None;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Lets go of the picture and asks for nothing: what it shows next is asked for anew. Why there is none, and the
    /// height the store has for the source, stay.
    fn forget(&mut self) {
        (self.picture, self.asked, self.answer, self.skeleton, self.growing) = (None, None, Drawing::Pending, None, None);
    }

    /// Asks the store for this block's picture if there is something new to ask, and takes the answer.
    pub(crate) fn ask(&mut self, code: &SharedString, look: DiagramLook, scale: f32, store: &Entity<Diagrams>, cx: &mut Context<Self>) {
        let (generation, freed) = (store.read(cx).generation(), store.read(cx).freed());
        if generation != self.generation {
            self.forget();
            (self.failure, self.waited, self.timer) = (None, false, false);
            self.generation = generation;
        }
        let Some(width) = self.width.filter(|_| self.place.near) else { return };
        let room = DiagramRoom {
            width: ((f32::from(width) * scale / WIDTH_STEP).ceil() * WIDTH_STEP) as u32,
            height: (f32::from(px(INLINE_MAX_H)) * scale) as u32,
            scale: scale * ui_kit::scale(),
            least: INLINE_LEAST,
        };
        let key = store.read(cx).key(code, look, room, false);
        let again = match &self.asked {
            Some((asked, _)) if *asked != key => true,
            Some((_, at)) => self.answer == Drawing::Pending || (self.answer == Drawing::NoRoom && *at != freed),
            None => true,
        };
        if !again {
            return;
        }
        let (owner, seen) = (self.owner, self.place.seen);
        let drawing = store.update(cx, |d, cx| d.want(owner, code, look, key, seen, cx));
        self.asked = Some((key, freed));
        self.answer = match drawing {
            Drawing::Ready(picture) => {
                // Only a picture that takes a skeleton's place moves, and only where it is seen.
                let from = self.skeleton.take().filter(|_| self.place.seen && !cx.reduce_motion());
                self.growing = from;
                if self.growing.is_some() {
                    Self::grown(cx);
                }
                (self.picture, self.failure) = (Some((picture, scale)), None);
                Drawing::Ready(())
            }
            Drawing::Failed(reason) => {
                (self.picture, self.failure) = (None, Some(reason.clone().into()));
                Drawing::Failed(reason)
            }
            Drawing::NoRoom => {
                (self.picture, self.failure) = (None, Some(NO_ROOM.into()));
                Drawing::NoRoom
            }
            Drawing::Pending => {
                self.wait(cx);
                Drawing::Pending
            }
        };
    }

    /// The block's width in the steps it is asked in: heights are remembered by it.
    pub(crate) fn step(&self) -> u32 {
        self.width.map_or(0, |width| (f32::from(width) / WIDTH_STEP).ceil() as u32)
    }

    /// The block's place in the window, told while the frame is laid out.
    pub(crate) fn placed(&mut self, width: Pixels, place: Place, store: &Entity<Diagrams>, cx: &mut Context<Self>) {
        if self.width == Some(width) && self.place == place {
            return;
        }
        if self.place.near && !place.near {
            let owner = self.owner;
            self.forget();
            store.update(cx, |d, cx| d.release(owner, cx));
        }
        (self.width, self.place) = (Some(width), place);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::Place;
    use ui_kit::screen_px;

    #[test]
    fn a_tall_block_whose_end_is_near_is_near_wherever_its_top_is() {
        let at = |top: f32, bottom: f32| Place::of(screen_px(top), screen_px(bottom), screen_px(400.0));
        assert!(at(-5000.0, -300.0).near && !at(-5000.0, -300.0).seen);
        assert!(at(-5000.0, 100.0).seen);
        assert!(!at(-5000.0, -500.0).near);
        assert!(at(700.0, 900.0).near && !at(900.0, 1000.0).near);
    }
}
