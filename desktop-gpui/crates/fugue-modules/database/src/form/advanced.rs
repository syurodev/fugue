//! The Advanced tab: the columns whose values are masked for agents.

use gpui::AnyElement;
use ui_kit::{form_textarea, ControlSize, FormField};

use super::Form;
use crate::fields::Field;

impl Form {
    pub(super) fn advanced(&mut self) -> AnyElement {
        let area = form_textarea(&self.inputs.sensitive, ControlSize::Default).aria_label("Sensitive Columns").disabled(self.draft.saving);
        let field = FormField::new("Sensitive Columns", area)
            .help("One schema.table.column a line, with * for any run of characters. Agents see these columns masked.")
            .error(self.error(Field::Sensitive));
        self.at(Field::Sensitive, field)
    }
}
