//! The screen an agent may open to show the user their stored secrets. It fills nothing.

use std::sync::Arc;

use fugue_uiactions::{Screen, UiModule};

struct SecretScreens;

impl UiModule for SecretScreens {
    fn id(&self) -> &'static str {
        "secrets"
    }

    fn screens(&self) -> Vec<Screen> {
        vec![Screen::new("secrets.list", "Secrets")]
    }
}

pub(crate) fn ui_module() -> Arc<dyn UiModule> {
    Arc::new(SecretScreens)
}
