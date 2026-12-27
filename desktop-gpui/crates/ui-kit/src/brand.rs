//! The Fugue mark inside the app (FUG-681). `brand/` at the repository root is the only source of the drawing: its bytes
//! are embedded from there, and it is painted as a one-colour mask in [`Tokens::brand`].

use gpui::{svg, App, Styled as _, Svg};

use crate::{px, Tokens};

/// `brand/README.md` gives this drawing to marks of 20 to 47 px.
const SYMBOL: &[u8] = include_bytes!("../../../../brand/svg/fugue-symbol-small.svg");

/// The side of the mark's box, a design size.
const BRAND_MARK: f32 = 36.0;

/// The mark, without the words. The caller keeps half its height free around it (the clear space of `brand/README.md`).
pub fn brand_mark(cx: &App) -> Svg {
    svg().data(SYMBOL).size(px(BRAND_MARK)).flex_none().text_color(Tokens::of(cx).brand)
}

const _: () = assert!(BRAND_MARK >= 20.0 && BRAND_MARK < 48.0, "another drawing of brand/svg is for this size");
