//! A closed ```` ```mermaid ```` block (FUG-701): its picture, or its code, chosen with the switch in its header. While
//! the picture is being drawn a skeleton stands at the block's height, after 100 ms so that a quick one does not flash
//! it. A source that cannot be drawn shows its code and one reason. The drawing and what is kept of it:
//! `fugue_store::Diagrams`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    canvas, div, img, AnyElement, App, Context, Entity, ImageSource, ObjectFit, Pixels, RenderImage, Role, SharedString, Subscription,
    Window,
};
use gpui_component::skeleton::Skeleton;
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{diagrams, DiagramKey, DiagramLook, DiagramRoom, Diagrams, Drawing};
use ui_kit::{change_height, px, screen_px, SegmentedTabs, TabItem, Tokens, HEIGHT_TIME, LINE_CAPTION, RADIUS_SM, TEXT_CAPTION};

use crate::code_copy;
use crate::diagram_viewer;
use crate::trow::HoldFn;

/// A picture that comes sooner than this replaces the code with no skeleton between.
const SKELETON_AFTER: Duration = Duration::from_millis(100);
/// Widths are asked in steps, so that a window being resized does not draw at every pixel.
const WIDTH_STEP: f32 = 64.0;
/// The height of the skeleton: what the code block had, within these (design pixels).
const SKELETON_MIN: f32 = 80.0;
const SKELETON_MAX: f32 = 360.0;
const CODE_LINE: f32 = 20.0;
const PAD: f32 = 12.0;
/// The most an inline picture is high (design pixels); the zoom view shows the rest.
const INLINE_MAX_H: f32 = 640.0;
const NO_ROOM: &str = "Too many diagrams on screen to draw this one.";

/// Whether anything draws diagrams here.
pub fn drawn(cx: &App) -> bool {
    diagrams(cx).is_some()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Diagram,
    Code,
}

/// Where a block is: what is drawn for it, and in what order, goes by this.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Place {
    /// In view or within a window's height of it.
    near: bool,
    seen: bool,
}

struct Block {
    owner: u64,
    /// The room the block has for a picture.
    width: Option<Pixels>,
    place: Place,
    /// What was last asked for, with the count of pictures let go at that moment, and what came of it. A block asks
    /// again only when this changes or while the answer is pending.
    asked: Option<(DiagramKey, u64)>,
    answer: Drawing<()>,
    /// The picture shown, with the window's scale it was drawn for: it stays while another colour or size is drawn.
    picture: Option<(Arc<RenderImage>, f32)>,
    /// The vault's locks before the picture was taken.
    generation: u64,
    /// 100 ms passed without a picture.
    waited: bool,
    timer: bool,
    /// The height of the skeleton that was shown, until the picture has grown out of it.
    skeleton: Option<f32>,
    growing: Option<(f32, Instant)>,
    _observe: Subscription,
}

impl Block {
    fn new(store: &Entity<Diagrams>, cx: &mut Context<Self>) -> Self {
        let owner = store.update(cx, |d, _| d.owner());
        let held = store.clone();
        cx.on_release(move |this, cx| held.update(cx, |d, cx| d.release(this.owner, cx))).detach();
        let _observe = cx.observe(store, |_, _, cx| cx.notify());
        let store = store.read(cx);
        let width = store.width().map(screen_px);
        let generation = store.generation();
        let place = Place { near: width.is_some(), seen: false };
        let (asked, answer, picture, timer, waited) = (None, Drawing::Pending, None, false, false);
        Self { owner, width, place, asked, answer, picture, generation, waited, timer, skeleton: None, growing: None, _observe }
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

    /// Shows nothing and asks for nothing: what it shows next is asked for anew.
    fn forget(&mut self) {
        (self.picture, self.asked, self.answer, self.skeleton, self.growing) = (None, None, Drawing::Pending, None, None);
    }

    /// Asks the store for this block's picture if there is something new to ask, and takes the answer.
    fn ask(&mut self, code: &SharedString, look: DiagramLook, scale: f32, store: &Entity<Diagrams>, cx: &mut Context<Self>) {
        let (generation, freed) = (store.read(cx).generation(), store.read(cx).freed());
        if generation != self.generation {
            self.forget();
            self.generation = generation;
        }
        let Some(width) = self.width.filter(|_| self.place.near) else { return };
        let room = DiagramRoom {
            width: ((f32::from(width) * scale / WIDTH_STEP).ceil() * WIDTH_STEP) as u32,
            height: (f32::from(px(INLINE_MAX_H)) * scale) as u32,
            scale: scale * ui_kit::scale(),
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
                self.growing = from.map(|from| (from, Instant::now()));
                self.picture = Some((picture, scale));
                Drawing::Ready(())
            }
            Drawing::Failed(reason) => {
                self.picture = None;
                Drawing::Failed(reason)
            }
            Drawing::NoRoom => {
                self.picture = None;
                Drawing::NoRoom
            }
            Drawing::Pending => {
                self.wait(cx);
                Drawing::Pending
            }
        };
    }

    /// The block's place in the window, told while the frame is laid out.
    fn placed(&mut self, width: Pixels, place: Place, store: &Entity<Diagrams>, cx: &mut Context<Self>) {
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

fn channel(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// `over` as it looks on `under`: a picture takes no transparency from the theme.
fn blend(over: gpui::Hsla, under: [u8; 3]) -> [u8; 3] {
    let top = over.to_rgb();
    let mix = |t: f32, u: u8| channel(t * top.a + f32::from(u) / 255.0 * (1.0 - top.a));
    [mix(top.r, under[0]), mix(top.g, under[1]), mix(top.b, under[2])]
}

/// The picture's colours, from the theme: it sits on the code block's fill.
pub(crate) fn look(cx: &App) -> DiagramLook {
    let t = Tokens::of(cx);
    let theme = cx.theme();
    let background = blend(theme.muted, blend(t.surface_base, [0; 3]));
    DiagramLook {
        dark: theme.mode.is_dark(),
        background,
        text: blend(t.fg, background),
        muted: blend(t.fg_muted, background),
        node: blend(t.fg.opacity(0.07), background),
        border: blend(t.fg.opacity(0.35), background),
        line: blend(t.fg_muted, background),
        note: blend(t.status_warning.opacity(0.18), background),
    }
}

/// The size a picture is shown at: its own size on this display, within the width there is and the inline height.
fn shown_size(picture: &RenderImage, width: Pixels, scale: f32) -> (Pixels, Pixels) {
    let size = picture.size(0);
    let (natural, tall) = ((size.width.0 as f32 / scale).max(1.0), (size.height.0 as f32 / scale).max(1.0));
    let fit = (f32::from(width) / natural).min(f32::from(px(INLINE_MAX_H)) / tall).min(1.0);
    (screen_px(natural * fit), screen_px(tall * fit))
}

fn skeleton_height(code: &str) -> f32 {
    (code.lines().count() as f32 * CODE_LINE).clamp(SKELETON_MIN, SKELETON_MAX)
}

/// The switch between the picture and the source, always in the header.
fn switch(block: &SharedString, side: Side, failure: Option<&str>, hold: HoldFn, store: &Entity<Diagrams>) -> AnyElement {
    let diagram = TabItem::new(Side::Diagram, SharedString::from(format!("{block}:diagram")), "Show diagram")
        .icon(Lucide::Image)
        .icon_only()
        .disabled(failure.is_some())
        .tooltip(failure.map_or_else(|| "Show diagram".to_owned(), str::to_owned));
    let code = TabItem::new(Side::Code, SharedString::from(format!("{block}:code")), "Show code")
        .icon(Lucide::Code)
        .icon_only()
        .tooltip("Show code");
    let (store, key) = (store.clone(), block.clone());
    SegmentedTabs::new(SharedString::from(format!("{block}:switch")), [diagram, code], side, move |chosen, _, cx| {
        // The row's height changes with the side: the list keeps the reader where they are.
        hold(cx);
        store.update(cx, |d, cx| d.show_code(&key, *chosen == Side::Code, cx));
    })
    .into_any_element()
}

/// One block. `code_view` is the code as any block shows it, `copy` its language and copy button, `hold` what keeps
/// the reader's place in the list.
pub fn block(
    id: SharedString,
    code: SharedString,
    copy: AnyElement,
    code_view: AnyElement,
    hold: HoldFn,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let Some(store) = diagrams(cx) else { return code_view };
    let state = window.use_keyed_state(id.clone(), cx, {
        let store = store.clone();
        move |_, cx| Block::new(&store, cx)
    });
    let (scale, look) = (window.scale_factor(), look(cx));
    state.update(cx, |block, cx| block.ask(&code, look, scale, &store, cx));
    let failure = match &state.read(cx).answer {
        Drawing::Failed(reason) => Some(reason.clone()),
        Drawing::NoRoom => Some(NO_ROOM.to_owned()),
        _ => None,
    };
    let side = if store.read(cx).shows_code(&id) || failure.is_some() { Side::Code } else { Side::Diagram };
    if side == Side::Code {
        // Back from the code, the picture is there: nothing grows again.
        state.update(cx, |block, _| (block.skeleton, block.growing) = (None, None));
    }
    let t = Tokens::of(cx);
    let header = h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .px_2()
        .pt_2()
        .justify_between()
        .items_center()
        .child(switch(&id, side, failure.as_deref(), hold, &store))
        .child(copy);
    let reason = failure.map(|reason| {
        let line = div().id(SharedString::from(format!("{id}:reason"))).role(Role::Status).px_3().pt_1();
        line.text_size(px(TEXT_CAPTION)).line_height(px(LINE_CAPTION)).text_color(t.fg_muted).child(SharedString::from(reason))
    });
    // The room is measured whichever side shows, so the picture is there when it is chosen.
    let (held, kept) = (state.clone(), store.clone());
    let measure = canvas(
        move |bounds, window, cx| {
            let width = (bounds.size.width - ui_kit::px(2.0 * PAD)).max(screen_px(1.0));
            let (view, top) = (window.viewport_size().height, bounds.origin.y);
            let tall = px(INLINE_MAX_H);
            let place = Place { near: top < view * 2.0 && top + tall > view * -1.0, seen: top < view && top + tall > screen_px(0.0) };
            let block = held.read(cx);
            if block.width == Some(width) && block.place == place {
                return;
            }
            // Once the frame is done: a change told while it is laid out is lost.
            let (held, kept) = (held.clone(), kept.clone());
            cx.defer(move |cx| {
                kept.update(cx, |d, _| d.keep_width(f32::from(width)));
                held.update(cx, |block, cx| block.placed(width, place, &kept, cx));
            });
        },
        |_, _, _, _| {},
    )
    .w_full()
    .h(screen_px(0.0));
    let body = match side {
        Side::Code => code_view,
        Side::Diagram => picture_or_wait(&id, &code, code_view, &state, &store, cx),
    };
    code_copy::card(cx).child(v_flex().w_full().min_w_0().child(header).children(reason).child(measure).child(body)).into_any_element()
}

fn picture_or_wait(
    id: &SharedString,
    code: &SharedString,
    code_view: AnyElement,
    state: &Entity<Block>,
    store: &Entity<Diagrams>,
    cx: &mut App,
) -> AnyElement {
    let block = state.read(cx);
    let (picture, width, waited) = (block.picture.clone(), block.width, block.waited);
    let growing = block.growing.filter(|(_, since)| since.elapsed() < HEIGHT_TIME);
    let tokens = Tokens::of(cx);
    let (ring, soft) = (tokens.row_cursor(), tokens.fill_soft);
    if let (Some((picture, scale)), Some(room)) = (picture, width) {
        let (width, height) = shown_size(&picture, room, scale);
        // In design pixels, as `px` takes them.
        store.update(cx, |d, _| d.keep_height(code, f32::from(height) / ui_kit::scale()));
        let image = img(ImageSource::Render(picture.clone())).w(width).h(height).object_fit(ObjectFit::Contain);
        let source = code.clone();
        let open = std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
            diagram_viewer::open(source.clone(), picture.clone(), scale, window, cx)
        });
        let on_key = open.clone();
        let button = div()
            .id(SharedString::from(format!("{id}:open")))
            .role(Role::Button)
            .aria_label("Open the diagram")
            .tab_index(0)
            .cursor_pointer()
            .rounded(px(RADIUS_SM))
            .border_2()
            .border_color(ring.opacity(0.0))
            .focus_visible(move |s| s.border_color(ring))
            .on_click(move |_, window, cx| open(window, cx))
            .on_key_down(move |event, window, cx| {
                let stroke = &event.keystroke;
                if !stroke.modifiers.modified() && matches!(stroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    on_key(window, cx);
                }
            })
            .child(image);
        let area =
            div().id(SharedString::from(format!("{id}:picture"))).w_full().flex().justify_center().p(ui_kit::px(PAD - 2.0)).child(button);
        return match growing {
            Some((from, _)) => {
                let to = height + ui_kit::px(2.0 * PAD);
                change_height(area, SharedString::from(format!("{id}:grow")), screen_px(from), to)
            }
            None => area.into_any_element(),
        };
    }
    if !waited {
        // A source drawn before keeps its picture's height while it is drawn again: no code, no jump.
        return match store.read(cx).height(code) {
            Some(height) => div().w_full().h(px(height + 2.0 * PAD)).into_any_element(),
            None => code_view,
        };
    }
    let height = store.read(cx).height(code).unwrap_or_else(|| skeleton_height(code));
    state.update(cx, |block, _| block.skeleton = Some(f32::from(px(height + 2.0 * PAD))));
    let skeleton = match cx.reduce_motion() {
        true => div().w_full().h(px(height)).rounded(cx.theme().radius).bg(soft).into_any_element(),
        false => Skeleton::new().w_full().h(px(height)).into_any_element(),
    };
    div().w_full().p(ui_kit::px(PAD)).child(skeleton).into_any_element()
}
