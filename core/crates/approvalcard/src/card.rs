//! The card of one request, and the cards of a list kept within a response's budget. The port of
//! `approval_card.go`.

use fugue_interaction::MAX_NOTE_BYTES;

use crate::escape::{escape, escape_marked, mark_again, Escaped};
use crate::model::{ApprovalCard, CardAction, CardRisk};
use crate::risk::{relayed_level, Level};
use crate::view::{View, ViewOption};
use crate::{actions, form, preview, spoof, NAME_MAX_BYTES, RESPONSE_BUDGET_BYTES, SHORT_MAX_BYTES, TEXT_MAX_BYTES};

/// The tool of a team proposal, which the inbox does not answer.
const TEAM_PROPOSE_TOOL: &str = "fugue_team_propose";
/// The bytes a card costs beyond its strings.
const CARD_OVERHEAD: usize = 4 << 10;

impl ApprovalCard {
    /// Records what escaping found and gives the text.
    pub(crate) fn show(&mut self, escaped: Escaped) -> String {
        self.has_hidden_characters |= escaped.hidden;
        self.has_rtl_characters |= escaped.rtl;
        escaped.text
    }
}

fn card_risk(risk: &str, env_tag: &str) -> CardRisk {
    let (level, mut tone, wording) = match risk.to_lowercase().as_str() {
        "read" => ("low", "info", "Low risk"),
        "write" => ("medium", "warning", "Medium risk"),
        "destructive" | "external" | "high" => ("high", "danger", "High risk"),
        _ => ("unknown", "info", ""),
    };
    let env = env_tag.trim().to_lowercase();
    let unusual = !env.is_empty() && env != "dev";
    let mut parts = vec![wording.to_string()];
    if unusual {
        let production = env == "prod" || env == "production";
        parts.push(if production { "Production".to_string() } else { format!("Env {}", escape_marked(&env, 48, true).text) });
        if production || tone == "info" {
            tone = if production { "danger" } else { "warning" };
        }
    }
    parts.retain(|part| !part.is_empty());
    CardRisk { level, tone, careful: level == "high" || unusual, label: mark_again(&parts.join(" · "), SHORT_MAX_BYTES).text }
}

/// The label of a vendor's worker: only an id shaped like a UUID gets one, because the id is
/// untrusted.
fn worker_label(id: &str) -> String {
    let shaped = id.len() == 36
        && id.bytes().enumerate().all(|(at, b)| if matches!(at, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() });
    match id.get(..8) {
        Some(head) if shaped => format!("agy worker {}", head.to_ascii_lowercase()),
        _ => String::new(),
    }
}

/// The card of something the user is asked to do. It allows nothing: the one button declines, and
/// the start is on the screen the client opens for the request. A client that does not know the
/// kind shows the prompt and the body, and no button.
fn action_card(view: &View) -> ApprovalCard {
    let mut card = ApprovalCard {
        kind: "action",
        heading: "Action requested",
        answering_label: "Answering…",
        risk: card_risk(&view.risk, &view.env_tag),
        ..ApprovalCard::default()
    };
    card.title = card.show(escape_marked(view.summary.trim(), SHORT_MAX_BYTES, true));
    let prompt = escape(&view.summary, TEXT_MAX_BYTES, true);
    card.prompt_truncated = prompt.truncated;
    card.prompt = card.show(prompt);
    let body = escape(&view.body, TEXT_MAX_BYTES, true);
    card.body_truncated = body.truncated;
    card.body = card.show(body);
    let label = "Decline".to_string();
    card.actions = vec![CardAction { id: "deny".to_string(), label, outcome: "denied", emphasis: "secondary", ..CardAction::default() }];
    card.mixed_script = card.has_rtl_characters || spoof::view_is_spoofed(view);
    card
}

/// The card of a pending request.
pub fn build_card(view: &View) -> ApprovalCard {
    if view.kind == "action" {
        return action_card(view);
    }
    let kind = match view.kind.as_str() {
        "select" => "select",
        "question" if view.tool.trim() == TEAM_PROPOSE_TOOL => "team_proposal",
        "question" => "question",
        _ => "confirm",
    };
    let heading = match kind {
        "question" => "Agent question",
        "select" => "Selection required",
        "team_proposal" => "Team proposal",
        _ => "Approval required",
    };
    let mut card = ApprovalCard {
        kind,
        heading,
        answering_label: "Answering…",
        worker_label: worker_label(&view.worker_id),
        risk: card_risk(&view.risk, &view.env_tag),
        ..ApprovalCard::default()
    };
    // A subagent is told apart by what it was started to do, which a model wrote: it stands in quotes,
    // none of its own, and is escaped like a title.
    let name = card.show(escape_marked(view.worker_name.trim(), NAME_MAX_BYTES, true));
    if !name.is_empty() {
        card.worker_label = format!("Subagent: \"{}\"", name.replace('"', "'"));
    }
    // The label of the risk shows the tag: what it escapes is flagged on the card.
    let _ = card.show(escape_marked(view.env_tag.trim(), SHORT_MAX_BYTES, true));
    card.title = card.show(escape_marked(view.tool.trim(), SHORT_MAX_BYTES, true));
    if view.kind != "confirm" {
        if card.title.is_empty() {
            card.title = "Question".to_string();
        }
        let prompt = escape(&view.summary, TEXT_MAX_BYTES, true);
        card.prompt_truncated = prompt.truncated;
        card.prompt = format!("Asked you: {}", card.show(prompt));
        form::apply(view, &mut card);
    } else {
        if card.risk.level == "unknown" {
            match relayed_level(view) {
                Level::Medium => card.risk = card_risk("write", &view.env_tag),
                Level::High => card.risk = card_risk("high", &view.env_tag),
                Level::Unknown => {}
            }
        }
        card.deny_note_max_bytes = MAX_NOTE_BYTES;
        if card.title.is_empty() {
            card.title = "Approval request".to_string();
        }
        if view.summary.trim() != view.tool.trim() {
            let summary = escape(&view.summary, TEXT_MAX_BYTES, true);
            card.summary_truncated = summary.truncated;
            card.summary = card.show(summary);
        }
        let unknown = card_risk(&view.risk, "").level == "unknown";
        card.actions = actions::confirm_actions(view, card.risk.careful, unknown, &mut card);
        card.preview = preview::card_preview(&view.tool, &view.detail, &view.body);
        card.has_hidden_characters |= card.preview.has_hidden_characters;
        card.has_rtl_characters |= card.preview.has_rtl_characters;
    }
    card.mixed_script = card.has_rtl_characters || spoof::view_is_spoofed(view);
    card
}

fn options_size(options: &[ViewOption]) -> usize {
    options.iter().map(|o| o.id.len() + o.label.len() + o.description.len()).sum()
}

/// The long strings a request and its card put on the wire.
pub(crate) fn wire_size(view: &View, card: &ApprovalCard) -> usize {
    let raw = view.detail.len() + view.body.len() + view.summary.len() + view.grant_scope_label.len() + options_size(&view.options);
    let asked: usize = view.questions.iter().map(|q| q.prompt.len() + q.header.len() + options_size(&q.options)).sum();
    let actions: usize = card.actions.iter().map(|a| a.label.len() + a.option_id.len() + a.explanation.len()).sum();
    let forms: usize = card
        .questions
        .iter()
        .map(|q| {
            let options: usize = q.options.iter().map(|o| o.id.len() + o.label.len() + o.description.len()).sum();
            q.question_id.len() + q.header.len() + q.prompt.len() + options
        })
        .sum();
    let shown = card.summary.len() + card.body.len() + card.preview.text.len() + card.preview.full_input.len();
    raw + asked + actions + forms + shown + CARD_OVERHEAD
}

/// The cards of one list. Past the budget a request still lists, its full input dropped and said
/// so, which keeps the response under the client's message cap.
pub fn build_cards(views: &[View]) -> Vec<ApprovalCard> {
    within_budget(views.iter().map(|view| (view, build_card(view))))
}

/// Drops the full input of the cards that would take the list past its budget.
pub(crate) fn within_budget<'a>(built: impl Iterator<Item = (&'a View, ApprovalCard)>) -> Vec<ApprovalCard> {
    let mut used = 0;
    built
        .map(|(view, mut card)| {
            let mut size = wire_size(view, &card);
            if used + size > RESPONSE_BUDGET_BYTES && !card.preview.full_input.is_empty() {
                size -= card.preview.full_input.len();
                card.preview.full_input = String::new();
                card.preview.full_input_omitted = true;
            }
            used += size;
            card
        })
        .collect()
}
