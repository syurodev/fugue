//! The demo's composer host (FUG-578): with `FUGUE_DEMO=1` there is no host, so this answers each composer command with
//! made-up values in the host's shape, and picks change them, so the chips, their panel, the queue and the glide of a new
//! session can be seen and photographed. `FUGUE_DEMO_COMPOSER` sets what an open session is doing: unset for idle,
//! `running` (Enter steers), `queued` (a vendor that queues, with two prompts held) or `sending` (a Send is never answered,
//! so it stays on its way and Stop is offered for it). The words are made up here.

use fugue_hostlink::{
    Choice, ComposerCommand, ComposerUpdate, Draft, EffortChip, Enter, Level, Mode, ModeChip, ModelGroup, ModelRow, QueuedPrompt,
    RpcFailure, SessionComposer, SessionInfo, Started, VendorKind, Write,
};
use gpui::Context;

use crate::composer::ComposerStore;
use crate::demo_controls::DemoControls;
use crate::demo_stopped::{demo as demo_stopped, Demo};

/// The session a demo draft "starts": a demo session no slot shows at launch.
const STARTED_SESSION: &str = "sess-codex-ipc";

const LEVELS: [(&str, &str); 4] = [("", "Auto"), ("low", "Low"), ("medium", "Medium"), ("high", "High")];
/// Claude's own mode ids and labels, so the menu shows what it shows with a real host. `auto` approves by itself.
const MODES: [(&str, &str); 4] = [("default", "Default"), ("acceptEdits", "Accept edits"), ("plan", "Plan"), ("auto", "Auto")];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Doing {
    Idle,
    Running,
    Queued,
    Sending,
}

#[derive(Debug)]
pub(crate) struct DemoComposer {
    doing: Doing,
    vendor: VendorKind,
    model: String,
    effort: String,
    mode: String,
    queue: Vec<(u32, String)>,
    next_prompt: u32,
    seq: u64,
    pub(crate) controls: DemoControls,
}

fn demo_multi_agent() -> Vec<String> {
    crate::controls_store::DRAFT_MULTI_AGENT.map(str::to_owned).into()
}

fn label<'a>(rows: &'a [(&'a str, &'a str)], id: &'a str) -> &'a str {
    rows.iter().find(|(key, _)| *key == id).map_or(id, |(_, label)| label)
}

fn rows(list: &[(&str, &str)], checked: &str) -> Vec<ModelRow> {
    list.iter()
        .map(|(id, label)| ModelRow {
            is_default: id.is_empty(),
            id: (*id).into(),
            label: (*label).into(),
            sub: if id.is_empty() { "Sonnet 5.6".into() } else { String::new() },
            checked: *id == checked,
        })
        .collect()
}

fn levels() -> Vec<Level> {
    LEVELS.iter().map(|(id, label)| Level { id: (*id).into(), label: (*label).into() }).collect()
}

fn modes() -> Vec<Mode> {
    MODES.iter().map(|(id, label)| Mode { id: (*id).into(), label: (*label).into(), auto_approves: *id == "auto" }).collect()
}

fn mode_chip(mode: &str) -> ModeChip {
    ModeChip { label: label(&MODES, mode).into(), auto_approves: mode == "auto", ..ModeChip::default() }
}

fn draft_of(choice: Choice) -> Draft {
    let claude = [("", "Default"), ("claude-sonnet-5-6", "Sonnet 5.6"), ("claude-opus-5-6", "Opus 5.6"), ("claude-haiku-5-5", "Haiku 5.5")];
    let older = [("claude-sonnet-5", "Sonnet 5"), ("claude-opus-5", "Opus 5")];
    let codex = [("gpt-5-codex", "gpt-5-codex"), ("gpt-5", "gpt-5")];
    let agy = [("gemini-pro", "Gemini Pro"), ("gemini-flash", "Gemini Flash")];
    let group = |vendor, title: &str, list: &[(&str, &str)], more: &[(&str, &str)], reason: &str| ModelGroup {
        vendor,
        title: title.into(),
        reason: reason.into(),
        rows: rows(list, &choice.model),
        more: rows(more, &choice.model),
        loading: false,
    };
    let groups = vec![
        group(VendorKind::Claude, "Claude", &claude, &older, ""),
        group(VendorKind::Codex, "Codex", &codex, &[], ""),
        group(VendorKind::Agy, "Antigravity", &agy, &[], "Signed out. Sign in from Accounts."),
    ];
    let chip_model = groups
        .iter()
        .flat_map(|g| g.rows.iter().chain(&g.more))
        .find(|r| r.checked)
        .map_or_else(|| choice.model.clone(), |r| r.label.clone());
    let folder = if choice.root_name.is_empty() { "desktop-gpui".to_owned() } else { choice.root_name.clone() };
    Draft {
        send_blocked: false,
        send_hint: String::new(),
        groups,
        recent_models: vec!["claude-sonnet-5-6".into(), "claude-opus-5-6".into()],
        chip_model,
        chip_effort: label(&LEVELS, &choice.effort).into(),
        effort_supported: true,
        effort_options: levels(),
        effort_reset_note: String::new(),
        modes: modes(),
        mode_chip: mode_chip(&choice.permission_mode),
        workspace_name: "fugue".into(),
        folder_name: folder,
        usable_roots: vec!["desktop-gpui".into(), "internal".into(), "(root)".into()],
        takes_file_references: true,
        choice,
    }
}

fn default_choice(workspace_id: &str) -> Choice {
    Choice {
        vendor: Some(VendorKind::Claude),
        model: "claude-sonnet-5-6".into(),
        effort: "high".into(),
        permission_mode: "default".into(),
        workspace_id: workspace_id.into(),
        root_name: "desktop-gpui".into(),
    }
}

impl DemoComposer {
    pub(crate) fn from_env() -> Self {
        let doing = match std::env::var("FUGUE_DEMO_COMPOSER").as_deref() {
            Ok("running") => Doing::Running,
            Ok("queued") => Doing::Queued,
            Ok("sending") => Doing::Sending,
            _ => Doing::Idle,
        };
        let queued = doing == Doing::Queued;
        let queue = if queued {
            vec![(1, "Then update the README section on motion".to_owned()), (2, "Run clippy on ui-kit".to_owned())]
        } else {
            Vec::new()
        };
        let vendor = match std::env::var("FUGUE_DEMO_VENDOR").as_deref() {
            Ok("agy") => VendorKind::Agy,
            _ if queued => VendorKind::Codex,
            _ => VendorKind::Claude,
        };
        Self {
            doing,
            vendor,
            controls: DemoControls::new(vendor),
            model: if queued { "gpt-5-codex".into() } else { "claude-sonnet-5-6".into() },
            effort: if queued { String::new() } else { "high".into() },
            mode: "default".into(),
            queue,
            next_prompt: 3,
            seq: 0,
        }
    }

    fn session(&self) -> SessionComposer {
        let working = matches!(self.doing, Doing::Running | Doing::Queued);
        let effort = self.vendor == VendorKind::Claude;
        SessionComposer {
            modes: modes(),
            mode_chip: mode_chip(&self.mode),
            effort_options: if effort { levels() } else { Vec::new() },
            effort_chip: EffortChip {
                label: label(&LEVELS, &self.effort).into(),
                tooltip: if working { "Applies from the next turn".into() } else { "Reasoning effort".into() },
                ..EffortChip::default()
            },
            enter: match self.doing {
                Doing::Idle | Doing::Sending => Enter::Send,
                Doing::Running => Enter::Steer,
                Doing::Queued => Enter::Queue,
            },
            queue: self.queue.iter().map(|(id, text)| QueuedPrompt { id: id.to_string(), preview: text.clone() }).collect(),
            queue_max: 10,
            session: SessionInfo {
                vendor: Some(self.vendor),
                state: if working { "running".into() } else { "ready".into() },
                model: self.model.clone(),
                workspace_id: "demo".into(),
                root_name: "desktop-gpui".into(),
                permission_mode: self.mode.clone(),
                effort: self.effort.clone(),
                ..SessionInfo::default()
            },
            multi_agent_commands: if self.vendor == VendorKind::Agy { demo_multi_agent() } else { Vec::new() },
            compaction: effort.then(|| if working { "Wait for the turn to finish.".into() } else { String::new() }),
            takes_file_references: true,
            ..SessionComposer::default()
        }
    }

    fn written(op: Write, session_id: String) -> Vec<ComposerUpdate> {
        vec![ComposerUpdate::Written { op, session_id, result: Ok(()) }]
    }

    fn answer(&mut self, command: ComposerCommand) -> Vec<ComposerUpdate> {
        self.seq += 1;
        match command {
            // A search that is still looking, for a test to answer itself.
            ComposerCommand::Menu { read: fugue_hostlink::MenuRead::Named { name, .. }, .. } if name == "slow.md" => Vec::new(),
            ComposerCommand::Menu { ticket, session_id, requester, read } => {
                let result = crate::demo_menu::answer(&read).map(Box::new).map_err(|()| RpcFailure { code: "not_found".into() });
                vec![ComposerUpdate::Menu { ticket, session_id, requester, result }]
            }
            ComposerCommand::CheckFiles { ticket, session_id, requester, vendor, files } => {
                let result = Ok(crate::demo_files::verdicts(vendor, &files));
                vec![ComposerUpdate::Checked { ticket, session_id, requester, result }]
            }
            ComposerCommand::ReadSession { session_id } => {
                if demo_stopped() != Demo::Off {
                    return Vec::new();
                }
                vec![ComposerUpdate::State { seq: self.seq, session_id, result: Ok(Box::new(self.session())) }]
            }
            ComposerCommand::ReadDraft { workspace_id, choice, session_id, requester } => {
                let choice = choice.unwrap_or_else(|| default_choice(&workspace_id));
                let result = Ok(Box::new(draft_of(choice)));
                vec![ComposerUpdate::Draft { seq: self.seq, workspace_id, session_id, result, requester }]
            }
            ComposerCommand::Start { send_id, spec, requester, .. } => {
                let started = Started { session_id: STARTED_SESSION.into(), send_id, sent: Ok(()), said: None };
                vec![ComposerUpdate::Started { workspace_id: spec.workspace_id, result: Ok(started), requester }]
            }
            ComposerCommand::Send { .. } if self.doing == Doing::Sending => Vec::new(),
            ComposerCommand::Send { session_id, .. } => Self::written(Write::Send, session_id),
            ComposerCommand::Steer { session_id, .. } => Self::written(Write::Steer, session_id),
            ComposerCommand::QueuePrompt { session_id, text, .. } => {
                self.queue.push((self.next_prompt, text));
                self.next_prompt += 1;
                Self::written(Write::QueuePrompt, session_id)
            }
            ComposerCommand::CancelPrompts { session_id, prompt_id, .. } => {
                self.queue.retain(|(id, _)| !prompt_id.is_empty() && id.to_string() != prompt_id);
                Self::written(Write::CancelPrompts, session_id)
            }
            // The held Send ends as one the host held back: the text stays.
            ComposerCommand::Interrupt { session_id, .. } if self.doing == Doing::Sending => {
                let held = Err(RpcFailure { code: "canceled".into() });
                let mut updates = vec![ComposerUpdate::Written { op: Write::Send, session_id: session_id.clone(), result: held }];
                updates.extend(Self::written(Write::Interrupt, session_id));
                updates
            }
            ComposerCommand::Interrupt { session_id, .. } => {
                self.doing = Doing::Idle;
                self.queue.clear();
                Self::written(Write::Interrupt, session_id)
            }
            ComposerCommand::SetMode { session_id, mode, .. } => {
                self.mode = mode;
                Self::written(Write::SetMode, session_id)
            }
            ComposerCommand::SetModel { session_id, model, .. } => {
                self.model = model;
                Self::written(Write::SetModel, session_id)
            }
            ComposerCommand::Compact { session_id, .. } => Self::written(Write::Compact, session_id),
            ComposerCommand::SetEffort { session_id, effort, .. } => {
                self.effort = effort;
                Self::written(Write::SetEffort, session_id)
            }
            ComposerCommand::BackgroundTask { .. }
            | ComposerCommand::StopTask { .. }
            | ComposerCommand::CancelQueued { .. }
            | ComposerCommand::Resume { .. }
            | ComposerCommand::Close { .. }
            | ComposerCommand::SendNow { .. } => Vec::new(),
        }
    }
}

impl ComposerStore {
    /// The demo's `sending`: a Send goes to the demo host, not straight into the transcript, and stays on its way.
    pub fn demo_holds_sends(&self) -> bool {
        self.demo.as_ref().is_some_and(|demo| demo.doing == Doing::Sending)
    }

    /// The demo host's answer to one command, applied at once.
    pub(crate) fn demo_answer(&mut self, command: ComposerCommand, cx: &mut Context<Self>) {
        let requester = self.requester();
        let Some(demo) = self.demo.as_mut() else { return };
        for update in demo.answer(command.stamped(requester)) {
            self.apply(update, cx);
        }
        cx.notify();
    }

    /// The demo only: the shown session is now stopped and resumable, or running. For the view tests and the screenshots,
    /// which have no host.
    pub fn demo_set_stopped(&mut self, stopped: bool, cx: &mut Context<Self>) {
        let crate::composer_model::Target::Session(id) = self.state.target().clone() else { return };
        let answer = if stopped { crate::demo_stopped::answer() } else { SessionComposer::default() };
        let seq = self.state.host_seq + 1;
        self.state.on_state(seq, &id, Ok(answer));
        cx.notify();
    }

    /// The demo's stopped session (`FUGUE_DEMO_STOPPED`, see `demo_stopped.rs`): the composer of a shown session is answered as a
    /// host would for a detached one, and `pending` presses Resume, which no host answers.
    pub(crate) fn demo_stopped(&mut self, cx: &mut Context<Self>) {
        if self.host.is_some() {
            return;
        }
        let crate::composer_model::Target::Session(id) = self.state.target().clone() else { return };
        let demo = demo_stopped();
        if demo == Demo::Off || self.state.host().is_some() {
            return;
        }
        let seq = self.state.host_seq + 1;
        self.state.on_state(seq, &id, Ok(crate::demo_stopped::answer()));
        if demo == Demo::Pending {
            self.resume(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_ends_the_held_send_with_a_failure() {
        let mut demo = DemoComposer { doing: Doing::Sending, ..DemoComposer::from_env() };
        let send = ComposerCommand::Send { command_id: "c1".into(), session_id: "s1".into(), text: "hi".into(), files: Vec::new() };
        assert!(demo.answer(send).is_empty());
        let updates = demo.answer(ComposerCommand::Interrupt { command_id: "c2".into(), session_id: "s1".into() });
        assert!(matches!(
            updates.as_slice(),
            [
                ComposerUpdate::Written { op: Write::Send, result: Err(_), .. },
                ComposerUpdate::Written { op: Write::Interrupt, result: Ok(()), .. }
            ]
        ));
    }
}
