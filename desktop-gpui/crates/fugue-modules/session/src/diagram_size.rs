//! How large a diagram's picture is shown in its block (FUG-701).

use gpui::{Pixels, RenderImage};

use ui_kit::{px, screen_px};

use crate::diagram_block::{INLINE_MAX_H, WIDTH_STEP};

/// How much of its size a drawn picture of `natural` width and `tall` height is shown at. One drawn wider than the room
/// by more than a width step was kept readable by the child ([`INLINE_LEAST`]): it is not shrunk again, it scrolls.
fn shown_fit(natural: f32, tall: f32, room: f32, step: f32, most_tall: f32) -> f32 {
    let across = if natural > room + step { 1.0 } else { room / natural };
    across.min(most_tall / tall).min(1.0)
}

/// The size a picture is shown at: its own size on this display, within the inline height and, unless it would not be
/// readable, the width there is.
pub(crate) fn shown_size(picture: &RenderImage, width: Pixels, scale: f32) -> (Pixels, Pixels) {
    let size = picture.size(0);
    let (natural, tall) = ((size.width.0 as f32 / scale).max(1.0), (size.height.0 as f32 / scale).max(1.0));
    let fit = shown_fit(natural, tall, f32::from(width), WIDTH_STEP / scale, f32::from(px(INLINE_MAX_H)));
    (screen_px(natural * fit), screen_px(tall * fit))
}

#[cfg(test)]
mod tests {
    use super::shown_fit;

    #[test]
    fn a_picture_fits_the_room_unless_it_was_kept_wide_to_be_read() {
        // Its own size when it fits, and shrunk by the little a width step adds.
        assert_eq!(shown_fit(300.0, 100.0, 600.0, 64.0, 640.0), 1.0);
        assert_eq!(shown_fit(640.0, 100.0, 600.0, 64.0, 640.0), 600.0 / 640.0);
        // Drawn wider on purpose: as it is. The height still holds it.
        assert_eq!(shown_fit(2000.0, 100.0, 600.0, 64.0, 640.0), 1.0);
        assert_eq!(shown_fit(2000.0, 1280.0, 600.0, 64.0, 640.0), 0.5);
    }
}
