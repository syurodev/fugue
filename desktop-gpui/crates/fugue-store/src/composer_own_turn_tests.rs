//! A turn the vendor began by itself (FUG-695): the state reads `ready`, and Stop is offered all the same.

use fugue_hostlink::ComposerCommand;

use crate::composer_model::Op;
use crate::composer_tests::{failure, host_in, open_with};

#[test]
fn a_turn_the_vendor_began_by_itself_offers_stop_while_the_state_reads_ready() {
    let mut facts = host_in("ready", "");
    facts.session.own_turn = true;
    let mut c = open_with(facts);
    assert!(c.working() && !c.busy());
    assert!(matches!(c.interrupt("stop-1"), Some(ComposerCommand::Interrupt { .. })));
}

#[test]
fn the_vendors_own_turn_is_never_labelled_as_a_message_being_sent() {
    let mut c = open_with(host_in("ready", ""));
    c.submit("hello", "send-1");
    c.departed("s1", "send-1");
    c.send_is_slow("s1", "send-1");
    c.on_written(Op::Send, "s1", Err(failure("deadline_exceeded")));
    assert_eq!(c.stop_label(), "Stop sending");
    let mut facts = host_in("ready", "");
    facts.session.own_turn = true;
    c.on_state(2, "s1", Ok(facts));
    assert_eq!(c.stop_label(), "Stop the running turn");
}
