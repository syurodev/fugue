//! The anchor and the messages sent into a running turn (FUG-666).

use super::tests::{row, AT_TAIL, UP};
use super::{Anchor, Target};

#[test]
fn a_message_steered_into_the_running_turn_is_followed_at_the_end() {
    let mut anchor = Anchor::default();
    let mut rows = vec![row("user", "u1"), row("assistant", "a1")];
    anchor.on_rows(&rows, true, AT_TAIL);
    anchor.expect_steered(true);
    // The answer goes on growing before the message is a row.
    rows.push(row("assistant", "a2"));
    assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::Stay);
    rows.push(row("user", "u2"));
    assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::End);
    // The next one starts a turn and lands near the top again.
    rows.push(row("user", "u3"));
    assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::Sent(4));
    anchor.expect_steered(true);
    anchor.expect_steered(false);
    rows.push(row("user", "u4"));
    assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::Sent(5));
}

#[test]
fn each_of_two_steered_messages_is_followed_when_its_own_row_comes() {
    let mut anchor = Anchor::default();
    let mut rows = vec![row("user", "u1"), row("assistant", "a1")];
    anchor.on_rows(&rows, true, AT_TAIL);
    anchor.expect_steered(true);
    anchor.expect_steered(true);
    rows.push(row("user", "u2"));
    assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::End);
    rows.push(row("user", "u3"));
    assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::End);
    rows.push(row("user", "u4"));
    assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::Sent(4));
    // Two rows in one answer are both accounted for.
    anchor.expect_steered(true);
    anchor.expect_steered(true);
    rows.extend([row("user", "u5"), row("user", "u6")]);
    assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::End);
    rows.push(row("user", "u7"));
    assert_eq!(anchor.on_rows(&rows, true, AT_TAIL), Target::Sent(7));
}

#[test]
fn a_reader_who_scrolled_up_is_not_moved_by_a_steered_message() {
    let mut anchor = Anchor::default();
    let mut rows = vec![row("user", "u1"), row("assistant", "a1")];
    anchor.on_rows(&rows, true, UP);
    anchor.expect_steered(true);
    rows.push(row("user", "u2"));
    assert_eq!(anchor.on_rows(&rows, true, UP), Target::Stay);
}
