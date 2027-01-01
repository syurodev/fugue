//! A closed ```` ```mermaid ```` block (FUG-701): its picture, or its code, chosen with the switch in its header. While
//! the picture is being drawn a skeleton stands at the block's height, after 100 ms so that a quick one does not flash
//! it. A source that cannot be drawn shows its code and one reason. The drawing and what is kept of it:
//! `fugue_store::Diagrams`.

use gpui::prelude::*;
use gpui::{canvas, div, img, AnyElement, App, Entity, ImageSource, ObjectFit, Role, SharedString, Window};
use gpui_component::skeleton::Skeleton;
use gpui_component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{diagrams, DiagramLook, Diagrams, Drawing};
use ui_kit::{
    change_height, h_scroll, px, screen_px, SegmentedTabs, TabItem, Tokens, DIAGRAM_SERIES, DIAGRAM_TAG_TEXT, LINE_CAPTION, RADIUS_SM,
    TEXT_CAPTION,
};

use crate::code_copy;
use crate::diagram_block::{Block, Place};
use crate::diagram_size::shown_size;
use crate::diagram_viewer;
use crate::HoldFn;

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
    let background = blend(theme.muted, blend(t.canvas_bg, [0; 3]));
    DiagramLook {
        dark: theme.mode.is_dark(),
        background,
        text: blend(t.fg, background),
        muted: blend(t.fg_muted, background),
        node: blend(t.fg.opacity(0.07), background),
        border: blend(t.fg.opacity(0.35), background),
        line: blend(t.fg_muted, background),
        note: blend(t.status_warning.opacity(0.18), background),
        tag: DIAGRAM_TAG_TEXT,
        series: DIAGRAM_SERIES,
    }
}

fn skeleton_height(code: &str) -> f32 {
    (code.lines().count() as f32 * CODE_LINE).clamp(SKELETON_MIN, SKELETON_MAX)
}

/// The switch between the picture and the source, always in the header.
fn switch(block: &SharedString, side: Side, failure: Option<&SharedString>, hold: HoldFn, store: &Entity<Diagrams>) -> AnyElement {
    let diagram = TabItem::new(Side::Diagram, SharedString::from(format!("{block}:diagram")), "Show diagram")
        .icon(Lucide::Image)
        .icon_only()
        .disabled(failure.is_some())
        .tooltip(failure.map_or_else(|| "Show diagram".into(), SharedString::clone));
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
    let failure = state.read(cx).failure.clone();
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
        .child(switch(&id, side, failure.as_ref(), hold, &store))
        .child(copy);
    let reason = failure.map(|reason| {
        let line = div().id(SharedString::from(format!("{id}:reason"))).role(Role::Status).px_3().pt_1();
        line.text_size(px(TEXT_CAPTION)).line_height(px(LINE_CAPTION)).text_color(t.fg_muted).child(reason)
    });
    // Over the whole card, whichever side shows: the picture is there when it is chosen, and whether the block is near
    // goes by all of it, so that what a near block shows cannot move it out of being near.
    let (held, kept) = (state.clone(), store.clone());
    let measure = canvas(
        move |bounds, window, cx| {
            let width = (bounds.size.width - ui_kit::px(2.0 * PAD)).max(screen_px(1.0));
            let place = Place::of(bounds.origin.y, bounds.origin.y + bounds.size.height, window.viewport_size().height);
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
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    let body = match side {
        Side::Code => code_view,
        Side::Diagram => picture_or_wait(&id, &code, code_view, &state, &store, !ui_kit::motion_off(window, cx), cx),
    };
    let content = v_flex().w_full().min_w_0().child(header).children(reason).child(body);
    code_copy::card(cx).child(content).child(measure).into_any_element()
}

/// The height the picture is growing from. Shown without motion, it is at its height and has nothing left to grow.
fn grows_from(block: &Entity<Block>, moving: bool, cx: &mut App) -> Option<f32> {
    if !moving {
        block.update(cx, |block, _| block.growing = None);
    }
    block.read(cx).growing
}

fn picture_or_wait(
    id: &SharedString,
    code: &SharedString,
    code_view: AnyElement,
    state: &Entity<Block>,
    store: &Entity<Diagrams>,
    moving: bool,
    cx: &mut App,
) -> AnyElement {
    let growing = grows_from(state, moving, cx);
    let block = state.read(cx);
    let (picture, width, waited) = (block.picture.clone(), block.width, block.waited);
    // Motion only where it is near and something is coming: a skeleton that moves draws a frame at every refresh.
    let coming = block.place.near && block.answer == Drawing::Pending;
    let scrolled = block.scroll.clone();
    let step = block.step();
    let (ring, soft) = (Tokens::of(cx).row_cursor(), cx.theme().skeleton);
    let drawn = picture.is_some() && width.is_some();
    // Not at its height while a picture is coming: a column keeps none of what stands in for it.
    if !drawn && (picture.is_some() || block.place.near && block.answer == Drawing::Pending) || growing.is_some() {
        ui_kit::mark_unread(cx);
    }
    if let (Some((picture, scale)), Some(room)) = (picture, width) {
        let (width, height) = shown_size(&picture.image, room, scale);
        // In design pixels, as `px` takes them.
        store.update(cx, |d, _| d.keep_height(code, step, f32::from(height) / ui_kit::scale()));
        let image = img(ImageSource::Render(picture.image.clone())).w(width).h(height).object_fit(ObjectFit::Contain);
        let source = code.clone();
        let open =
            std::rc::Rc::new(move |window: &mut Window, cx: &mut App| diagram_viewer::open(source.clone(), picture.clone(), window, cx));
        let button = div()
            .id(SharedString::from(format!("{id}:open")))
            .role(Role::Button)
            .aria_label("Open the diagram")
            .tab_index(0)
            .cursor_pointer()
            .flex_none()
            .rounded(px(RADIUS_SM))
            .border_2()
            .border_color(ring.opacity(0.0))
            .focus_visible(move |s| s.border_color(ring))
            .on_click(move |_, window, cx| open(window, cx))
            .on_key_down(ui_kit::keep_activation)
            .child(image);
        // In the middle when it fits; scrolled sideways, as long code lines are, when it does not.
        let line = div().flex().justify_center().p(ui_kit::px(PAD - 2.0)).child(button);
        let scroll = h_scroll(SharedString::from(format!("{id}:scroll")), line).handle(scrolled);
        let area = div().id(SharedString::from(format!("{id}:picture"))).w_full().min_w_0().child(scroll);
        return match growing {
            Some(from) => {
                let to = height + ui_kit::px(2.0 * PAD);
                change_height(area, SharedString::from(format!("{id}:grow")), screen_px(from), to)
            }
            None => area.into_any_element(),
        };
    }
    if !waited {
        // A source drawn before keeps its picture's height while it is drawn again: no code, no jump.
        return match store.read(cx).height(code, step) {
            Some(height) => div().w_full().h(px(height + 2.0 * PAD)).into_any_element(),
            None => code_view,
        };
    }
    let height = store.read(cx).height(code, step).unwrap_or_else(|| skeleton_height(code));
    state.update(cx, |block, _| block.skeleton = Some(f32::from(px(height + 2.0 * PAD))));
    let still = || div().debug_selector(|| "diagram-still".into()).w_full().h(px(height)).rounded(cx.theme().radius).bg(soft);
    let skeleton = match coming && moving {
        true => div().debug_selector(|| "diagram-skeleton".into()).child(Skeleton::new().w_full().h(px(height))).into_any_element(),
        false => still().into_any_element(),
    };
    div().w_full().p(ui_kit::px(PAD)).child(skeleton).into_any_element()
}

#[cfg(test)]
#[path = "diagram_view_tests.rs"]
pub(crate) mod tests;
