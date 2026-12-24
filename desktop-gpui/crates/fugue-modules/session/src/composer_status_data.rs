//! What the chips of the row under the composer's box say (FUG-606), read from what the host offers, and the rules for
//! when a chip needs words or a colour. No drawing here.

use fugue_store::{ComposerState, ComposerTarget};
use ui_kit::Level;

/// From these shares of the window on, the ring warns and shows the share, then alarms.
const RING_WARNING: u8 = 70;
const RING_DANGER: u8 = 85;
/// Whether the permission mode needs no name: nothing waits to be confirmed, the vendor does not approve by itself, and
/// the mode is the vendor's default: no id (the host's "no mode") or the id `default` of the vendors that name it.
fn mode_is_default(id: &str, pending: bool, auto_approves: bool) -> bool {
    !pending && !auto_approves && matches!(id, "" | "default")
}

/// How the mode's icon is coloured, which is all that tells the modes apart once the chip is its icon alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModeTone {
    Quiet,
    Set,
    AutoApproves,
}

pub(crate) fn mode_tone(default: bool, auto_approves: bool) -> ModeTone {
    match (auto_approves, default) {
        (true, _) => ModeTone::AutoApproves,
        (false, false) => ModeTone::Set,
        (false, true) => ModeTone::Quiet,
    }
}

/// The share the ring shows in words and the level it warns with, from `RING_WARNING` on.
pub(crate) fn ring_level(percent: u8) -> Option<Level> {
    match percent {
        p if p >= RING_DANGER => Some(Level::Danger),
        p if p >= RING_WARNING => Some(Level::Warning),
        _ => None,
    }
}

pub(crate) struct Mode {
    pub(crate) label: String,
    pub(crate) enabled: bool,
    pub(crate) default: bool,
    pub(crate) auto_approves: bool,
}

pub(crate) struct ChipData {
    pub(crate) model: String,
    pub(crate) effort: String,
    pub(crate) mode: Option<Mode>,
    pub(crate) workspace: Option<(String, bool)>,
}

/// The chips of the shown target, from what the host offers. `None` until it has been read.
pub(crate) fn chip_data(st: &ComposerState) -> Option<ChipData> {
    let busy = st.busy();
    match st.target() {
        ComposerTarget::Draft(_) => {
            let d = st.draft()?;
            let model = if d.chip_model.is_empty() { "Model".to_owned() } else { d.chip_model.clone() };
            let effort = match (d.effort_supported, d.chip_effort.as_str()) {
                (false, _) => String::new(),
                (true, "") => "Auto".to_owned(),
                (true, effort) => effort.to_owned(),
            };
            let label = if d.mode_chip.label.is_empty() { "Mode".to_owned() } else { d.mode_chip.label.clone() };
            let default = mode_is_default(&d.choice.permission_mode, d.mode_chip.pending, d.mode_chip.auto_approves);
            let workspace = match (d.workspace_name.as_str(), d.folder_name.as_str()) {
                ("", "") => "Workspace".to_owned(),
                (workspace, "") => workspace.to_owned(),
                ("", folder) => folder.to_owned(),
                (workspace, folder) => format!("{workspace} / {folder}"),
            };
            let mode = Some(Mode { label, enabled: !busy, default, auto_approves: d.mode_chip.auto_approves });
            Some(ChipData { model, effort, mode, workspace: Some((workspace, !busy && d.usable_roots.len() > 1)) })
        }
        ComposerTarget::Session(_) => {
            let info = st.info()?;
            let listed = st
                .models()
                .and_then(|d| d.groups.iter().flat_map(|g| g.rows.iter().chain(&g.more)).find(|r| !r.id.is_empty() && r.id == info.model));
            let model = match listed {
                Some(row) => row.label.clone(),
                None if info.model.is_empty() => "Default model".to_owned(),
                None => info.model.clone(),
            };
            let host = st.host();
            let effort = host.filter(|h| !h.effort_options.is_empty()).map(|h| h.effort_chip.label.clone()).unwrap_or_default();
            let mode = host.map(|h| {
                let label = if h.mode_chip.label.is_empty() { "Mode".to_owned() } else { h.mode_chip.label.clone() };
                let default = mode_is_default(&info.permission_mode, h.mode_chip.pending, h.mode_chip.auto_approves);
                Mode { label, enabled: !busy && !h.mode_chip.read_only, default, auto_approves: h.mode_chip.auto_approves }
            });
            Some(ChipData { model, effort, mode, workspace: None })
        }
        ComposerTarget::None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mode_that_approves_by_itself_never_looks_like_the_default() {
        assert_eq!(mode_tone(true, false), ModeTone::Quiet);
        assert_eq!(mode_tone(false, false), ModeTone::Set);
        assert_eq!(mode_tone(false, true), ModeTone::AutoApproves);
        assert_eq!(mode_tone(true, true), ModeTone::AutoApproves);
    }

    #[test]
    fn only_the_vendors_default_mode_goes_unnamed() {
        for id in ["", "default"] {
            assert!(mode_is_default(id, false, false), "{id:?}");
            assert!(!mode_is_default(id, true, false), "{id:?} waits for the vendor");
        }
        for id in ["plan", "acceptEdits", "accept-edits", "on-request/read-only", "on-request/workspace-write"] {
            assert!(!mode_is_default(id, false, false), "{id:?}");
        }
        assert!(!mode_is_default("default", false, true));
    }

    #[test]
    fn the_ring_names_its_share_from_seventy() {
        assert_eq!(ring_level(69), None);
        assert_eq!(ring_level(70), Some(Level::Warning));
        assert_eq!(ring_level(85), Some(Level::Danger));
    }
}
