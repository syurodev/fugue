//! Files sent by their path (FUG-704), through the calls a client makes: what reaches the vendor of `Send`, `Steer`
//! and `QueuePrompt`.

use std::fs;

use fugue_proto::generated::fugue::vendors::v1 as pb;

use crate::support::Home;
use crate::vendor::{published, Rig, VENDORS};

fn files(path: &str) -> Vec<pb::FileReference> {
    let name = path.rsplit('/').next().unwrap_or_default().to_owned();
    let kind = pb::FileReferenceKind::FILE_REFERENCE_KIND_FILE.into();
    vec![pb::FileReference { name, path: path.to_owned(), kind, size: 1, ..Default::default() }]
}

#[test]
fn a_path_reaches_the_vendor_from_each_call_that_takes_one() {
    let home = Home::new();
    let mut rig = Rig::new(&home);
    let id = rig.start();
    let send = pb::SendRequest {
        command_id: "send-1".to_owned(),
        session_id: id.clone(),
        text: "keep the line".to_owned(),
        files: files("/nowhere/sent.md"),
        ..Default::default()
    };
    let _: pb::SendResponse = rig.app.call(&format!("{VENDORS}Send"), &send).unwrap();
    assert!(published(&home, "line").contains("/nowhere/sent.md"));
    rig.until_state(&id, "ready");

    fs::remove_file(home.path("line")).unwrap();
    rig.send(&id, "send-2", "hold the turn").unwrap();
    published(&home, "child.pid");
    let steer = pb::SteerRequest {
        command_id: "steer-1".to_owned(),
        session_id: id.clone(),
        text: "keep the line".to_owned(),
        files: files("/nowhere/steered.md"),
        ..Default::default()
    };
    let _: pb::SteerResponse = rig.app.call(&format!("{VENDORS}Steer"), &steer).unwrap();
    assert!(published(&home, "line").contains("/nowhere/steered.md"));

    // The queue is not served: its files are still checked, and a path that would be refused says so.
    let queue = pb::QueuePromptRequest { session_id: id.clone(), files: files("no/full/path"), ..Default::default() };
    let refused = rig.app.call::<_, pb::QueuePromptResponse>(&format!("{VENDORS}QueuePrompt"), &queue);
    assert_eq!(refused.map(drop).unwrap_err().code, "invalid_argument");
    rig.host.stop();
}
