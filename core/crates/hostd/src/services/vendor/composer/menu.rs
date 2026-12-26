//! `GetCommandMenu`: the slash menu. The list is the vendor's own report: the host reads no
//! command file and runs nothing.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_vendor_contract::composer::{self, CommandMenu, CommandMenuOptions, FugueCommand};
use fugue_vendor_contract::SlashCommand;

use super::super::failure::{public, Failed};
use super::super::VendorSessions;
use super::vendor_name;

/// The host's own commands; none is available yet.
const FUGUE_COMMANDS: [&str; 3] = ["/fugue:team", "/fugue:solo", "/fugue:account"];

fn fugue_commands() -> [FugueCommand; 3] {
    FUGUE_COMMANDS.map(|name| FugueCommand { name: name.to_owned(), available: false })
}

fn wire(menu: CommandMenu) -> pb::GetCommandMenuResponse {
    let group = |group: composer::CommandMenuGroup| pb::CommandMenuGroup {
        id: group.id.to_owned(),
        label: group.label.to_owned(),
        rows: group
            .rows
            .into_iter()
            .map(|row| pb::CommandMenuRow {
                key: row.key,
                name: row.name,
                description: row.description,
                disabled: row.disabled,
                reason: row.reason.to_owned(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    pb::GetCommandMenuResponse {
        note: menu.note.to_owned(),
        show: menu.show,
        groups: menu.groups.into_iter().map(group).collect(),
        ..Default::default()
    }
}

impl VendorSessions {
    /// The list as it may leave the host: a value protected after the vendor reported it is
    /// masked. Nothing is answered while the vault is locked, which leaves no values to mask
    /// with, or while they cannot be read.
    async fn shown(&self, mut commands: Vec<SlashCommand>) -> Vec<SlashCommand> {
        if !self.unlocked() || self.transcripts.mask().ready().await.is_err() {
            return Vec::new();
        }
        for command in &mut commands {
            command.name = self.transcripts.redact(&command.name);
            command.description = self.transcripts.redact(&command.description);
        }
        // Locked while they were masked: the values may be gone for some of them.
        if !self.unlocked() {
            return Vec::new();
        }
        commands
    }

    pub(in crate::services::vendor) async fn command_menu(
        self: &Arc<Self>,
        request: pb::GetCommandMenuRequest,
    ) -> Result<pb::GetCommandMenuResponse, Failed> {
        let draft = request.session_id.is_empty();
        let options = CommandMenuOptions { draft, mid_prompt: request.mid_prompt };
        if draft {
            let vendor = vendor_name(request.vendor.as_known());
            let seen = self.seen.get(vendor, &request.workspace_id, &request.root_name);
            let (list, revision) = match seen {
                Some((list, revision)) => (Some(self.shown(list).await), revision),
                None => (None, 0),
            };
            let menu = composer::command_menu(list.as_deref(), &fugue_commands(), &request.query, options);
            return Ok(pb::GetCommandMenuResponse { seen_revision: revision, ..wire(menu) });
        }
        let not_live = || Failed::new(Code::VendorSessionNotFound, "the vendor session does not exist or is not live");
        let live = self.live(&request.session_id).ok_or_else(not_live)?;
        // The revision before the list: a list that moves in between is read again.
        let revision = self.transcripts.records().command_revision(&request.session_id).await.map_err(|err| public(&err))?;
        let list = self.shown(live.session.slash_commands()).await;
        let menu = composer::command_menu(Some(&list), &fugue_commands(), &request.query, options);
        Ok(pb::GetCommandMenuResponse { commands_revision: u64::try_from(revision).unwrap_or_default(), ..wire(menu) })
    }
}
