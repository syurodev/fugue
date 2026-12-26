//! What the composer reads of a session: the slash menu leaves the host masked or not at all.

use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_vendor_contract::{Init, Observation, SlashCommand};

use super::*;

fn command(name: &str, description: &str) -> SlashCommand {
    SlashCommand { name: name.to_owned(), description: description.to_owned() }
}

fn texts(menu: &pb::GetCommandMenuResponse) -> String {
    let rows = menu.groups.iter().flat_map(|group| &group.rows);
    rows.map(|row| format!("{} {} {};", row.key, row.name, row.description)).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_list_leaves_the_host_masked_or_not_at_all() {
    let host = Host::start().await;
    let session = host.session().await;
    let listed = vec![command("review", &format!("uses {SECRET}")), command(SECRET, "")];
    host.vendor.commands.lock().unwrap().clone_from(&listed);
    host.vendor.emit(Observation { init: Some(Init { slash_commands: listed, ..Init::default() }), ..Observation::default() });
    host.until(&session, of("VendorSessionStateChanged")).await;
    let live = pb::GetCommandMenuRequest { session_id: session.clone(), ..Default::default() };
    let draft = pb::GetCommandMenuRequest { workspace_id: host.data.workspace.clone(), root_name: "repo".to_owned(), ..Default::default() };
    for request in [&live, &draft] {
        let menu = host.service.command_menu(request.clone()).await.unwrap();
        let text = texts(&menu);
        assert!(text.contains("review") && !text.contains(SECRET), "{text}");
    }
    // A lock drops the values to mask with, and the lists are still in memory: no name leaves.
    host.data.vault.lock();
    for request in [&live, &draft] {
        let menu = host.service.command_menu(request.clone()).await.unwrap();
        let text = texts(&menu);
        assert!(!text.contains("review") && !text.contains(SECRET), "{text}");
    }
    host.stop().await;
}
