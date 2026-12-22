use gpui::{div, px, Window};
use gpui::{
    div,
    px,
};
use ui_kit::px as scaled;

fn draw() {
    div().text_size(gpui::px(13.0));
    let sizes = [1.0].map(gpui::px);
    let fine = scaled(13.0); // gpui::px in a comment is not code
    let text = "gpui::px";
}
pub(crate) use gpui::px;
pub(super) use gpui::{px, Pixels};
use ::gpui::px;
