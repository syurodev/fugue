//! The store's side of the pull requests: the cards' reads (FUG-685), and the state a transcript's row about a pull
//! request shows (FUG-717), matched by address against what the host holds for the session.

use std::collections::HashMap;

use fugue_hostlink::pb::transcript::transcript_row_spec::Detail;
use fugue_hostlink::{PullRequest, RpcFailure, SessionPulls};
use gpui::Context;
use url::Url;

use crate::pulls_model::PullsState;
use crate::rows_model::RowsState;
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

    /// Reads for a session whose rows, or whose run's rows, name a pull request and that was not read for. Asked
    /// where those rows arrive.
    pub(crate) fn want_row_pulls(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.pulls.has_rows(session_id) {
            return;
        }
        let Some(pane) = self.pane(session_id) else { return };
        let names = pane.transcript.read(cx).rows().is_some_and(names_pull) || names_pull(pane.subagents.read(cx).state().detail_rows());
        if names {
            let command = self.pulls.want_rows(session_id);
            self.send_tree(command);
        }
    }

    /// The vault opened.
    pub(crate) fn pulls_unlocked(&mut self) {
        for command in self.pulls.rows_unlocked() {
            self.send_tree(Some(command));
        }
    }

    /// The host says pull requests changed.
    pub(crate) fn pulls_changed(&mut self) {
        for command in self.pulls.rows_changed() {
            self.send_tree(Some(command));
        }
    }
}

/// Whether a list holds a row about a pull request.
fn names_pull(rows: &RowsState) -> bool {
    let ids = rows.rows().iter().flat_map(|row| {
        let grouped = row.group.as_ref().into_iter().flat_map(|group| group.item_ids.iter());
        std::iter::once(&row.item_id).chain(grouped)
    });
    ids.filter_map(|id| rows.item(id)).any(|item| !item.spec.hidden && matches!(item.spec.detail, Some(Detail::CodeChange(_))))
}

/// Whether `link` leads to the request whose address is `pull`: the same host, owner, repository and number. A query,
/// a fragment or a tab of the request (`/files`) is still that request. GitHub reads an owner and a repository without
/// regard to case.
fn same_request(pull: &Url, link: &Url) -> bool {
    let at = |url: &Url| {
        let parts: Vec<String> = url.path_segments()?.take(4).map(str::to_ascii_lowercase).collect();
        (parts.len() == 4).then_some(parts)
    };
    (pull.scheme(), pull.host_str(), pull.port_or_known_default()) == (link.scheme(), link.host_str(), link.port_or_known_default())
        && link.username().is_empty()
        && link.password().is_none()
        && at(pull).is_some_and(|parts| at(link) == Some(parts))
}

/// The request `link` is the address of.
fn pull_at<'a>(pulls: &'a [PullRequest], link: &str) -> Option<&'a PullRequest> {
    let link = Url::parse(link).ok()?;
    pulls.iter().find(|pull| pull.url().and_then(|url| Url::parse(&url).ok()).is_some_and(|url| same_request(&url, &link)))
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
