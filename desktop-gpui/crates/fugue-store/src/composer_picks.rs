//! The picks of a draft and the switches of a running session (mode, model, effort): what the user changes without
//! sending a prompt. A continuation of `composer_model.rs`.

use fugue_hostlink::{Choice, ComposerCommand, VendorKind};

use crate::composer_model::{ComposerState, Op};

impl ComposerState {
    // ---- picks in a draft: the host computes the menus for the new choice ----

    fn pick(&mut self, change: impl FnOnce(&mut Choice)) -> Vec<ComposerCommand> {
        let Some(draft) = &self.draft else { return Vec::new() };
        let mut choice = self.picked.clone().unwrap_or_else(|| draft.choice.clone());
        change(&mut choice);
        self.picked = Some(choice);
        self.read_draft()
    }

    /// A model row of a vendor's group; another vendor resets the model and effort first.
    pub fn pick_model(&mut self, vendor: VendorKind, model: &str) -> Vec<ComposerCommand> {
        self.pick(|c| {
            if c.vendor != Some(vendor) {
                c.vendor = Some(vendor);
                c.effort.clear();
                c.permission_mode.clear();
            }
            model.clone_into(&mut c.model);
        })
    }

    pub fn pick_effort(&mut self, effort: &str) -> Vec<ComposerCommand> {
        self.pick(|c| effort.clone_into(&mut c.effort))
    }

    pub fn pick_draft_mode(&mut self, mode: &str) -> Vec<ComposerCommand> {
        self.pick(|c| mode.clone_into(&mut c.permission_mode))
    }

    /// A folder of the draft's workspace, one the host listed as usable.
    pub fn pick_root(&mut self, root: &str) -> Vec<ComposerCommand> {
        if !self.draft.as_ref().is_some_and(|d| d.usable_roots.iter().any(|r| r == root)) {
            return Vec::new();
        }
        self.pick(|c| root.clone_into(&mut c.root_name))
    }

    /// A mode the host offered for this session.
    pub fn set_mode(&mut self, mode: &str, fresh: &str) -> Option<ComposerCommand> {
        let offered = self.host.as_ref().is_some_and(|h| !h.mode_chip.read_only && h.modes.iter().any(|m| m.id == mode));
        if !offered {
            return None;
        }
        let mode = mode.to_owned();
        self.session_write(Op::SetMode, fresh, |command_id, session_id| ComposerCommand::SetMode { command_id, session_id, mode })
    }

    /// A model the host offered for this session's vendor; an empty one is the vendor's default.
    pub fn set_model(&mut self, model: &str, fresh: &str) -> Option<ComposerCommand> {
        let vendor = self.info().and_then(|i| i.vendor);
        let offered = self.models.as_ref().is_some_and(|d| {
            d.groups
                .iter()
                .filter(|g| Some(g.vendor) == vendor && g.reason.is_empty())
                .any(|g| g.rows.iter().chain(&g.more).any(|r| if model.is_empty() { r.is_default } else { r.id == model }))
        });
        if !offered {
            return None;
        }
        let model = model.to_owned();
        self.session_write(Op::SetModel, fresh, |command_id, session_id| ComposerCommand::SetModel { command_id, session_id, model })
    }

    /// A model id the user typed ("Custom model…"): the host decides whether the session takes it.
    pub fn set_custom_model(&mut self, model: &str, fresh: &str) -> Option<ComposerCommand> {
        let model = model.trim();
        if model.is_empty() || self.info().is_none() {
            return None;
        }
        let model = model.to_owned();
        self.session_write(Op::SetModel, fresh, |command_id, session_id| ComposerCommand::SetModel { command_id, session_id, model })
    }

    /// An effort level the host offered for this session, while it takes a change; an empty one is Auto.
    pub fn set_effort(&mut self, effort: &str, fresh: &str) -> Option<ComposerCommand> {
        let offered = self.host.as_ref().is_some_and(|h| !h.effort_chip.read_only && h.effort_options.iter().any(|l| l.id == effort));
        if !offered {
            return None;
        }
        let effort = effort.to_owned();
        self.session_write(Op::SetEffort, fresh, |command_id, session_id| ComposerCommand::SetEffort { command_id, session_id, effort })
    }
}
