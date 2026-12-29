//! A closed ```` ```mermaid ```` block (FUG-701): its picture, or its code, chosen with the switch in its header. While
//! the picture is being drawn a skeleton stands at the block's height, after 100 ms so that a quick one does not flash
//! it. A source that cannot be drawn shows its code and one reason. The drawing and what is kept of it:
//! `fugue_store::Diagrams`.

use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    canvas, div, img, AnyElement, App, Context, Entity, ImageSource, ObjectFit, Pixels, RenderImage, Role, SharedString, Subscription,
    Window,
};
use gpui_component::skeleton::Skeleton;
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{diagrams, DiagramLook, Diagrams, Drawing};
use ui_kit::{change_height, px, screen_px, SegmentedTabs, TabItem, Tokens, LINE_CAPTION, TEXT_CAPTION};

use crate::code_copy;
use crate::diagram_viewer;

/// A picture that comes sooner than this replaces the code with no skeleton between.
const SKELETON_AFTER: Duration = Duration::from_millis(100);
/// Widths are asked in steps, so that a window being resized does not draw at every pixel.
const WIDTH_STEP: f32 = 64.0;
/// The height of the skeleton: what the code block had, within these (design pixels).
const SKELETON_MIN: f32 = 80.0;
const SKELETON_MAX: f32 = 360.0;
const CODE_LINE: f32 = 20.0;
const PAD: f32 = 12.0;

/// Whether anything draws diagrams here.
pub fn drawn(cx: &App) -> bool {
    diagrams(cx).is_some()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Diagram,
    Code,
}

struct Block {
    owner: u64,
    /// The room the block has for a picture.
    width: Option<Pixels>,
    /// The last picture shown: it stays while another colour or width is drawn.
    last: Option<(Arc<RenderImage>, f32)>,
    /// 100 ms passed without a picture.
    waited: bool,
    timer: bool,
    /// The skeleton was shown, so the picture grows out of its height.
    had_skeleton: Option<f32>,
    _observe: Subscription,
}

impl Block {
    fn new(store: &Entity<Diagrams>, cx: &mut Context<Self>) -> Self {
        let owner = store.update(cx, |d, _| d.owner());
        let held = store.clone();
        cx.on_release(move |this, cx| held.update(cx, |d, _| d.release(this.owner))).detach();
        let _observe = cx.observe(store, |_, _, cx| cx.notify());
        let width = store.read(cx).room().map(screen_px);
        Self { owner, width, last: None, waited: false, timer: false, had_skeleton: None, _observe }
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

/// The size a picture is shown at in `width`: its own size on this display, never larger.
fn shown_size(picture: &RenderImage, width: Pixels, scale: f32) -> (Pixels, Pixels) {
    let size = picture.size(0);
    let (natural, tall) = (size.width.0 as f32 / scale, size.height.0 as f32 / scale);
    let shown = natural.min(f32::from(width));
    (screen_px(shown), screen_px(tall * shown / natural.max(1.0)))
}

fn skeleton_height(code: &str) -> f32 {
    (code.lines().count() as f32 * CODE_LINE).clamp(SKELETON_MIN, SKELETON_MAX)
}

/// The switch between the picture and the source, always in the header.
fn switch(block: &SharedString, side: Side, failure: Option<&str>, store: &Entity<Diagrams>) -> AnyElement {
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
        store.update(cx, |d, cx| d.show_code(&key, *chosen == Side::Code, cx));
    })
    .into_any_element()
}

/// One block. `code_view` is the code as any block shows it, `copy` its language and copy button.
pub fn block(
    id: SharedString,
    code: SharedString,
    copy: AnyElement,
    code_view: AnyElement,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let Some(store) = diagrams(cx) else { return code_view };
    let state = window.use_keyed_state(id.clone(), cx, {
        let store = store.clone();
        move |_, cx| Block::new(&store, cx)
    });
    let scale = window.scale_factor();
    let look = look(cx);
    let drawing = match state.read(cx).width {
        Some(width) => {
            let asked = (f32::from(width) * scale / WIDTH_STEP).ceil() * WIDTH_STEP;
            let owner = state.read(cx).owner;
            store.update(cx, |d, cx| d.want(owner, &code, look, asked as u32, scale, cx))
        }
        None => Drawing::Pending,
    };
    let failure = match &drawing {
        Drawing::Failed(reason) => Some(reason.clone()),
        _ => None,
    };
    state.update(cx, |block, cx| match &drawing {
        Drawing::Ready(picture) => block.last = Some((picture.clone(), scale)),
        Drawing::Pending => block.wait(cx),
        Drawing::Failed(_) => block.last = None,
    });
    let side = if store.read(cx).shows_code(&id) || failure.is_some() { Side::Code } else { Side::Diagram };
    let t = Tokens::of(cx);
    let header = h_flex()
        .w_full()
        .min_w_0()
        .gap_2()
        .px_2()
        .pt_2()
        .justify_between()
        .items_center()
        .child(switch(&id, side, failure.as_deref(), &store))
        .child(copy);
    let reason = failure.map(|reason| {
        let line = div().id(SharedString::from(format!("{id}:reason"))).role(Role::Status).px_3().pt_1();
        line.text_size(px(TEXT_CAPTION)).line_height(px(LINE_CAPTION)).text_color(t.fg_muted).child(SharedString::from(reason))
    });
    // The room is measured whichever side shows, so the picture is there when it is chosen.
    let (held, kept) = (state.clone(), store.clone());
    let measure = canvas(
        move |bounds, _, cx| {
            let room = (bounds.size.width - ui_kit::px(2.0 * PAD)).max(screen_px(1.0));
            kept.update(cx, |d, _| d.keep_room(f32::from(room)));
            held.update(cx, |block, cx| {
                if block.width != Some(room) {
                    block.width = Some(room);
                    cx.notify();
                }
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
    let (last, room, waited, from) = (block.last.clone(), block.width, block.waited, block.had_skeleton);
    if let (Some((picture, scale)), Some(room)) = (last, room) {
        let (width, height) = shown_size(&picture, room, scale);
        // In design pixels, as `px` takes them.
        store.update(cx, |d, _| d.keep_height(code, f32::from(height) / ui_kit::scale()));
        let image = img(ImageSource::Render(picture.clone())).w(width).h(height).object_fit(ObjectFit::Contain);
        let source = code.clone();
        let area = div()
            .id(SharedString::from(format!("{id}:picture")))
            .role(Role::Button)
            .aria_label("Open the diagram")
            .tab_index(0)
            .cursor_pointer()
            .w_full()
            .flex()
            .justify_center()
            .p(ui_kit::px(PAD))
            .on_click(move |_, window, cx| diagram_viewer::open(source.clone(), picture.clone(), scale, window, cx))
            .child(image);
        // Only a picture that took a skeleton's place moves, and not under reduced motion.
        return match from.filter(|_| !cx.reduce_motion()) {
            Some(from) => {
                let to = height + ui_kit::px(2.0 * PAD);
                change_height(area, SharedString::from(format!("{id}:grow")), screen_px(from), to, Duration::from_millis(160))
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
    state.update(cx, |block, _| block.had_skeleton = Some(f32::from(px(height + 2.0 * PAD))));
    let skeleton = match cx.reduce_motion() {
        true => div().w_full().h(px(height)).rounded(cx.theme().radius).bg(Tokens::of(cx).fill_soft).into_any_element(),
        false => Skeleton::new().w_full().h(px(height)).into_any_element(),
    };
    div().w_full().p(ui_kit::px(PAD)).child(skeleton).into_any_element()
}
