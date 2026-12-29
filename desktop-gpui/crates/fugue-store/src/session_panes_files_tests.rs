use fugue_hostlink::VendorKind;

use super::*;
use crate::attach_model::tests::{bytes, offered, ok};
use crate::attach_model::{Tray, LET_GO};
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
    (id.to_owned(), Handoff { session_id: id.into(), text: "typed".into(), error: None, said: None, retry: None, files, delivery: None })
}

#[test]
fn giving_up_files_never_gives_up_a_long_paste() {
    let paste = "x\n".repeat(30);
    let mut kept = vec![entry("old", true), entry("new", true)];
    assert!(kept[0].1.files.add_paste(&paste));
    bound(&mut kept, 4);
    let tray = &kept[0].1.files;
    assert_eq!((tray.held_bytes(), tray.notice()), (0, Some(LET_GO)));
    assert_eq!(tray.pastes().len(), 1, "the pasted words stay");
    // A session that closes, or leaves the host's list, gives up its files the same way.
    let mut session = ComposerState::default();
    session.show(Target::Session("old".into()), None, "");
    session.adopt(kept.remove(0).1);
    session.drop_files("old");
    assert_eq!(session.pastes().len(), 1);
    let late = session.tray().map(Tray::ids);
    session.offer("old", vec![offered("late.txt")], false, None);
    assert_eq!(session.tray().map(Tray::ids), late, "files opened before the drop do not come back");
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
