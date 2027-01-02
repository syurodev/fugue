//! The draft shown in the inputs and selects. One function does it, so that no field can show something else
//! than what is saved and tested. `set_value` tells nobody, so this changes nothing in the draft. A secret input
//! is only ever emptied here, when the draft's rules dropped its secret.

use gpui::{Context, Entity, Window};
use gpui_component::input::InputState;

use super::inputs::{is_blank, set_text, Choices, CUSTOM};
use super::Form;
use crate::draft::Draft;
use crate::secret_state::SecretKind;
use crate::words::ENV_PRESETS;

/// The value of the environment drop-down for a label.
fn env_value(draft: &Draft, custom: bool) -> Option<String> {
    let label = draft.env_label.as_str();
    match label {
        _ if custom => Some(CUSTOM.to_owned()),
        "" => None,
        _ if ENV_PRESETS.contains(&label) => Some(label.to_owned()),
        _ => Some(CUSTOM.to_owned()),
    }
}

fn choose(select: &Entity<Choices>, value: Option<String>, window: &mut Window, cx: &mut Context<Form>) {
    if select.read(cx).selected_value() == value.as_ref() {
        return;
    }
    select.update(cx, |select, cx| match value {
        Some(value) => select.set_selected_value(&value, window, cx),
        None => select.set_selected_index(None, window, cx),
    });
}

impl Form {
    /// `before` is the draft as it was before the change that is to be shown, or nothing to show it all.
    pub(super) fn sync_inputs(&mut self, before: Option<&Draft>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(before) = before {
            let password = (before.password_typed && !self.draft.password_typed, SecretKind::Password, self.inputs.password.clone());
            let key = before.key_password_typed && !self.draft.key_password_typed;
            for (dropped, which, input) in [password, (key, SecretKind::KeyPassword, self.inputs.key_password.clone())] {
                if dropped && !is_blank(&input, cx) {
                    self.empty_secret(which, window, cx);
                }
            }
        }
        let draft = self.draft.clone();
        let custom = if self.custom_label { draft.env_label.as_str() } else { "" };
        let texts: [(&Entity<InputState>, &str); 6] = [
            (&self.inputs.name, &draft.name),
            (&self.inputs.host, &draft.host),
            (&self.inputs.port, &draft.port),
            (&self.inputs.user, &draft.user),
            (&self.inputs.database, &draft.database),
            (&self.inputs.custom_label, custom),
        ];
        let texts = texts.map(|(input, text)| (input.clone(), text.to_owned()));
        for (input, text) in texts {
            // An input being typed in holds the draft's text already, and keeps its cursor.
            if input.read(cx).value() != text.as_str() {
                set_text(&input, &text, window, cx);
            }
        }
        if before.is_none() {
            set_text(&self.inputs.pattern.clone(), "", window, cx);
        }
        for (area, text) in [(self.inputs.comment.clone(), &draft.comment), (self.inputs.sensitive.clone(), &draft.sensitive)] {
            if area.read(cx).value() != text.as_str() {
                area.update(cx, |area, cx| area.set_value(text.clone(), window, cx));
            }
        }
        let paths = [(&self.inputs.ca, &draft.ca_path), (&self.inputs.cert, &draft.cert_path), (&self.inputs.key, &draft.key_path)];
        for (path, text) in paths.map(|(path, text)| (path.clone(), text.clone())) {
            if path.read(cx).value(cx) != text {
                path.update(cx, |path, cx| path.set_value(text, window, cx));
            }
        }
        // The URL's input holds what the user is pasting until the draft's URL changes: a read one, or none.
        if before.is_none_or(|before| before.url != draft.url) {
            self.show_url(window, cx);
        }
        self.sync_selects(window, cx);
    }

    /// Puts the draft's URL into its input. A read URL has no password in it, so it can be seen.
    pub(super) fn show_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (url, text) = (self.inputs.url.clone(), self.draft.url.clone());
        set_text(&url, &text, window, cx);
        url.update(cx, |input, cx| input.set_masked(text.is_empty(), window, cx));
    }

    /// The drop-downs and the placeholders follow the draft.
    pub(super) fn sync_selects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let env = env_value(&self.draft, self.custom_label);
        choose(&self.inputs.env.clone(), env, window, cx);
        choose(&self.inputs.ssl.clone(), Some(format!("{:?}", self.draft.ssl_mode)), window, cx);
        // "Stored" would say it is used where a fill takes it away.
        let (password_gone, key_gone) = self.drops_now(cx);
        let stored = |has: bool, gone: bool| if has && !gone { "Stored" } else { "" };
        let password = stored(self.draft.has_password, self.draft.clear_password || password_gone);
        let key = stored(self.draft.has_key_password, self.draft.clear_key_password || key_gone);
        self.inputs.password.clone().update(cx, |input, cx| input.set_placeholder(password, window, cx));
        self.inputs.key_password.clone().update(cx, |input, cx| input.set_placeholder(key, window, cx));
        self.sync_ssh(window, cx);
    }
}
