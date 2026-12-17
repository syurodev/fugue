//! What the sidebar lists: sessions grouped under their workspaces. It follows `sessionListModel.ts`,
//! `frameModel.ts` and `sidebarTree.ts` of the Electron renderer: newest activity first, a status
//! derived from the host's state, closed sessions folded under one `Closed · N` row. Pure data, so the
//! sidebar only draws it.

use std::collections::BTreeMap;

use gpui::SharedString;

use crate::age::{age_of, instant_key};
use crate::hostlink::pb::vendors::{Vendor, VendorSession};
use crate::hostlink::Workspace;
use crate::sample_data::{Env, Status, SESSIONS, WORKSPACES};

/// How many closed sessions the fold shows (`CLOSED_PAGE_SIZE`; the fold does not page here).
pub const CLOSED_SHOWN: usize = 10;

#[derive(Clone)]
pub struct SessionVm {
    pub id: SharedString,
    pub title: SharedString,
    pub status: Status,
    pub status_line: SharedString,
    pub pending_count: usize,
}

#[derive(Clone)]
pub struct GroupVm {
    pub id: SharedString,
    pub name: SharedString,
    /// The demo's branch pill; real workspaces have none until their roots are read.
    pub badge: Option<(SharedString, Env)>,
    pub open: Vec<SessionVm>,
    pub closed: Vec<SessionVm>,
}

/// The FUG-379 sample: three workspaces, four sessions.
pub fn demo() -> Vec<GroupVm> {
    WORKSPACES
        .iter()
        .map(|w| GroupVm {
            id: w.id.into(),
            name: w.name.into(),
            badge: Some((w.branch.into(), w.env)),
            open: SESSIONS
                .iter()
                .filter(|s| s.workspace_id == w.id)
                .map(|s| SessionVm {
                    id: s.id.into(),
                    title: s.title.into(),
                    status: s.status,
                    status_line: s.status_line().into(),
                    pending_count: s.pending_count,
                })
                .collect(),
            closed: Vec::new(),
        })
        .collect()
}

fn vendor_label(session: &VendorSession) -> &'static str {
    match session.vendor() {
        Vendor::Claude => "Claude",
        Vendor::Codex => "Codex",
        Vendor::Agy => "Antigravity",
        Vendor::Unspecified => "Session",
    }
}

/// The title the vendor gave, else the vendor and the root the session runs in (`sessionTitle`).
fn title_of(session: &VendorSession) -> String {
    if !session.title.is_empty() {
        return session.title.clone();
    }
    match session.root_name.as_str() {
        "" => vendor_label(session).to_owned(),
        root => format!("{} · {root}", vendor_label(session)),
    }
}

fn waiting_detail(reason: &str) -> &str {
    match reason {
        "vault_locked" => "vault locked",
        "quota" => "quota reached",
        "capacity" => "at capacity",
        other => other,
    }
}

/// The status the host reports, never a guess (`sessionStatus`).
fn status_of(session: &VendorSession) -> (Status, Option<String>) {
    match session.state.as_str() {
        "running" => (Status::Running, None),
        "starting" => (Status::Running, Some("starting".into())),
        "awaiting_approval" => (Status::NeedsApproval, None),
        "waiting" => (Status::Waiting, Some(waiting_detail(&session.waiting_reason).to_owned()).filter(|d| !d.is_empty())),
        "closed" => (Status::Ready, None),
        "detached" => (Status::Ready, Some("detached".into())),
        _ if session.background_agents > 0 => (Status::Running, Some(format!("{} in background", session.background_agents))),
        _ => (Status::Ready, None),
    }
}

fn status_line(session: &VendorSession, status: Status, detail: Option<String>, now: i64) -> String {
    let age = age_of(&session.updated_at, now);
    let join = |head: &str, tail: &str| if tail.is_empty() { head.to_owned() } else { format!("{head} · {tail}") };
    if session.state == "closed" {
        return join("closed", &age);
    }
    let label = match status {
        Status::Ready => "ready",
        Status::Running => "running",
        Status::NeedsApproval => "needs you",
        Status::Waiting => "waiting",
    };
    match detail {
        Some(detail) => join(label, &detail),
        None if status == Status::Ready => join(label, &age),
        None => label.to_owned(),
    }
}

/// Sessions grouped by workspace, workspaces by name; each group's sessions newest first. A workspace
/// the host no longer lists keeps its sessions under the id.
pub fn from_host(sessions: &[VendorSession], workspaces: &[Workspace], now: i64) -> Vec<GroupVm> {
    let mut sorted: Vec<&VendorSession> = sessions.iter().collect();
    sorted.sort_by_key(|s| std::cmp::Reverse(instant_key(&s.updated_at)));
    let mut groups: BTreeMap<&str, GroupVm> = BTreeMap::new();
    for w in workspaces {
        groups.insert(
            &w.id,
            GroupVm { id: w.id.clone().into(), name: w.name.clone().into(), badge: None, open: Vec::new(), closed: Vec::new() },
        );
    }
    for s in sorted {
        let (status, detail) = status_of(s);
        let vm = SessionVm {
            id: s.session_id.clone().into(),
            title: title_of(s).into(),
            status,
            status_line: status_line(s, status, detail, now).into(),
            pending_count: 0,
        };
        let group = groups.entry(&s.workspace_id).or_insert_with(|| GroupVm {
            id: s.workspace_id.clone().into(),
            name: if s.workspace_id.is_empty() { "No workspace".into() } else { s.workspace_id.clone().into() },
            badge: None,
            open: Vec::new(),
            closed: Vec::new(),
        });
        if s.state == "closed" {
            group.closed.push(vm);
        } else {
            group.open.push(vm);
        }
    }
    let mut out: Vec<GroupVm> = groups.into_values().collect();
    out.sort_by_key(|g| g.name.to_lowercase());
    out
}
