//! The interface scale (the `ui_scale` preference, FUG-572): one factor that every size in the client goes through.
//!
//! Purpose: a size is written in design pixels, the size it has at 100 percent, and `px` turns it into the pixels to
//! draw. The Kit's theme font size is scaled with it, so the rem-based helpers (`p_2`, `gap_1`, `h_8`) and the Kit's
//! own components follow. Only window geometry (`screen_px`) is not scaled.
//! Owner: the Kit layer.
//! Callers: every crate that draws.

use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{App, Pixels};
use gpui_component::Theme;

/// The bits of the `f32` factor. One per process: every window wears the same size.
static SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000);

/// The factor in force, 1.0 at 100 percent.
pub fn scale() -> f32 {
    f32::from_bits(SCALE.load(Ordering::Relaxed))
}

/// A length given in design pixels, at the scale in force. Call it where the value is drawn or measured; a value
/// kept from an earlier call is at the earlier scale.
pub fn px(design: f32) -> Pixels {
    gpui::px(design * scale())
}

/// A length of the screen itself, for window bounds, which do not zoom with their content.
pub fn screen_px(value: f32) -> Pixels {
    gpui::px(value)
}

/// Changes the scale of every window.
pub fn set_scale(factor: f32, cx: &mut App) {
    if factor.to_bits() == SCALE.swap(factor.to_bits(), Ordering::Relaxed) {
        return;
    }
    let mode = Theme::global(cx).mode;
    crate::theme::apply(mode, cx);
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use super::*;

    // No test changes the factor: it is shared by every test of the process.
    #[test]
    fn at_the_default_scale_a_design_pixel_is_a_pixel() {
        assert_eq!(scale(), 1.0);
        assert_eq!(px(13.0), gpui::px(13.0));
        assert_eq!(screen_px(13.0), gpui::px(13.0));
    }
}
