//! `GetComposerState`: what the composer of one session may do now.

use std::sync::Arc;

use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_vendor_contract::composer::{self, ComposerFacts, ContextRefreshEvent, EnterAction, StoppedSession};
use fugue_vendor_contract::Capability;

use super::super::failure::Failed;
use super::super::start::CLAUDE;
use super::super::view::View;
use super::super::VendorSessions;
use super::{effort_option, permission_chip, permission_modes, vendor_wire, VendorChecks};

/// The most characters of the live line's word for the activity.
const MAX_ACTIVITY_LABEL: usize = 80;
/// The count of background subagents the line spells out.
const MAX_AGENTS_WORDED: u64 = 99;
const TASK_BACKGROUND_LABEL: &str = "Background";
const TASK_STOP_LABEL: &str = "Stop";
const SEND_NOW_LABEL: &str = "Send now";
const SEND_NOW_TOOLTIP: &str = "Claude stops what it is doing and takes your waiting messages now. A running command may be cut off.";

/// The vendor's word for what a running turn does, for the line at its tail.
fn activity_label(activity: &str) -> String {
    let name = activity.trim().replace('_', " ");
    let mut chars = name.chars();
    let Some(first) = chars.next() else { return String::new() };
    let label = first.to_uppercase().chain(chars).take(MAX_ACTIVITY_LABEL - 1).collect::<String>();
    label + "\u{2026}"
}

fn thinking_tokens_label(tokens: i64) -> String {
    if tokens <= 0 {
        return String::new();
    }
    let digits = tokens.to_string();
    let mut grouped = String::with_capacity(digits.len() * 4 / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    let noun = if tokens == 1 { "thinking token" } else { "thinking tokens" };
    format!("{grouped} {noun}")
}

/// The subagents still running while no turn runs; a stopped session has none left.
fn background_agents_label(state: &str, agents: u64) -> String {
    match agents {
        0 => String::new(),
        _ if state != "ready" => String::new(),
        1 => "1 subagent running in the background".to_owned(),
        2..=MAX_AGENTS_WORDED => format!("{agents} subagents running in the background"),
        _ => format!("{MAX_AGENTS_WORDED}+ subagents running in the background"),
    }
}

fn context_refresh() -> pb::ContextRefreshPolicy {
    let turn = |state| match state {
        "awaiting_approval" => pb::ComposerTurnState::COMPOSER_TURN_STATE_AWAITING_APPROVAL,
        _ => pb::ComposerTurnState::COMPOSER_TURN_STATE_RUNNING,
    };
    let event = |event| match event {
        ContextRefreshEvent::TurnEnd => pb::ContextRefreshEvent::CONTEXT_REFRESH_EVENT_TURN_END,
        ContextRefreshEvent::Compaction => pb::ContextRefreshEvent::CONTEXT_REFRESH_EVENT_COMPACTION,
        ContextRefreshEvent::ModelChange => pb::ContextRefreshEvent::CONTEXT_REFRESH_EVENT_MODEL_CHANGE,
    };
    pb::ContextRefreshPolicy {
        turn_states: composer::CONTEXT_TURN_STATES.map(|state| turn(state).into()).to_vec(),
        refresh_on: composer::CONTEXT_REFRESH_EVENTS.map(|at| event(at).into()).to_vec(),
        ..Default::default()
    }
}

impl VendorSessions {
    /// The effort menu and chip of a session whose vendor and model have effort. The listing is
    /// the one kept: this read never waits for the vendor or for files, and starts one for the
    /// next read.
    async fn session_effort(self: &Arc<Self>, out: &mut pb::GetComposerStateResponse, view: &View, capability: &Capability) {
        if !capability.effort {
            return;
        }
        let listing = self.listing_shown(&view.account_id).await;
        let base = composer::capability_efforts(true, &capability.effort_levels);
        let offered = composer::efforts_for_model(&base, listing.as_deref(), &view.model_id);
        let menu = composer::effort_menu(&offered, true);
        // Also without a menu: a model with no effort is why the effort went back to the default.
        out.effort_reset_note = self.released(&self.activity.effort_note(&view.session_id, &view.effort)).await;
        if menu.is_empty() {
            return;
        }
        let turn = matches!(view.state.as_str(), "running" | "awaiting_approval" | "waiting");
        let chip = composer::effort_chip(&view.effort, capability.effort_switch, turn, out.stopped);
        out.effort_options = menu.into_iter().map(effort_option).collect();
        out.effort_chip = pb::EffortChip {
            label: chip.label,
            pending: chip.pending,
            read_only: chip.read_only,
            tooltip: chip.tooltip.to_owned(),
            ..Default::default()
        }
        .into();
    }

    pub(in crate::services::vendor) async fn composer_state(
        self: &Arc<Self>,
        checks: &dyn VendorChecks,
        session: &str,
        exit_code: Option<i32>,
    ) -> Result<pb::GetComposerStateResponse, Failed> {
        // The probe first, so that nothing it waits for ages the session read after it.
        let checked = self.checked_capability(checks, CLAUDE).await;
        let view = self.view(session).await?;
        let served = view.vendor == CLAUDE;
        let capability = checked.filter(|_| served).unwrap_or_default();
        // What the vendor's adapter does, whatever the check found.
        let adapter = if served { self.adapter.capability() } else { Capability::default() };
        let stopped = composer::is_stopped_state(&view.state);
        // No session of a team is run here, so no session is locked for being a member.
        let resumes = stopped && !view.resume_only && composer::send_resumes(view.resumable, &view.session_id, "", "");
        let locked = match stopped && !resumes {
            true if view.resume_only => composer::RESUME_ONLY_LOCKED,
            true => composer::locked_text(view.resume_block),
            false => "",
        };
        let mode = &capability.mode;
        let chip = composer::permission_chip(&mode.info, mode.switch, &view.permission_mode, "", true);
        let enter = composer::decide_enter(&ComposerFacts {
            state: view.state.clone(),
            waiting_reason: view.waiting_reason.clone(),
            steer: adapter.steer,
            stopped,
            send_resumes: resumes,
            locked_text: locked.to_owned(),
            // The host holds no prompt: every served vendor steers.
            queued: 0,
        });
        let action = match enter.action {
            EnterAction::Send => pb::ComposerAction::COMPOSER_ACTION_SEND,
            EnterAction::Steer => pb::ComposerAction::COMPOSER_ACTION_STEER,
            EnterAction::Queue => pb::ComposerAction::COMPOSER_ACTION_QUEUE,
            EnterAction::Blocked => pb::ComposerAction::COMPOSER_ACTION_BLOCKED,
        };
        let control = adapter.background_task_control && !stopped;
        let label = |word: &str| if control { word.to_owned() } else { String::new() };
        // Only while a turn runs, and only where this process said it can.
        let turn_runs = matches!(view.state.as_str(), "running" | "awaiting_approval");
        let send_now = turn_runs && self.live(session).is_some_and(|live| live.offers_send_now());
        let hurried = |word: &str| if send_now { word.to_owned() } else { String::new() };
        // Only where the state does not say already that a turn runs, or that the session takes nothing.
        let own_turn = view.own_turn && view.state == "ready";
        let facts = pb::ComposerSession {
            vendor: vendor_wire(&view.vendor).into(),
            state: view.state.clone(),
            activity: view.activity.clone(),
            model: view.model.clone(),
            workspace_id: view.workspace_id.clone(),
            permission_mode: view.permission_mode.clone(),
            activity_label: activity_label(&view.activity),
            activity_thinking_tokens: view.activity_thinking_tokens,
            activity_thinking_tokens_label: thinking_tokens_label(view.activity_thinking_tokens),
            root_name: view.root_name.clone(),
            effort: view.effort.clone(),
            resumable: view.resumable,
            closable: view.state == "detached",
            background_task_control: control,
            task_background_label: label(TASK_BACKGROUND_LABEL),
            task_stop_label: label(TASK_STOP_LABEL),
            background_agents_label: background_agents_label(&view.state, if own_turn { 0 } else { view.background_agents }),
            own_turn,
            send_now_label: hurried(SEND_NOW_LABEL),
            send_now_tooltip: hurried(SEND_NOW_TOOLTIP),
            ..Default::default()
        };
        let mut out = pb::GetComposerStateResponse {
            stopped,
            send_resumes: resumes,
            context_refresh: context_refresh().into(),
            multi_agent_commands: composer::multi_agent_commands(&view.vendor).iter().map(|name| (*name).to_owned()).collect(),
            permission_options: permission_modes(&composer::permission_options(&mode.info, &[])),
            permission_chip: permission_chip(chip).into(),
            enter_action: action.into(),
            blocked_reason: if enter.action == EnterAction::Blocked { enter.reason } else { String::new() },
            session: facts.into(),
            queue_max: i32::try_from(composer::MAX_QUEUED_PROMPTS).unwrap_or(i32::MAX),
            ..Default::default()
        };
        if stopped {
            let notice = composer::stopped_notice(&StoppedSession {
                state: view.state.clone(),
                close_reason: view.close_reason.clone(),
                resumable: view.resumable,
                resume_block: view.resume_block.to_owned(),
                last_turn_unknown: view.last_turn_unknown,
                exit_code: exit_code.map(i64::from),
                display_name: composer::display_name(&view.vendor).to_owned(),
            });
            out.banner = pb::StoppedBanner {
                title: notice.title.to_owned(),
                reason: notice.reason,
                next: if view.resume_only { composer::RESUME_ONLY_NEXT } else { notice.next }.to_owned(),
                // A quiet stop says that sending resumes it, which is not so here.
                needs_banner: notice.needs_banner || view.resume_only,
                locked_text: locked.to_owned(),
                quiet_hint: composer::QUIET_STOP_HINT.to_owned(),
                resuming_hint: composer::RESUMING_HINT.to_owned(),
                ..Default::default()
            }
            .into();
        }
        out.takes_file_references = true;
        self.session_effort(&mut out, &view, &capability).await;
        let compaction = self.compaction(&view);
        out.compaction =
            compaction.map(|reason| pb::ComposerCompaction { disabled_reason: reason.to_owned(), ..Default::default() }).into();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_live_lines_are_worded_as_the_go_host_does() {
        assert_eq!(activity_label(" compacting_history "), "Compacting history\u{2026}");
        assert_eq!(activity_label("  "), "");
        assert_eq!(activity_label(&"a".repeat(200)).chars().count(), MAX_ACTIVITY_LABEL);
        assert_eq!(thinking_tokens_label(1), "1 thinking token");
        assert_eq!(thinking_tokens_label(1_234_567), "1,234,567 thinking tokens");
        assert_eq!(thinking_tokens_label(0), "");
        assert_eq!(background_agents_label("ready", 2), "2 subagents running in the background");
        assert_eq!(background_agents_label("ready", 100), "99+ subagents running in the background");
        assert_eq!(background_agents_label("running", 2), "");
    }
}
