//! The Fugue GPUI Kit layer: the theme tokens, the bundled fonts and the shared widgets.
//!
//! Purpose: the one place that holds colour values, plus the builders every module draws with.
//! Owner: the Kit layer (FUG-389).
//! Callers: `fugue-module-session`, `fugue-app`.

mod fonts;
mod theme;
mod widgets;

pub use fonts::load_fonts;
pub use theme::{apply, Tokens, Tone, RADIUS_ISLAND, RADIUS_MD, RADIUS_SM};
pub use widgets::{icon_button, island, lucide, no_click, pill, ICON_MD, ICON_SM};
