//! Which buttons the composer shows (FUG-578): one button for what Enter does, or Stop while the agent works and there
//! is no text, and a second Stop beside it while there is. The action itself is the host's; this only picks the drawing.

use crate::composer_model::Action;

/// What the primary button is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrimaryButton {
    Send,
    Stop,
    Steer,
    Queue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComposerButtons {
    pub primary: PrimaryButton,
    /// A second Stop, because the primary button is busy with the text.
    pub stop_beside: bool,
}

pub fn composer_buttons(working: bool, has_text: bool, action: Option<Action>) -> ComposerButtons {
    let primary = match action {
        _ if working && !has_text => PrimaryButton::Stop,
        Some(Action::Steer) => PrimaryButton::Steer,
        Some(Action::Queue) => PrimaryButton::Queue,
        _ => PrimaryButton::Send,
    };
    ComposerButtons { primary, stop_beside: working && has_text }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(working: bool, has_text: bool, action: Option<Action>) -> (PrimaryButton, bool) {
        let b = composer_buttons(working, has_text, action);
        (b.primary, b.stop_beside)
    }

    #[test]
    fn an_idle_composer_only_sends() {
        for has_text in [false, true] {
            assert_eq!(of(false, has_text, Some(Action::Send)), (PrimaryButton::Send, false));
            assert_eq!(of(false, has_text, Some(Action::Start)), (PrimaryButton::Send, false));
            assert_eq!(of(false, has_text, None), (PrimaryButton::Send, false));
        }
    }

    #[test]
    fn a_working_agent_gives_stop_until_there_is_text_then_the_hosts_action_with_stop_beside() {
        for action in [Some(Action::Steer), Some(Action::Queue), None] {
            assert_eq!(of(true, false, action), (PrimaryButton::Stop, false));
        }
        assert_eq!(of(true, true, Some(Action::Steer)), (PrimaryButton::Steer, true));
        assert_eq!(of(true, true, Some(Action::Queue)), (PrimaryButton::Queue, true));
        assert_eq!(of(true, true, None), (PrimaryButton::Send, true));
    }
}
