//! What the team card shows (FUG-591): a snapshot of the lead's node in the sidebar's tree and the header and member
//! rows made of it.

use fugue_store::{RowState, TreeNode, TreeRow};
use gpui::prelude::*;
use gpui::{App, Context, Div, SharedString};
use gpui_kit_assets::IconName as Lucide;

use ui_kit::{lucide, spinner, status_dot, Tokens, ICON_SM};

use crate::card_parts::{body, mark_slot, one_line, Body, Head, Layout, Line};
use crate::subagents_header::{Face, Status, PILL_RUNS};
use crate::team_card::TeamCard;
use crate::tree_row::{mark_letter, member_line, member_name, members_label};

struct Member {
    id: String,
    name: SharedString,
    detail: SharedString,
    state: RowState,
    face: Face,
}

/// One render's view of a team.
pub(crate) struct Team {
    /// The lead first, then the members the pill shows.
    pub(crate) faces: Vec<Face>,
    pub(crate) overflow: Option<SharedString>,
    pub(crate) label: SharedString,
    pub(crate) tooltip: SharedString,
    title: SharedString,
    sub: SharedString,
    pub(crate) working: i64,
    members: Vec<Member>,
    /// The members not built.
    rest: usize,
}

fn face(row: &TreeRow) -> Face {
    let status = match row.state {
        RowState::Running => Some(Status::Active),
        RowState::Failed => Some(Status::Danger),
        _ => None,
    };
    Face::Mark(mark_letter(row.vendor), status)
}

impl Team {
    /// Reads the lead's node. At most `limit` member rows are built; the closed pill needs none.
    pub(crate) fn read(lead: &TreeNode, limit: usize) -> Option<Self> {
        let session = lead.session.as_ref()?;
        let rows = || lead.children.iter().filter_map(|node| node.session.as_ref());
        let count = rows().count();
        let working = rows().filter(|row| row.state == RowState::Running).count();
        let size = members_label(lead.member_count);
        let role = if session.role_name.is_empty() { "lead" } else { session.role_name.as_str() };
        let mut faces = vec![Face::Mark(mark_letter(session.vendor), None)];
        faces.extend(rows().take(PILL_RUNS).map(face));
        let members = rows()
            .take(limit)
            .map(|row| Member {
                id: row.session_id.clone(),
                name: one_line(member_name(row)),
                detail: one_line(&member_line(row)),
                state: row.state,
                face: face(row),
            })
            .collect();
        let at_work = if working > 0 { format!(", {working} at work") } else { String::new() };
        Some(Self {
            faces,
            overflow: (count > PILL_RUNS).then(|| format!("+{}", count - PILL_RUNS).into()),
            label: format!("Team, {size}{at_work}").into(),
            tooltip: format!("Team, {size}{at_work}").into(),
            title: one_line(&session.title),
            sub: format!("{} · {size}", one_line(role)).into(),
            working: working as i64,
            members,
            rest: count.saturating_sub(limit),
        })
    }

    /// The rows that can take the keyboard: the members, and the line that shows more of them.
    pub(crate) fn row_count(&self) -> usize {
        self.members.len() + usize::from(self.rest > 0)
    }

    /// The session of row `index`, `None` for the line that shows more.
    pub(crate) fn member_id(&self, index: usize) -> Option<String> {
        self.members.get(index).map(|member| member.id.clone())
    }
}

fn mark(state: RowState, cx: &App) -> Div {
    let t = Tokens::of(cx);
    let slot = mark_slot();
    match state {
        RowState::Running => slot.child(spinner(ICON_SM, t.status_info)),
        RowState::Ready => slot.child(lucide(Lucide::CircleCheck, ICON_SM, cx).text_color(t.status_success)),
        RowState::Failed => slot.child(lucide(Lucide::CircleAlert, ICON_SM, cx).text_color(t.status_danger)),
        RowState::NeedsApproval | RowState::Waiting => slot.child(status_dot(t.status_warning)),
        RowState::Closed | RowState::Unknown => slot.child(lucide(Lucide::CircleMinus, ICON_SM, cx)),
    }
}

impl TeamCard {
    pub(crate) fn body(&self, team: &Team, u: f32, layout: Layout, flying: usize, more: usize, cx: &mut Context<Self>) -> Div {
        let lines = (0..team.row_count())
            .map(|ix| match team.members.get(ix) {
                Some(member) => Line {
                    title: member.name.clone(),
                    detail: (!member.detail.is_empty()).then(|| member.detail.clone()),
                    danger: member.state == RowState::Failed,
                    shimmer: member.state == RowState::Running,
                    face: Some(member.face.clone()),
                    mark: Some(mark(member.state, cx)),
                },
                None => Line {
                    title: format!("Show {} more", team.rest.min(more)).into(),
                    detail: None,
                    danger: false,
                    shimmer: false,
                    face: None,
                    mark: None,
                },
            })
            .collect();
        let parts = Body {
            head: Head { title: team.title.clone(), sub: team.sub.clone(), working: team.working, lead: team.faces.first().cloned() },
            lines,
            footer: None,
            flying,
            on_title: Self::open_lead,
            on_row: Self::open_row,
        };
        body(&self.shell, parts, u, layout, cx)
    }
}
