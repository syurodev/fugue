//! A session as a principal of the host, over the real socket and the real bridge.

use std::fs;
use std::path::Path;

use fugue_proto::generated::fugue::host::v1 as hostpb;
use fugue_proto::generated::fugue::interaction::v1 as interactionpb;
use fugue_proto::generated::fugue::memory::v1 as memorypb;
use fugue_proto::generated::fugue::sessiontools::v1 as toolspb;
use fugue_proto::generated::fugue::vendors::v1 as vendorpb;
use fugue_storage::rusqlite::Connection;

use crate::support::{until, Home, HOSTD};
use crate::vendor::{pid_of, published, until_gone, Rig, VENDORS};
use crate::wire::DEADLINE;

const INTERACTIONS: &str = "/fugue.interaction.v1.InteractionService/";

fn tell(home: &Home, name: &str) {
    fs::write(home.path(name), "").unwrap();
}

fn pending(rig: &mut Rig) -> Vec<interactionpb::PendingRequest> {
    let listed: interactionpb::ListPendingResponse =
        rig.app.call(&format!("{INTERACTIONS}ListPending"), &interactionpb::ListPendingRequest::default()).unwrap();
    listed.requests
}

fn card(rig: &mut Rig) -> interactionpb::PendingRequest {
    let mut found = Vec::new();
    until("a card opens", || {
        found = pending(rig);
        !found.is_empty()
    });
    found.remove(0)
}

fn no_card(rig: &mut Rig) {
    until("the card goes", || pending(rig).is_empty());
}

/// The session's own mode, which no call of a client sets: written beside the running host.
fn ask_every_time(home: &Home, session: &str) {
    let database = Connection::open(home.data().join(fugue_storage::DB_FILE_NAME)).unwrap();
    database.busy_timeout(DEADLINE).unwrap();
    let changed = database.execute("UPDATE vendor_sessions SET approval_mode = 'ask' WHERE session_id = ?1", [session]).unwrap();
    assert_eq!(changed, 1);
}

#[test]
fn a_session_reaches_its_tools_and_one_shared_slot_and_nothing_of_a_client() {
    assert!(Path::new(HOSTD).with_file_name("fugue-mcp-bridge").exists(), "build the workspace: the bridge stands beside the host");
    let home = Home::new();
    home.config("[host]\nheavy_commands = 1\n");
    fs::write(home.path("test-binary"), std::env::current_exe().unwrap().to_string_lossy().as_bytes()).unwrap();
    let mut rig = Rig::new(&home);
    let id = rig.start();
    rig.send(&id, "send", "run the child").unwrap();
    let child = pid_of(&home, "child.pid");

    assert_eq!(published(&home, "hello"), "permission_denied");
    let tools = published(&home, "tools");
    assert!(tools.lines().any(|name| name == "fugue_memory_write"), "{tools}");
    assert_eq!(published(&home, "refused"), "permission_denied permission_denied permission_denied");

    // The token is in the environment of the vendor's processes alone, and is of no use outside.
    let token = published(&home, "token");
    let mut outsider = rig.host.connect();
    let request = toolspb::AttachRequest { session_token: token.clone(), ..Default::default() };
    let refused = outsider.call::<_, toolspb::AttachResponse>("/fugue.sessiontools.v1.SessionToolService/Attach", &request);
    assert_eq!(refused.unwrap_err().code, "permission_denied");
    assert!(!rig.host.proc.stderr().contains(&token), "the host logged the token");

    // One slot for the session and for the user's commands.
    published(&home, "slot-held");
    let acquire = "/fugue.host.v1.HostService/AcquireHeavySlot";
    let mut user = rig.host.cli().stream(acquire, &hostpb::AcquireHeavySlotRequest::default());
    assert!(!user.has_answered(), "the user got a second slot");
    // Every write asks, from here on.
    ask_every_time(&home, &id);
    tell(&home, "use-the-bridge");
    assert!(user.message::<hostpb::AcquireHeavySlotResponse>().acquired);
    drop(user);

    // Through the bridge: an allowed write is made; a cancelled call and a killed bridge take
    // their cards with them.
    let asked = card(&mut rig);
    assert_eq!(asked.session_id, id);
    let answer = interactionpb::AnswerRequest {
        command_id: "allow".to_owned(),
        incarnation: asked.incarnation.clone(),
        request_id: asked.request_id.clone(),
        outcome: "allowed_once".to_owned(),
        ..Default::default()
    };
    let _: interactionpb::AnswerResponse = rig.app.call(&format!("{INTERACTIONS}Answer"), &answer).unwrap();
    let server = published(&home, "server");
    // The bridge beside the host may be of another build, with another version: that it names
    // the version of its own build is asked in its crate, of a binary cargo built for the test.
    assert!(server.contains(r#""name":"fugue""#), "{server}");
    let written = published(&home, "allowed");
    assert!(written.contains(r#""id":2"#) && written.contains("revision=1"), "{written}");
    let second = card(&mut rig);
    assert_ne!(second.request_id, asked.request_id);
    tell(&home, "cancel");
    no_card(&mut rig);
    tell(&home, "go-on");
    card(&mut rig);
    tell(&home, "kill");
    no_card(&mut rig);
    // Of the three writes, the one that was allowed is stored and no other.
    let request = memorypb::ListEntriesRequest { workspace_id: rig.workspace.clone(), ..Default::default() };
    let listed: memorypb::ListEntriesResponse = rig.app.call("/fugue.memory.v1.MemoryService/ListEntries", &request).unwrap();
    assert_eq!(listed.entries.iter().map(|entry| entry.label.as_str()).collect::<Vec<_>>(), ["allowed"]);

    // Closing the session ends what it started.
    let request = vendorpb::CloseSessionRequest { command_id: "close".to_owned(), session_id: id.clone(), ..Default::default() };
    let _: vendorpb::CloseSessionResponse = rig.app.call(&format!("{VENDORS}CloseSession"), &request).unwrap();
    until_gone("the child of the closed session", child);
    rig.host.stop();
}
