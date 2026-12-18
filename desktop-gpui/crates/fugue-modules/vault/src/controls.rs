//! The one place the vault module builds a Kit input or button, so every control shares one size and a later
//! switch to the Kit's control helpers (FUG-401) is a change to this file and nothing else. No view tunes a
//! height or a radius on a control.

use gpui::Entity;
use gpui_component::button::Button;
use gpui_component::input::{Input, InputState};
use gpui_component::{Sizable as _, Size};

/// A text input of the module's control size.
pub fn vault_input(state: &Entity<InputState>) -> Input {
    Input::new(state).with_size(Size::Medium)
}

/// A button of the module's control size. The caller picks the variant (`primary`, `secondary`, `ghost`, `danger`).
pub fn vault_button(id: impl Into<gpui::ElementId>) -> Button {
    Button::new(id).with_size(Size::Medium)
}
