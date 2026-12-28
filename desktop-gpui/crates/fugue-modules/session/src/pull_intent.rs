//! When the pull request card of a row opens and closes under the pointer (FUG-685): after a short delay on a row,
//! and after a shorter one once the pointer has left both the row and the card. No timer and no GPUI here; the card
//! arms the timer each step names, which replaces the one before it.

/// What the card does with its timer.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Leave it as it is.
    Keep,
    /// Drop it.
    Stop,
    /// Show this session's card when it fires.
    Show(String),
    /// Close the card when it fires.
    Hide,
}

#[derive(Debug, Default)]
pub(crate) struct Intent {
    /// The row under the pointer.
    row: Option<String>,
    on_card: bool,
    /// The session whose card is up.
    open: Option<String>,
}

impl Intent {
    pub(crate) fn enter_row(&mut self, session: &str) -> Step {
        self.row = Some(session.to_owned());
        if self.open.as_deref() == Some(session) {
            Step::Stop
        } else {
            Step::Show(session.to_owned())
        }
    }

    /// The pointer left a row. A row left after the next was entered changes nothing.
    pub(crate) fn leave_row(&mut self, session: &str) -> Step {
        if self.row.as_deref() != Some(session) {
            return Step::Keep;
        }
        self.row = None;
        match (self.on_card, &self.open) {
            (true, _) => Step::Keep,
            (false, Some(_)) => Step::Hide,
            (false, None) => Step::Stop,
        }
    }

    pub(crate) fn enter_card(&mut self) -> Step {
        if self.open.is_none() {
            return Step::Keep;
        }
        self.on_card = true;
        Step::Stop
    }

    pub(crate) fn leave_card(&mut self) -> Step {
        let was = std::mem::take(&mut self.on_card);
        if was && self.row.is_none() && self.open.is_some() {
            Step::Hide
        } else {
            Step::Keep
        }
    }

    pub(crate) fn opened(&mut self, session: &str) {
        self.open = Some(session.to_owned());
    }

    pub(crate) fn closed(&mut self) {
        self.open = None;
        self.on_card = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(id: &str) -> Step {
        Step::Show(id.into())
    }

    #[test]
    fn a_row_opens_after_the_delay_and_leaving_it_first_drops_the_wait() {
        let mut intent = Intent::default();
        assert_eq!(intent.enter_row("a"), show("a"));
        assert_eq!(intent.leave_row("a"), Step::Stop);
    }

    #[test]
    fn the_card_stays_while_the_pointer_crosses_to_it_in_either_event_order() {
        let mut intent = Intent::default();
        intent.enter_row("a");
        intent.opened("a");
        assert_eq!(intent.leave_row("a"), Step::Hide);
        assert_eq!(intent.enter_card(), Step::Stop);
        assert_eq!(intent.leave_card(), Step::Hide);

        intent.enter_row("a");
        assert_eq!(intent.enter_card(), Step::Stop);
        assert_eq!(intent.leave_row("a"), Step::Keep);
    }

    #[test]
    fn another_row_takes_over_and_the_old_rows_late_leave_is_ignored() {
        let mut intent = Intent::default();
        intent.enter_row("a");
        intent.opened("a");
        assert_eq!(intent.enter_row("b"), show("b"));
        assert_eq!(intent.leave_row("a"), Step::Keep);
        // On to the open card instead: the wait for the other row goes.
        assert_eq!(intent.leave_row("b"), Step::Hide);
        assert_eq!(intent.enter_card(), Step::Stop);
    }

    #[test]
    fn a_closed_card_takes_no_pointer() {
        let mut intent = Intent::default();
        intent.enter_row("a");
        intent.opened("a");
        intent.closed();
        assert_eq!(intent.enter_card(), Step::Keep);
        assert_eq!(intent.enter_row("a"), show("a"));
    }
}
