use fugue_hostlink::VendorKind;

use super::*;
use crate::attach_model::tests::{bytes, offered, ok};
use crate::attach_model::LET_GO;
use crate::composer_model::{ComposerState, Target};

/// An entry holding one read file of 4 bytes, or nothing.
fn entry(id: &str, file: bool) -> (String, Handoff) {
    let mut files = Tray::default();
    if file {
        files.prepare();
        files.offered(vec![offered("a.txt")]);
        let (ticket, _) = files.check_due(VendorKind::Claude).unwrap();
        for job in files.checked(ticket, Ok(vec![ok("a.txt")])) {
            files.read(job.id, Ok(bytes()));
        }
    }
    (id.to_owned(), Handoff { session_id: id.into(), text: "typed".into(), error: None, retry: None, files })
}

#[test]
fn the_oldest_files_are_let_go_and_the_session_is_told() {
    let mut kept = vec![entry("empty", false), entry("old", true), entry("new", true)];
    bound(&mut kept, 4);
    assert_eq!(kept[0].1.files.notice(), None, "nothing was held, nothing to say");
    assert_eq!((kept[1].1.files.held_bytes(), kept[1].1.files.notice()), (0, Some(LET_GO)));
    assert_eq!((kept[2].1.files.held_bytes(), kept[2].1.files.notice()), (4, None));
    // The words survive the handoff to the session's composer.
    let mut session = ComposerState::default();
    session.show(Target::Session("old".into()), None, "");
    session.adopt(kept.remove(1).1);
    assert_eq!(session.tray().and_then(Tray::notice), Some(LET_GO));
}
