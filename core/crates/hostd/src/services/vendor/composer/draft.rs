//! `GetDraftComposer`: what a pane with no session yet offers.

use fugue_workspace::Workspace;
use std::sync::Arc;

use tokio::time::{timeout_at, Instant};

use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_vendor_contract::composer::{self, DraftChoice, DraftSession, Listing, MenuGroup, MenuRow, MenuVendorInput};
use fugue_vendor_contract::{CheckOutcome, Model, DEFAULT_ACCOUNT_ID};

use super::super::failure::{self, public, Failed};
use super::super::start::CLAUDE;
use super::super::VendorSessions;
use super::{effort_option, permission_chip, permission_modes, vendor_name, vendor_wire, VendorChecks, VENDOR_WAIT};

/// The workspace of a draft: its name and the roots that are on disk. Nothing is blocked while no
/// workspace is named.
#[derive(Default)]
struct Roots {
    known: bool,
    name: String,
    usable: Vec<String>,
}

fn choice_of(choice: &pb::DraftChoice, workspace: &str) -> DraftChoice {
    DraftChoice {
        vendor: vendor_name(choice.vendor.as_known()).to_owned(),
        model: choice.model.clone(),
        effort: choice.effort.clone(),
        permission_mode: choice.permission_mode.clone(),
        workspace_id: workspace.to_owned(),
        root_name: choice.root_name.clone(),
    }
}

fn choice_wire(choice: &DraftChoice) -> pb::DraftChoice {
    pb::DraftChoice {
        vendor: vendor_wire(&choice.vendor).into(),
        model: choice.model.clone(),
        effort: choice.effort.clone(),
        permission_mode: choice.permission_mode.clone(),
        workspace_id: choice.workspace_id.clone(),
        root_name: choice.root_name.clone(),
        ..Default::default()
    }
}

fn row(row: MenuRow) -> pb::ModelMenuRow {
    pb::ModelMenuRow { is_default: row.default, id: row.id, label: row.label, sub: row.sub, checked: row.checked, ..Default::default() }
}

fn group(group: MenuGroup) -> pb::ModelMenuGroup {
    pb::ModelMenuGroup {
        vendor: vendor_wire(&group.vendor).into(),
        title: group.title,
        reason: group.reason.to_owned(),
        rows: group.rows.into_iter().map(row).collect(),
        more: group.more.into_iter().map(row).collect(),
        loading: group.loading,
        ..Default::default()
    }
}

/// The model chip, the effort menu of the choice's model and the permission chip. `listing` is the
/// vendor's own, so that a model that may not be named is still offered its own levels.
fn controls(out: &mut pb::GetDraftComposerResponse, choice: &DraftChoice, input: Option<&MenuVendorInput>, listing: Option<&Listing>) {
    let supported = input.is_some_and(|input| input.probe_known && input.has_effort);
    (out.chip_model, out.chip_effort) = composer::model_chip_label(&choice.vendor, &choice.model, &choice.effort, supported);
    out.effort_supported = supported;
    let Some(input) = input else { return };
    if supported {
        let base = composer::capability_efforts(true, &input.effort_levels);
        let offered = composer::efforts_for_model(&base, listing, &choice.model);
        let levels = composer::effort_levels().into_iter().filter(|level| level.id.is_empty() || offered.iter().any(|o| o == level.id));
        out.effort_options = levels.map(effort_option).collect();
        out.effort_reset_note = composer::effort_reset_note(&choice.effort, &choice.model, &offered);
    }
    out.permission_options = permission_modes(&composer::permission_options(&input.modes, &[]));
    let chip = composer::permission_chip(&input.modes, input.mode_switch, &choice.permission_mode, "", false);
    out.permission_chip = permission_chip(chip).into();
}

/// The roots a session can start in: those that are on disk.
fn usable_roots(found: &Workspace) -> Vec<String> {
    found.roots.iter().filter(|root| !found.missing_roots.contains(&root.name)).map(|root| root.name.clone()).collect()
}

impl VendorSessions {
    async fn roots(&self, workspace: &str) -> Result<Roots, Failed> {
        if workspace.is_empty() {
            return Ok(Roots::default());
        }
        let read = Arc::clone(&self.workspaces).workspace(workspace.to_owned()).await;
        let found = read.map_err(|err| failure::unread(&err))?;
        let usable = usable_roots(&found);
        Ok(Roots { known: true, name: found.name, usable })
    }

    /// Why no session can start in the workspace, as the draft would say it, by what was last
    /// read of it. Nothing is read here, so that the sidebar's tree waits for no file of a
    /// workspace; one not read yet is left to the draft to report.
    pub(in crate::services::vendor) fn start_blocked(&self, workspace: &str) -> Option<&'static str> {
        let usable = usable_roots(&*self.workspaces.seen(workspace)?);
        composer::draft_send_guard(true, &usable, usable.first().map_or("", String::as_str))
    }

    /// The listed models as they may leave the host: a value protected after the listing is
    /// masked, and a model whose id cannot be masked is left out.
    pub(in crate::services::vendor) async fn releasable(&self, models: Vec<Model>) -> Vec<Model> {
        let mut released = Vec::with_capacity(models.len());
        for model in models {
            let id = self.released(&model.id).await;
            if !id.is_empty() {
                released.push(Model { id, label: self.released(&model.label).await, ..model });
            }
        }
        // As `shown` does for commands.
        if !self.unlocked() {
            released.clear();
        }
        released
    }

    /// The stored sessions, as far as the defaults and the recent models need them. Their models
    /// are as recorded: whatever leaves the host is released first.
    async fn drafted(&self) -> Result<Vec<DraftSession>, Failed> {
        let (records, _) = self.transcripts.records().session_list().await.map_err(|err| public(&err))?;
        let mut drafted = Vec::with_capacity(records.len());
        for record in records {
            drafted.push(DraftSession {
                model: record.model,
                vendor: record.vendor,
                workspace_id: record.workspace_id,
                root_name: record.workspace_root,
                effort: record.effort,
                updated_at: record.updated_at,
            });
        }
        Ok(drafted)
    }

    /// One group of the model menu, with its listing as the menu may show it, and the listing as
    /// the vendor gave it, to decide with. Only Claude has an adapter here; the others say that
    /// this host does not serve them.
    async fn menu_input(&self, checks: &dyn VendorChecks, vendor: &str, by: Instant) -> (MenuVendorInput, Option<Arc<Listing>>) {
        let mut input = MenuVendorInput { vendor: vendor.to_owned(), probe_known: true, ..MenuVendorInput::default() };
        if vendor != CLAUDE {
            input.outcome = composer::OUTCOME_NOT_SERVED.to_owned();
            return (input, None);
        }
        let Ok(checked) = timeout_at(by, checks.checked(CLAUDE)).await else {
            // Nothing is known yet: the group loads, and the check goes on for the next read.
            (input.outcome, input.loading) = (String::new(), true);
            return (input, None);
        };
        input.outcome = checked.outcome.as_str().to_owned();
        if let Some(probe) = checked.probe.filter(|_| checked.outcome == CheckOutcome::Ok) {
            input.login = probe.login.as_str().to_owned();
            input.has_effort = probe.capability.effort;
            input.effort_levels = probe.capability.effort_levels;
            input.modes = probe.capability.mode.info;
            input.mode_switch = probe.capability.mode.switch;
        }
        if checked.outcome == CheckOutcome::NotInstalled {
            return (input, None);
        }
        let wait = by.saturating_duration_since(Instant::now());
        // A draft starts on the machine's own login.
        let listed = self.listing_for(DEFAULT_ACCOUNT_ID, wait).await;
        let running = || Listing { refreshing: true, ..Listing::default() };
        let mut listing = listed.as_deref().map_or_else(running, Clone::clone);
        listing.models = self.releasable(listing.models).await;
        input.listing = Some(listing);
        (input, listed)
    }

    pub(in crate::services::vendor) async fn draft_composer(
        &self,
        checks: &dyn VendorChecks,
        request: pb::GetDraftComposerRequest,
    ) -> Result<pb::GetDraftComposerResponse, Failed> {
        let by = Instant::now() + VENDOR_WAIT;
        let roots = self.roots(&request.workspace_id).await?;
        let sessions = self.drafted().await?;
        let defaults = composer::default_draft_choice(&request.workspace_id, &roots.usable, &sessions);
        let choice = match request.choice.as_option() {
            Some(choice) => choice_of(choice, &request.workspace_id),
            None => defaults.clone(),
        };
        let inputs = futures::future::join_all(composer::MENU_VENDORS.map(|vendor| self.menu_input(checks, vendor, by))).await;
        let (inputs, listings): (Vec<_>, Vec<_>) = inputs.into_iter().unzip();
        let hint = composer::draft_send_guard(roots.known, &roots.usable, &choice.root_name);
        let folder = roots.known && roots.usable.contains(&choice.root_name);
        // The menu is made of released listings, so its mark is compared with the released name.
        let named = self.released(&choice.model).await;
        let mut marked = choice.clone();
        if !named.is_empty() {
            marked.model.clone_from(&named);
        }
        let mut recent = Vec::new();
        for model in composer::recent_models(&sessions, &choice.vendor, &request.workspace_id) {
            let model = self.released(&model).await;
            if !model.is_empty() {
                recent.push(model);
            }
        }
        let mut out = pb::GetDraftComposerResponse {
            takes_file_references: true,
            send_blocked: hint.is_some(),
            send_hint: hint.unwrap_or_default().to_owned(),
            groups: composer::model_menu(&inputs, &marked, &request.query).into_iter().map(group).collect(),
            recent_models: recent,
            workspace_id: choice.workspace_id.clone(),
            workspace_name: roots.name,
            folder_name: if folder { choice.root_name.clone() } else { String::new() },
            usable_root_names: roots.usable,
            ..Default::default()
        };
        let chosen = inputs.iter().position(|input| input.vendor == choice.vendor);
        let listing = chosen.and_then(|at| listings.get(at)?.as_deref());
        controls(&mut out, &choice, chosen.and_then(|at| inputs.get(at)), listing);
        // The choice's model is a client's or a session's text, and the chip and the note name it.
        if !choice.model.is_empty() {
            out.chip_model = named;
            out.effort_reset_note = self.released(&out.effort_reset_note).await;
        }
        let defaults_wire = pb::DraftChoice { model: self.released(&defaults.model).await, ..choice_wire(&defaults) };
        // A client's own choice goes back as it came: emptied while the vault is locked, the
        // desktop would start the session with another model than the user chose.
        out.choice = match request.choice.is_set() {
            true => choice_wire(&choice),
            false => defaults_wire.clone(),
        }
        .into();
        out.defaults = defaults_wire.into();
        Ok(out)
    }
}
