//! The Advanced tab: the columns whose values are masked for agents.

use gpui::prelude::*;
use gpui::{AnyElement, Context};
use ui_kit::{textarea, ControlSize, FormField};

use super::Form;
use crate::fields::Field;

impl Form {
    pub(super) fn advanced(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let area = textarea(&self.inputs.sensitive, ControlSize::Default).aria_label("Sensitive Columns");
        FormField::new("Sensitive Columns", area)
            .help("One schema.table.column a line, with * for any run of characters. Agents see these columns masked.")
            .error(self.error(Field::Sensitive, cx))
            .into_any_element()
    }
}
