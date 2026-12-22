//! The session module.
//!
//! Purpose: the session views.
//! Owner: the session module.
//! Callers: fugue-app.

use gpui::{div, Pixels};
use ui_kit::{px, screen_px};

fn sizes() -> (Pixels, Pixels) {
    (px(13.0), screen_px(960.0))
}
