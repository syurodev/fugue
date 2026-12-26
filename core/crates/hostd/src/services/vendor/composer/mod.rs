//! What the composer shows and allows, decided by the host: the port of `composer_service.go`,
//! `composer_effort.go` and `composer_seen.go` for what a Claude session uses. The rules are
//! `fugue_vendor_contract::composer`; here their inputs are gathered. Every call is a read.
//!
//! Model ids, labels and command names are untrusted vendor text: they are answered as data and
//! never logged.

mod draft;
mod menu;
mod rpc;
mod seen;
mod state;

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_vendor_contract::{composer, Capability, CheckOutcome, ModeInfo};
use futures::future::BoxFuture;
use futures::FutureExt;

use super::failure::Failed;
use super::start::CLAUDE;
use super::VendorSessions;
use crate::services::accounts::{Checked, VendorAccounts};

pub(super) use rpc::routes;
pub(super) use seen::Seen;

/// The whole of one composer read, as the Go host's unary limit.
const UNARY_LIMIT: Duration = Duration::from_secs(5);
/// How long after a composer read began it still waits for the vendor: its check and, for a
/// draft, its model listing share it. Past it a draft says the group is loading and the client
/// asks again, and the other reads answer as after a failed check. Both go on for a later read.
const VENDOR_WAIT: Duration = Duration::from_secs(4);

/// The check of a vendor as the composer reads it: the accounts of the host.
pub(super) trait VendorChecks: Send + Sync {
    /// The kept check, else the one under way or a new one.
    fn checked<'a>(&'a self, vendor: &'a str) -> BoxFuture<'a, Checked>;
}

impl VendorChecks for VendorAccounts {
    fn checked<'a>(&'a self, vendor: &'a str) -> BoxFuture<'a, Checked> {
        self.probe(vendor, false).boxed()
    }
}

impl VendorSessions {
    /// The capability the last check of the vendor learned; `None` when it did not succeed, also
    /// one that did not end in [`VENDOR_WAIT`].
    async fn checked_capability(&self, checks: &dyn VendorChecks, vendor: &str) -> Option<Capability> {
        if vendor != CLAUDE {
            return None;
        }
        let checked = tokio::time::timeout(VENDOR_WAIT, checks.checked(CLAUDE)).await.ok()?;
        checked.probe.filter(|_| checked.outcome == CheckOutcome::Ok).map(|probe| probe.capability)
    }

    pub(in crate::services::vendor) async fn attachments(
        self: &Arc<Self>,
        checks: &dyn VendorChecks,
        vendor: &str,
        files: Vec<composer::AttachmentCandidate>,
    ) -> Result<pb::CheckAttachmentsResponse, Failed> {
        if vendor != CLAUDE {
            return Err(Failed::new(Code::VendorUnsupported, "the vendor is not supported yet"));
        }
        // A vendor whose check did not succeed has no known capability: the answer says so
        // instead of claiming it takes no image or PDF.
        let verdicts = match self.checked_capability(checks, vendor).await {
            Some(capability) => composer::check_candidates(&files, &capability),
            None => composer::unavailable_verdicts(&files),
        };
        Ok(rpc::attachments(verdicts))
    }
}

fn permission_modes(modes: &[ModeInfo]) -> Vec<pb::PermissionMode> {
    let wire = |mode: &ModeInfo| pb::PermissionMode {
        id: mode.id.clone(),
        label: mode.label.clone(),
        auto_approves: mode.auto_approves,
        ..Default::default()
    };
    modes.iter().map(wire).collect()
}

fn permission_chip(chip: composer::PermissionChip) -> pb::PermissionChip {
    pb::PermissionChip {
        label: chip.label,
        auto_approves: chip.auto_approves,
        pending: chip.pending,
        read_only: chip.read_only,
        tooltip: chip.tooltip.to_owned(),
        ..Default::default()
    }
}

fn effort_option(level: composer::EffortLevel) -> pb::EffortOption {
    pb::EffortOption { id: level.id.to_owned(), label: level.label.to_owned(), ..Default::default() }
}

fn vendor_name(vendor: Option<pb::Vendor>) -> &'static str {
    // Unspecified means Claude in every call that takes a vendor.
    match vendor {
        Some(pb::Vendor::VENDOR_CODEX) => "codex",
        Some(pb::Vendor::VENDOR_AGY) => "agy",
        _ => CLAUDE,
    }
}

fn vendor_wire(vendor: &str) -> pb::Vendor {
    match vendor {
        "claude" => pb::Vendor::VENDOR_CLAUDE,
        "codex" => pb::Vendor::VENDOR_CODEX,
        "agy" => pb::Vendor::VENDOR_AGY,
        _ => pb::Vendor::VENDOR_UNSPECIFIED,
    }
}
