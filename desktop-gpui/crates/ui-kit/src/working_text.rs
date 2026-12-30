//! The words that say an agent is working (ui-kit §3.7): the Kit's shimmer on one title, still text otherwise.

use gpui::prelude::*;
use gpui::{AnyElement, ElementId, SharedString};
use gpui_component::shimmer::ShimmerText;

/// `text` in the parent's type, shimmering while `working`. `id` keeps the sweep going when the words change. The Kit
/// draws still text and asks for no frame under reduced motion.
pub fn working_text(id: impl Into<ElementId>, text: impl Into<SharedString>, working: bool) -> AnyElement {
    let text = text.into();
    if working {
        ShimmerText::new(text).id(id).into_any_element()
    } else {
        text.into_any_element()
    }
}
