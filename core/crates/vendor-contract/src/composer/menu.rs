//! The model menu: one group per vendor, filtered by a search text.

use crate::composer::{display_name, DraftChoice, Listing};
use crate::controls::{ModeInfo, ModeSwitch, Model};
use crate::port::LoginState;

/// The rows a group shows before "More models".
pub const MENU_GROUP_ROWS: usize = 8;

/// One row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct MenuRow {
    pub default: bool,
    pub id: String,
    pub label: String,
    /// The default model's name next to the Default row.
    pub sub: String,
    pub checked: bool,
}

/// One vendor's section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct MenuGroup {
    pub vendor: String,
    pub title: String,
    pub reason: &'static str,
    pub rows: Vec<MenuRow>,
    pub more: Vec<MenuRow>,
    pub loading: bool,
}

/// What the host knows about one vendor.
#[derive(Debug, Clone, Default)]
#[allow(missing_docs)]
pub struct MenuVendorInput {
    pub vendor: String,
    pub probe_known: bool,
    pub outcome: String,
    pub login: String,
    pub has_effort: bool,
    pub effort_levels: Vec<String>,
    pub modes: Vec<ModeInfo>,
    pub mode_switch: Option<ModeSwitch>,
    pub listing: Option<Listing>,
    pub loading: bool,
}

const NOT_INSTALLED: &str = "Not installed";
/// The outcome of a vendor this host has no adapter for: it never looked for its CLI.
pub const OUTCOME_NOT_SERVED: &str = "not_served";
const NOT_SERVED: &str = "Not served by this host yet";
const SIGNED_OUT: &str = "Signed out";
const COULD_NOT_CHECK: &str = "Could not check";

fn probe_reason(input: &MenuVendorInput) -> &'static str {
    if !input.probe_known {
        ""
    } else if input.outcome == OUTCOME_NOT_SERVED {
        NOT_SERVED
    } else if input.outcome == "not_installed" {
        NOT_INSTALLED
    } else if input.outcome == "failed" || input.outcome == "timed_out" {
        COULD_NOT_CHECK
    } else if input.login == LoginState::LoggedOut.as_str() {
        SIGNED_OUT
    } else {
        ""
    }
}

fn listing_reason(unavailable: &str) -> &'static str {
    match unavailable {
        "not_installed" => NOT_INSTALLED,
        "logged_out" => SIGNED_OUT,
        "listing_unsupported" => "Model list not supported",
        "timeout" => "Timed out",
        _ => "Could not list models",
    }
}

/// The entry a vendor lists for its own "use the default model" choice.
fn default_alias(model: &Model) -> bool {
    model.is_default && model.id == "default"
}

fn rows(vendor: &str, choice: &DraftChoice, listed: &[Model], query: &str) -> Vec<MenuRow> {
    let current = |id: &str| choice.vendor == vendor && choice.model == id;
    let mut out = Vec::new();
    if query.is_empty() {
        let sub = listed.iter().find(|m| m.is_default && !default_alias(m)).map_or_else(String::new, |m| m.label.clone());
        out.push(MenuRow { default: true, label: "Default".to_owned(), sub, checked: current(""), ..MenuRow::default() });
    }
    let found = |m: &&Model| {
        if query.is_empty() {
            !default_alias(m)
        } else {
            m.id.to_lowercase().contains(query) || m.label.to_lowercase().contains(query)
        }
    };
    out.extend(listed.iter().filter(found).map(|m| MenuRow {
        id: m.id.clone(),
        label: if m.label.is_empty() { m.id.clone() } else { m.label.clone() },
        checked: current(&m.id),
        ..MenuRow::default()
    }));
    out
}

fn group(input: &MenuVendorInput, choice: &DraftChoice, query: &str) -> MenuGroup {
    let listing = input.listing.clone().unwrap_or_default();
    let unavailable = listing.unavailable_reason.as_str();
    let mut reason = probe_reason(input);
    if reason.is_empty() && !unavailable.is_empty() {
        reason = listing_reason(unavailable);
    }
    let mut out = MenuGroup {
        vendor: input.vendor.clone(),
        title: display_name(&input.vendor).to_owned(),
        reason,
        loading: input.loading || listing.refreshing,
        ..MenuGroup::default()
    };
    // Not installed or signed out leaves nothing to pick; other reasons leave the vendor usable.
    let usable = matches!(unavailable, "listing_unsupported" | "timeout" | "failed");
    if !reason.is_empty() && reason != COULD_NOT_CHECK && !usable {
        return out;
    }
    out.rows = rows(&input.vendor, choice, &listing.models, query);
    if out.rows.len() > MENU_GROUP_ROWS {
        out.more = out.rows.split_off(MENU_GROUP_ROWS);
    }
    out
}

/// The groups for a search text, filtered across every vendor without regard to case.
pub fn model_menu(inputs: &[MenuVendorInput], choice: &DraftChoice, query: &str) -> Vec<MenuGroup> {
    let query = query.trim().to_lowercase();
    inputs.iter().map(|input| group(input, choice, &query)).collect()
}
