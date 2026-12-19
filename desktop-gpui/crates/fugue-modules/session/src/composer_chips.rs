//! The composer's chips (FUG-413, FUG-414): the workspace, model, effort and permission-mode chips of the shown target and the menu rows the
//! host's groups become. The values are the host's; nothing here decides what may be picked.

use std::rc::Rc;

use gpui::App;
use gpui_kit_assets::IconName as Lucide;

use fugue_store::{ComposerTarget, DraftView, ModelGroup};

use crate::composer::Composer;
use crate::composer_menu::{menu_chip, Chip, MenuEntry};

/// The host's model rows of each group, as menu entries. A dimmed group (the host's reason) has rows nobody can pick.
fn model_entries(groups: &[ModelGroup], pick: &impl Fn(fugue_store::VendorKind, &str) -> Rc<dyn Fn(&mut App)>) -> Vec<MenuEntry> {
    let mut out = Vec::new();
    for group in groups {
        if !out.is_empty() {
            out.push(MenuEntry::Divider);
        }
        let reason = if group.reason.is_empty() && group.loading { "Loading models...".to_owned() } else { group.reason.clone() };
        out.push(MenuEntry::Header { title: group.title.clone(), reason, indent: false });
        let row = |indent: bool| {
            move |r: &fugue_store::ModelRow| MenuEntry::Row {
                label: r.label.clone(),
                sub: r.sub.clone(),
                checked: r.checked,
                indent,
                why_not: group.reason.clone(),
                on_pick: group.reason.is_empty().then(|| pick(group.vendor, &r.id)),
            }
        };
        out.extend(group.rows.iter().map(row(false)));
        if !group.more.is_empty() {
            out.push(MenuEntry::Header { title: format!("More {} models", group.title), reason: String::new(), indent: true });
            out.extend(group.more.iter().map(row(true)));
        }
    }
    out
}

impl Composer {
    /// The mode, model and effort chips of the shown target, from what the host offers.
    pub(crate) fn chips(&self, cx: &App) -> Vec<gpui::AnyElement> {
        let store = self.store.clone();
        let st = store.read(cx).state();
        if !store.read(cx).is_live() {
            return Vec::new();
        }
        let busy = st.busy();
        let mut chips = Vec::new();
        let on_open = {
            let store = store.clone();
            move |cx: &mut App| store.update(cx, |s, cx| s.open_model_menu(cx))
        };
        match st.target() {
            ComposerTarget::Draft(_) => {
                let Some(draft) = st.draft() else { return chips };
                chips.push(self.workspace_chip(draft, busy, cx));
                chips.push(self.draft_model_chip(draft, busy, on_open, cx));
                if draft.effort_supported {
                    chips.push(self.effort_chip(draft, busy, cx));
                }
                let modes: Vec<(String, String, bool)> =
                    draft.modes.iter().map(|m| (m.id.clone(), m.label.clone(), m.id == draft.choice.permission_mode)).collect();
                let pick_store = store.clone();
                chips.push(self.mode_chip(
                    &draft.mode_chip.label,
                    modes,
                    !busy,
                    move |id, cx| {
                        pick_store.update(cx, |s, cx| s.pick_draft_mode(id, cx));
                    },
                    cx,
                ));
            }
            ComposerTarget::Session(_) => {
                if let (Some(host), Some(info)) = (st.host(), st.info()) {
                    let modes: Vec<(String, String, bool)> =
                        host.modes.iter().map(|m| (m.id.clone(), m.label.clone(), m.id == info.permission_mode)).collect();
                    let pick_store = store.clone();
                    let enabled = !busy && !host.mode_chip.read_only;
                    chips.push(self.mode_chip(
                        &host.mode_chip.label,
                        modes,
                        enabled,
                        move |id, cx| {
                            pick_store.update(cx, |s, cx| s.set_mode(id, cx));
                        },
                        cx,
                    ));
                }
                if let Some(info) = st.info() {
                    let pick_store = store.clone();
                    let pick = move |_: fugue_store::VendorKind, id: &str| -> Rc<dyn Fn(&mut App)> {
                        let (store, id) = (pick_store.clone(), id.to_owned());
                        Rc::new(move |cx: &mut App| store.update(cx, |s, cx| s.set_model(&id, cx)))
                    };
                    let groups: Vec<ModelGroup> = st
                        .models()
                        .map(|d| d.groups.iter().filter(|g| Some(g.vendor) == info.vendor).cloned().collect())
                        .unwrap_or_default();
                    let entries = if groups.is_empty() {
                        vec![MenuEntry::Header { title: "Models".into(), reason: "Loading models...".into(), indent: false }]
                    } else {
                        model_entries(&groups, &pick)
                    };
                    let label = if info.model.is_empty() { "Default model" } else { info.model.as_str() };
                    let chip = Chip { id: "composer-model", icon: Lucide::Cpu, tip: "Model", label, enabled: !busy };
                    chips.push(menu_chip(&chip, entries, on_open, cx));
                }
            }
            ComposerTarget::None => {}
        }
        chips
    }

    /// The workspace the draft starts in and the folder it runs in, both the host's. With more than one usable folder the
    /// chip picks among them; "Pick one of its folders" in the host's hint points here.
    fn workspace_chip(&self, draft: &DraftView, busy: bool, cx: &App) -> gpui::AnyElement {
        let store = self.store.clone();
        let entries: Vec<MenuEntry> = draft
            .usable_roots
            .iter()
            .map(|root| {
                let (store, name) = (store.clone(), root.clone());
                MenuEntry::Row {
                    label: root.clone(),
                    sub: String::new(),
                    checked: *root == draft.folder_name,
                    indent: false,
                    why_not: String::new(),
                    on_pick: Some(Rc::new(move |cx: &mut App| store.update(cx, |s, cx| s.pick_root(&name, cx)))),
                }
            })
            .collect();
        let label = match (draft.workspace_name.as_str(), draft.folder_name.as_str()) {
            ("", "") => "Workspace".to_owned(),
            (workspace, "") => workspace.to_owned(),
            ("", folder) => folder.to_owned(),
            (workspace, folder) => format!("{workspace} / {folder}"),
        };
        let chip = Chip {
            id: "composer-workspace",
            icon: Lucide::FolderOpen,
            tip: "Workspace and folder",
            label: &label,
            enabled: !busy && draft.usable_roots.len() > 1,
        };
        menu_chip(&chip, entries, |_| {}, cx)
    }

    fn draft_model_chip(&self, draft: &DraftView, busy: bool, on_open: impl Fn(&mut App) + 'static, cx: &App) -> gpui::AnyElement {
        let store = self.store.clone();
        let pick = move |vendor: fugue_store::VendorKind, id: &str| -> Rc<dyn Fn(&mut App)> {
            let (store, id) = (store.clone(), id.to_owned());
            Rc::new(move |cx: &mut App| store.update(cx, |s, cx| s.pick_model(vendor, &id, cx)))
        };
        let label = if draft.chip_model.is_empty() { "Model" } else { draft.chip_model.as_str() };
        let chip = Chip { id: "composer-model", icon: Lucide::Cpu, tip: "Model", label, enabled: !busy };
        menu_chip(&chip, model_entries(&draft.groups, &pick), on_open, cx)
    }

    fn effort_chip(&self, draft: &DraftView, busy: bool, cx: &App) -> gpui::AnyElement {
        let store = self.store.clone();
        let entries = draft
            .effort_options
            .iter()
            .map(|level| {
                let (store, id) = (store.clone(), level.id.clone());
                MenuEntry::Row {
                    label: level.label.clone(),
                    sub: String::new(),
                    checked: level.id == draft.choice.effort,
                    indent: false,
                    why_not: String::new(),
                    on_pick: Some(Rc::new(move |cx: &mut App| store.update(cx, |s, cx| s.pick_effort(&id, cx)))),
                }
            })
            .collect();
        let label = if draft.chip_effort.is_empty() { "Auto" } else { draft.chip_effort.as_str() };
        let chip = Chip { id: "composer-effort", icon: Lucide::Gauge, tip: "Effort", label, enabled: !busy };
        menu_chip(&chip, entries, |_| {}, cx)
    }

    fn mode_chip(
        &self,
        label: &str,
        modes: Vec<(String, String, bool)>,
        enabled: bool,
        pick: impl Fn(&str, &mut App) + 'static,
        cx: &App,
    ) -> gpui::AnyElement {
        let pick = Rc::new(pick);
        let entries = modes
            .into_iter()
            .map(|(id, label, checked)| {
                let pick = pick.clone();
                MenuEntry::Row {
                    label,
                    sub: String::new(),
                    checked,
                    indent: false,
                    why_not: String::new(),
                    on_pick: Some(Rc::new(move |cx: &mut App| pick(&id, cx))),
                }
            })
            .collect();
        let label = if label.is_empty() { "Mode" } else { label };
        let chip = Chip { id: "composer-mode", icon: Lucide::ShieldCheck, tip: "Permission mode", label, enabled };
        menu_chip(&chip, entries, |_| {}, cx)
    }
}
