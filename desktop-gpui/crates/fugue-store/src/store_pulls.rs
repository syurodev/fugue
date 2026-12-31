//! The store's side of the pull requests: the cards' reads (FUG-685), and the state a transcript's row about a pull
//! request shows (FUG-717), matched by address against what the host holds for the session.

use std::collections::HashMap;

use fugue_hostlink::pb::transcript::transcript_row_spec::Detail;
use fugue_hostlink::{PullRequest, RpcFailure, SessionPulls};
use gpui::Context;
use url::Url;

use crate::pulls_model::{PullsState, Summary};
use crate::rows_model::RowsState;
use crate::session_tree_rows::{Row, RowKind};
use crate::shown_union::WindowKey;
use crate::store::SessionStore;
use crate::transcript::Transcript;

impl SessionStore {
    pub fn pulls(&self) -> &PullsState {
        &self.pulls
    }

    /// The demo's pull requests, by session.
    pub fn set_demo_pulls(&mut self, answers: HashMap<String, SessionPulls>) {
        self.pulls = PullsState::demo(answers);
    }

    /// A session's card is opening: what the host holds is asked for, and old states are read again.
    pub fn open_pulls(&mut self, window: WindowKey, session_id: &str, cx: &mut Context<Self>) {
        let command = self.pulls.open(window, session_id);
        self.send_tree(command);
        cx.notify();
    }

    pub fn close_pulls(&mut self, window: WindowKey) {
        self.pulls.close(window);
    }

    pub(crate) fn pulls_answered(&mut self, seq: u64, session_id: &str, result: Result<SessionPulls, RpcFailure>, cx: &mut Context<Self>) {
        for command in self.pulls.answered(seq, session_id, result) {
            self.send_tree(Some(command));
        }
        if let (Some(answer), Some(pane)) = (self.pulls.rows_answer(session_id), self.pane(session_id)) {
            let (pulls, transcript) = (answer.pulls.clone(), pane.transcript.clone());
            transcript.update(cx, |t, cx| t.set_pulls(pulls, cx));
        }
        cx.notify();
    }

    /// Reads for each shown session whose rows, or whose run's rows, name a pull request and that was not read for.
    pub(crate) fn want_row_pulls(&mut self, cx: &mut Context<Self>) {
        for id in self.pane_ids() {
            if self.pulls.has_rows(&id) {
                continue;
            }
            let Some(pane) = self.pane(&id) else { continue };
            let names =
                pane.transcript.read(cx).rows().is_some_and(names_pull) || names_pull(pane.subagents.read(cx).state().detail_rows());
            if names {
                let command = self.pulls.want_rows(&id, self.pull_summary(&id));
                self.send_tree(command);
            }
        }
    }

    /// The tree was read: a session whose summary moved is read for again.
    pub(crate) fn row_pulls_moved(&mut self) {
        let tree = &self.tree;
        let commands = self.pulls.rows_moved(|id| summary_in(&tree.rows(), id));
        for command in commands {
            self.send_tree(Some(command));
        }
    }

    fn pull_summary(&self, session_id: &str) -> Option<Summary> {
        summary_in(&self.tree.rows(), session_id)
    }
}

fn summary_in(rows: &[Row], session_id: &str) -> Option<Summary> {
    rows.iter().find_map(|row| match &row.kind {
        RowKind::Lead { session, .. } | RowKind::Member(session) | RowKind::Session(session) => {
            (session.session_id == session_id).then_some((session.pull_count, session.pull_state))
        }
        _ => None,
    })
}

/// Whether a list holds a row about a pull request.
fn names_pull(rows: &RowsState) -> bool {
    let ids = rows.rows().iter().flat_map(|row| {
        let grouped = row.group.as_ref().into_iter().flat_map(|group| group.item_ids.iter());
        std::iter::once(&row.item_id).chain(grouped)
    });
    ids.filter_map(|id| rows.item(id)).any(|item| !item.spec.hidden && matches!(item.spec.detail, Some(Detail::CodeChange(_))))
}

/// Whether two addresses name the same page. GitHub reads an owner and a repository without regard to case.
fn same_page(a: &Url, b: &Url) -> bool {
    let path = |url: &Url| url.path().trim_end_matches('/').to_ascii_lowercase();
    (a.scheme(), a.host_str(), a.port_or_known_default()) == (b.scheme(), b.host_str(), b.port_or_known_default())
        && b.username().is_empty()
        && b.query().is_none()
        && b.fragment().is_none()
        && path(a) == path(b)
}

/// The request `link` is the address of.
fn pull_at<'a>(pulls: &'a [PullRequest], link: &str) -> Option<&'a PullRequest> {
    let link = Url::parse(link).ok()?;
    pulls.iter().find(|pull| pull.url().and_then(|url| Url::parse(&url).ok()).is_some_and(|url| same_page(&url, &link)))
}

impl Transcript {
    /// The pull request a row's link is the address of, as the host last told it; `None` when it told of none.
    pub fn pull_at(&self, link: &str) -> Option<&PullRequest> {
        pull_at(&self.pulls, link)
    }

    pub(crate) fn set_pulls(&mut self, pulls: Vec<PullRequest>, cx: &mut Context<Self>) {
        if self.pulls != pulls {
            self.pulls = pulls;
            cx.notify();
        }
    }
}

#[cfg(test)]
#[path = "store_pulls_tests.rs"]
mod tests;
