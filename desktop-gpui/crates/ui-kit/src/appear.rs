//! Things that come into view by opacity alone (FUG-574): a row or card that arrives in a list, the placeholder of
//! a view that waits for the host, and a surface whose cover goes away (FUG-636).
//!
//! The opacity is worked out from the time since the thing arrived and set on a plain `div` that is always there, so
//! the element tree, and with it focus and element state, is the same during and after the fade. Frames are asked for
//! only while the opacity is below 1; under reduced motion the element is drawn as is. No layout property moves.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{div, App, Div, ElementId, SharedString, Window};
use gpui_component::{v_flex, ActiveTheme as _};

use crate::motion::motion_off;
use crate::px;
use crate::theme::{Tokens, RADIUS_SM, TEXT_SM};

/// How long a view waits for the host before it shows a placeholder, so a fast answer never flashes one.
const PLACEHOLDER_DELAY: Duration = Duration::from_millis(300);
/// The widths of the placeholder's bars.
const BARS: [f32; 3] = [160.0, 200.0, 120.0];
const BAR_H: f32 = 8.0;

/// The opacity `elapsed` after something arrived: 0 through `delay`, then a straight rise over `rise`.
pub fn fade_alpha(elapsed: Duration, delay: Duration, rise: Duration) -> f32 {
    match elapsed.checked_sub(delay) {
        None => 0.0,
        Some(_) if rise.is_zero() => 1.0,
        Some(risen) => (risen.as_secs_f32() / rise.as_secs_f32()).min(1.0),
    }
}

/// The Kit's normal duration, for a surface that fades in.
pub fn fade_time(cx: &App) -> Duration {
    cx.theme().motion_tokens().duration_normal
}

/// `element` as it looks `elapsed` after it arrived. It asks for the next frame while it is still rising.
pub fn appear<E: Styled>(element: E, elapsed: Duration, delay: Duration, rise: Duration, window: &mut Window, cx: &App) -> E {
    let alpha = rising_alpha(elapsed, delay, rise, window, cx);
    if alpha < 1.0 {
        element.opacity(alpha)
    } else {
        element
    }
}

/// `fade_alpha`, or 1 where nothing moves. It asks for the next frame while it is below 1.
fn rising_alpha(elapsed: Duration, delay: Duration, rise: Duration, window: &mut Window, cx: &App) -> f32 {
    let alpha = if motion_off(window, cx) { 1.0 } else { fade_alpha(elapsed, delay, rise) };
    if alpha < 1.0 {
        window.request_animation_frame();
    }
    alpha
}

/// A surface that fades in when what covered it goes away (FUG-636). Its owner says when it is covered and draws the
/// cover in its place; the first `frame` after that starts the fade. One that was never covered shows at once.
///
/// The cover is a panel like the ones it covers, so the surface puts its panels up solid and gives `content` what is
/// on them: a panel that faded in too would show the window's darker ground through it, a dark blink.
#[derive(Default)]
pub struct Reveal {
    covered: bool,
    since: Option<Instant>,
    /// The opacity of the content in this frame, below 1 while it fades in.
    alpha: Option<f32>,
}

impl Reveal {
    /// The cover is drawn instead of the surface. A fade on its way ends with it.
    pub fn cover(&mut self) {
        *self = Self { covered: true, since: None, alpha: None };
    }

    /// Called once a frame, before any `content`. The fade is timed by the executor's clock.
    pub fn frame(&mut self, window: &mut Window, cx: &App) {
        let now = cx.background_executor().now();
        if std::mem::take(&mut self.covered) {
            self.since = Some(now);
        }
        // Shown whole, it has nothing left to fade when motion comes back.
        if motion_off(window, cx) {
            self.since = None;
        }
        let alpha = self.since.map(|since| rising_alpha(now.duration_since(since), Duration::ZERO, fade_time(cx), window, cx));
        self.alpha = alpha.filter(|alpha| *alpha < 1.0);
    }

    /// `element`, something on a panel of the surface, as it looks this frame.
    pub fn content<E: Styled>(&self, element: E) -> E {
        match self.alpha {
            Some(alpha) => element.opacity(alpha),
            None => element,
        }
    }
}

#[derive(Default)]
struct Wait {
    since: Option<Instant>,
    /// It was shown without motion, and does not fade in after that.
    whole: bool,
}

/// What a waiting view shows, after a short delay. It takes its room from the first frame and is unseen until then.
/// The wait is a timer, not an animation, so nothing is drawn again while it runs; the state lives only while the
/// element is drawn, so the next wait starts over.
#[derive(IntoElement)]
pub struct Delayed {
    id: ElementId,
    content: Div,
}

/// `content`, shown only if it is still drawn `PLACEHOLDER_DELAY` from now.
pub fn delayed(id: impl Into<ElementId>, content: Div) -> Delayed {
    Delayed { id: id.into(), content }
}

impl RenderOnce for Delayed {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let wait = window.use_keyed_state(self.id, cx, |_, cx| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PLACEHOLDER_DELAY).await;
                this.update(cx, |wait: &mut Wait, cx| {
                    wait.since = Some(Instant::now());
                    cx.notify();
                })
                .ok();
            })
            .detach();
            Wait::default()
        });
        let Some(since) = wait.read(cx).since else { return self.content.opacity(0.0) };
        if motion_off(window, cx) {
            wait.update(cx, |wait, _| wait.whole = true);
        }
        if wait.read(cx).whole {
            return self.content;
        }
        appear(self.content, since.elapsed(), Duration::ZERO, fade_time(cx), window, cx)
    }
}

/// Still bars over `label`: a placeholder that moves nothing, so a long wait costs no frames.
fn bars(label: SharedString, centered: bool, cx: &App) -> Div {
    let t = Tokens::of(cx);
    let fill = t.fill_soft;
    v_flex()
        .gap_2()
        .when(centered, |el| el.size_full().items_center().justify_center())
        .when(!centered, |el| el.w_full().px_3().py_3())
        .children(BARS.map(|width| div().w(px(width)).max_w_full().h(px(BAR_H)).rounded(px(RADIUS_SM)).bg(fill)))
        .child(div().pt_1().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(label))
}

/// The placeholder of a whole view, in its middle.
pub fn waiting(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App) -> Delayed {
    delayed(id, bars(label.into(), true, cx))
}

/// The placeholder of a list, where its first rows will be.
pub fn waiting_rows(id: impl Into<ElementId>, label: impl Into<SharedString>, cx: &App) -> Delayed {
    delayed(id, bars(label.into(), false, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn nothing_shows_through_the_delay_and_it_ends_opaque() {
        assert_eq!(fade_alpha(ms(0), ms(300), ms(180)), 0.0);
        assert_eq!(fade_alpha(ms(299), ms(300), ms(180)), 0.0);
        assert!((fade_alpha(ms(390), ms(300), ms(180)) - 0.5).abs() < 1e-6);
        assert_eq!(fade_alpha(ms(480), ms(300), ms(180)), 1.0);
        assert_eq!(fade_alpha(ms(5000), ms(300), ms(180)), 1.0);
        assert_eq!(fade_alpha(ms(1), ms(0), ms(0)), 1.0);
    }

    struct Covered(Reveal);

    impl gpui::Render for Covered {
        fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
            self.0.frame(window, cx);
            self.0.content(div())
        }
    }

    #[gpui::test]
    fn a_surface_shown_whole_in_a_window_behind_stays_whole(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        // The test platform opens a window behind.
        let (view, cx) = cx.add_window_view(|_, _| Covered(Reveal::default()));
        view.update(cx, |view, cx| {
            view.0.cover();
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, _| window.activate_window());
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |view, _| view.0.alpha), None);
    }

    struct Waits;

    impl gpui::Render for Waits {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            delayed("wait", div())
        }
    }

    #[gpui::test]
    fn a_placeholder_shown_in_a_window_behind_does_not_fade_in_again(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_component::init);
        let (_, cx) = cx.add_window_view(|_, _| Waits);
        cx.run_until_parked();
        cx.executor().advance_clock(PLACEHOLDER_DELAY);
        cx.run_until_parked();
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.simulate_next_frame(cx);
        });
        cx.run_until_parked();
        assert_eq!(cx.update(|window, cx| window.simulate_next_frame(cx)), 0);
    }
}
