//! `ListVendorModels` and `ListCommands`: the vendor's own lists, as they may leave the host.
//! The port of `vendor_models.go`, `vendor_commands.go` and their handlers. The names are
//! untrusted vendor text: they are masked, answered as data and never logged.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_rpc::{RpcResult, RpcRouter};

use super::failure::{public, vault_locked, Failed};
use super::models::Of;
use super::rpc::{answered, logged, unary, REQUEST_MAX_BYTES, SERVICE};
use super::VendorSessions;
use crate::services::Core;

/// The longest a call waits for a first listing, past the vendor's own limits on it.
const LISTING_WAIT: Duration = Duration::from_secs(45);
/// The host's own commands and who owns each; none is available yet.
const FUGUE_COMMANDS: [(&str, &str); 3] = [("/fugue:team", "F11.2"), ("/fugue:solo", "F11.2"), ("/fugue:account", "F9.10")];

impl VendorSessions {
    pub(super) async fn vendor_models(&self, account: &str, refresh: bool) -> Result<pb::ListVendorModelsResponse, Failed> {
        // Nothing reaches the vendor, and no model is named, while the vault is locked.
        if !self.unlocked() {
            return Err(vault_locked());
        }
        let (account, home) = self.account_home(account).await.map_err(super::account::Unusable::named)?;
        let of = Of { adapter: &self.adapter, logger: &self.logger, account, home };
        let listed = self.listings.within(of, refresh, LISTING_WAIT).await;
        let listing = listed.ok_or_else(|| Failed::new(Code::Canceled, "the vendor model listing is still running"))?;
        let models = self.releasable(listing.models.clone()).await;
        // Asked again: the vault may have locked while the vendor listed.
        if !self.unlocked() {
            return Err(vault_locked());
        }
        let wire = |model: fugue_vendor_contract::Model| pb::VendorModel {
            id: model.id,
            label: model.label,
            is_default: model.is_default,
            efforts: model.efforts,
            efforts_known: model.efforts_known,
            ..Default::default()
        };
        Ok(pb::ListVendorModelsResponse {
            models: models.into_iter().map(wire).collect(),
            unavailable_reason: listing.unavailable_reason.clone(),
            refreshing: listing.refreshing,
            ..Default::default()
        })
    }

    pub(super) async fn list_commands(&self, session: &str) -> Result<pb::ListCommandsResponse, Failed> {
        let not_live = || Failed::new(Code::VendorSessionNotFound, "the vendor session does not exist or is not live");
        let live = self.live(session).ok_or_else(not_live)?;
        // The revision before the list: a list that moves in between is read again.
        let revision = self.transcripts.records().command_revision(session).await.map_err(|err| public(&err))?;
        let listed = self.shown(live.session.slash_commands()).await;
        let vendor_commands = listed
            .into_iter()
            .map(|command| pb::VendorCommand { name: command.name, description: command.description, ..Default::default() })
            .collect();
        let fugue_commands = FUGUE_COMMANDS
            .map(|(name, owner)| pb::FugueCommand { name: name.to_owned(), owner: owner.to_owned(), ..Default::default() })
            .to_vec();
        let vendor = pb::CommandGroup { name: "vendor".to_owned(), vendor_commands, ..Default::default() };
        let fugue = pb::CommandGroup { name: "fugue".to_owned(), fugue_commands, ..Default::default() };
        Ok(pb::ListCommandsResponse {
            groups: vec![vendor, fugue],
            commands_revision: u64::try_from(revision).unwrap_or_default(),
            ..Default::default()
        })
    }
}

pub(super) fn routes(router: RpcRouter, core: &Arc<Core>, service: &Arc<VendorSessions>) -> RpcResult<RpcRouter> {
    let router = unary!(core, service, router, "ListVendorModels", pb::ListVendorModelsRequest, |s, req| "list_models", String::new(), {
        // Only Claude has an adapter here.
        if req.vendor.as_known() != Some(pb::Vendor::VENDOR_CLAUDE) {
            return Err(Failed::new(Code::VendorUnsupported, "the vendor is not supported yet"));
        }
        s.vendor_models(&req.account_id, req.refresh).await
    });
    let router = unary!(
        core,
        service,
        router,
        "ListCommands",
        pb::ListCommandsRequest,
        |s, req| "list_commands",
        logged("session_id", &req.session_id),
        s.list_commands(&req.session_id).await
    );
    router.with_message_limit(SERVICE, "ListVendorModels", REQUEST_MAX_BYTES)?.with_message_limit(
        SERVICE,
        "ListCommands",
        REQUEST_MAX_BYTES,
    )
}
