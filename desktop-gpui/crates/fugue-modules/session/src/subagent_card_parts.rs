//! What the subagent card shows (FUG-590): a snapshot of the store and the header, rows and footer made of it.
//! Behind a locked vault only the state of each run is drawn.

use fugue_store::{SessionStore, SubagentNowBar, SubagentRun, SubagentsStore};
use gpui::prelude::*;
use gpui::{App, Context, Div, Entity, SharedString};
use gpui_kit_assets::IconName as Lucide;

use ui_kit::{lucide, spinner, Tokens, ICON_SM};

use crate::card_parts::{body, mark_slot, one_line, Body, Head, Layout, Line};
use crate::subagent_card::SubagentCard;
use crate::subagents_header::{Face, Status, PILL_RUNS};
use crate::subagents_now_bar::now_bar_box;
use crate::tree_row::mark_letter;

/// The rows built at most; the rest are behind the slot's list.
const MAX_ROWS: usize = 50;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Running,
    Finished,
    Failed,
    Stopped,
}

impl Phase {
    fn of(run: &SubagentRun) -> Self {
        match run.phase.as_str() {
            _ if run.is_active() => Self::Running,
            "finished" => Self::Finished,
            "failed" => Self::Failed,
            _ => Self::Stopped,
        }
    }
}

struct Row {
    id: String,
    title: SharedString,
    detail: SharedString,
    danger: bool,
    phase: Phase,
    face: Face,
}

/// The second line of a row: who runs the subagent, then what it is doing.
fn second_line(run: &SubagentRun) -> String {
    let parts = [run.agent_label.as_str(), run.status_line.as_str()];
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" \u{00b7} ")
}

/// One render's view of the store.
pub(crate) struct Card {
    /// The lead first, then the runs the pill shows.
    pub(crate) faces: Vec<Face>,
    pub(crate) overflow: Option<SharedString>,
    pub(crate) label: SharedString,
    pub(crate) tooltip: SharedString,
    title: SharedString,
    leads: SharedString,
    pub(crate) working: i64,
    rows: Vec<Row>,
    /// The runs not built.
    rest: usize,
    now: Option<SubagentNowBar>,
}

fn face(run: &SubagentRun, locked: bool) -> Face {
    let status = match run.avatar.status.as_str() {
        "active" => Some(Status::Active),
        "danger" => Some(Status::Danger),
        _ => None,
    };
    // The initial is the first letter of the title, which is content.
    let initial = if locked { SharedString::default() } else { one_line(&run.avatar.initial) };
    Face::Run { initial, tint: run.avatar.tint, status }
}

impl Card {
    /// `None` when the session has no subagents. `with_rows` builds the card's rows; the closed pill needs none.
    pub(crate) fn read(
        store: &Entity<SubagentsStore>,
        sessions: &Entity<SessionStore>,
        session_id: &str,
        with_rows: bool,
        cx: &App,
    ) -> Option<Self> {
        let state = store.read(cx).state();
        let list = state.list();
        if list.total <= 0 {
            return None;
        }
        let locked = state.locked();
        let ordered = state.ordered_runs();
        let tree = sessions.read(cx).tree();
        let lead = tree.find_session(session_id).and_then(|(_, row)| mark_letter(row.vendor));
        let mut faces = vec![Face::Mark(lead, None)];
        faces.extend(ordered.iter().take(PILL_RUNS).map(|run| face(run, locked)));
        let rows = ordered
            .iter()
            .take(if with_rows { MAX_ROWS } else { 0 })
            .map(|run| {
                let phase = Phase::of(run);
                let (title, detail) = if locked {
                    (one_line(&run.phase_label), SharedString::default())
                } else {
                    (one_line(&run.title), one_line(&second_line(run)))
                };
                Row { id: run.id.clone(), title, detail, danger: run.danger, phase, face: face(run, locked) }
            })
            .collect();
        let title = tree.session_label(session_id).filter(|_| !locked).map(|(title, _)| one_line(&title));
        let plural = if list.total == 1 { "" } else { "s" };
        let label = if list.aria_label.is_empty() { &list.headline } else { &list.aria_label };
        let tooltip = if list.tooltip.is_empty() { label } else { &list.tooltip };
        Some(Self {
            faces,
            overflow: (list.overflow > 0 && !list.overflow_label.is_empty()).then(|| list.overflow_label.clone().into()),
            label: label.clone().into(),
            tooltip: tooltip.clone().into(),
            title: title.unwrap_or_else(|| "Subagents".into()),
            leads: format!("leads {} subagent{plural}", list.total).into(),
            working: list.active_count,
            rows,
            rest: ordered.len().saturating_sub(MAX_ROWS),
            now: ordered.iter().find(|run| run.is_active()).and_then(|run| run.now.clone()).filter(|_| !locked),
        })
    }

    /// The rows that can take the keyboard: the runs, and the line that stands for the rest.
    pub(crate) fn row_count(&self) -> usize {
        self.rows.len() + usize::from(self.rest > 0)
    }

    /// The run of row `index`, `None` for the line that stands for the rest.
    pub(crate) fn run_id(&self, index: usize) -> Option<String> {
        self.rows.get(index).map(|row| row.id.clone())
    }

    /// Whether the now bar is at the foot of the card.
    pub(crate) fn has_footer(&self) -> bool {
        self.now.is_some()
    }
}

fn mark(phase: Phase, cx: &App) -> Div {
    let t = Tokens::of(cx);
    let slot = mark_slot();
    match phase {
        Phase::Running => slot.child(spinner(ICON_SM, t.status_info)),
        Phase::Finished => slot.child(lucide(Lucide::CircleCheck, ICON_SM, cx).text_color(t.status_success)),
        Phase::Failed => slot.child(lucide(Lucide::CircleAlert, ICON_SM, cx).text_color(t.status_danger)),
        Phase::Stopped => slot.child(lucide(Lucide::CircleMinus, ICON_SM, cx)),
    }
}

impl SubagentCard {
    pub(crate) fn body(&self, card: &Card, u: f32, layout: Layout, cx: &mut Context<Self>) -> Div {
        let lines = (0..card.row_count())
            .map(|ix| match card.rows.get(ix) {
                Some(run) => Line {
                    title: run.title.clone(),
                    detail: (!run.detail.is_empty()).then(|| run.detail.clone()),
                    danger: run.danger,
                    shimmer: run.phase == Phase::Running && !run.detail.is_empty(),
                    face: Some(run.face.clone()),
                    mark: Some(mark(run.phase, cx)),
                },
                None => Line {
                    title: format!("{} more in the list", card.rest).into(),
                    detail: None,
                    danger: false,
                    shimmer: false,
                    face: None,
                    mark: None,
                },
            })
            .collect();
        let parts = Body {
            head: Head { title: card.title.clone(), sub: card.leads.clone(), working: card.working, lead: card.faces.first().cloned() },
            lines,
            footer: card.now.as_ref().map(|now| now_bar_box(now, cx)),
            flying: card.faces.len(),
            on_title: Self::open_list,
            on_row: Self::open_row,
        };
        body(&self.shell, parts, u, layout, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_second_line_starts_with_who_runs_the_subagent() {
        let run =
            |label: &str, status: &str| SubagentRun { agent_label: label.into(), status_line: status.into(), ..SubagentRun::default() };
        assert_eq!(second_line(&run("Claude Haiku 5.5", "Finished")), "Claude Haiku 5.5 \u{00b7} Finished");
        assert_eq!(second_line(&run("Claude", "")), "Claude");
        assert_eq!(second_line(&run("", "Finished")), "Finished");
    }
}
