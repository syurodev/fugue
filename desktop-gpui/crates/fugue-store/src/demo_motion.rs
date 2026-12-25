//! A demo timeline for looking at the motion of FUG-574 (`FUGUE_DEMO=1 FUGUE_DEMO_MOTION=1`): the session tree and the
//! Inbox first wait as if for a host, then answer, then sessions and approval requests arrive while they are on screen.
//! It is reached only from the demo store.

use std::time::Duration;

use fugue_hostlink::pb::interaction as pb;
use fugue_hostlink::{ApprovalsUpdate, NodeKind, Pending, RowState, TreeNode, TreeRow, VendorKind};
use gpui::Context;

use crate::store::SessionStore;

/// How long the demo waits for its pretend host, and then between arrivals.
const WAIT: Duration = Duration::from_secs(8);
const BETWEEN: Duration = Duration::from_secs(3);
/// How many sessions and requests arrive at each step: one, then a burst.
const STEPS: [usize; 4] = [1, 3, 1, 40];

fn session(n: usize) -> TreeNode {
    let id = format!("sess-arrived-{n}");
    let row = TreeRow {
        session_id: id.clone(),
        title: format!("Arrived session {n}"),
        vendor: VendorKind::Claude,
        model: "opus".into(),
        state: RowState::Running,
        status_detail: String::new(),
        pending_count: 0,
        closed: false,
        closed_by_error: false,
        status_line: "running".into(),
        role_name: String::new(),
    };
    TreeNode {
        key: format!("s:{id}"),
        kind: NodeKind::Session,
        session: Some(row),
        branch: String::new(),
        worktree_folder: String::new(),
        children: Vec::new(),
        member_count: 0,
        combined: None,
        session_count: 0,
    }
}

fn request(n: usize, session_id: &str) -> pb::PendingRequest {
    let action = |id: &str, label: &str, emphasis: &str| pb::CardAction {
        id: id.into(),
        label: label.into(),
        outcome: id.into(),
        emphasis: emphasis.into(),
        ..Default::default()
    };
    pb::PendingRequest {
        request_id: format!("demo-request-{n}"),
        incarnation: "demo".into(),
        session_id: session_id.into(),
        card: Some(pb::ApprovalCard {
            kind: "confirm".into(),
            heading: "Run a command".into(),
            title: format!("Demo request {n}"),
            summary: format!("echo demo request {n}"),
            actions: vec![action("allowed", "Allow once", "primary"), action("denied", "Deny", "secondary")],
            ..Default::default()
        }),
        ..Default::default()
    }
}

impl SessionStore {
    /// The new sessions go first in the first workspace, so they arrive in view.
    fn demo_arrive(&mut self, from: usize, count: usize, cx: &mut Context<Self>) {
        for n in from..from + count {
            if let Some(tree) = self.tree.workspaces.first_mut().and_then(|ws| ws.tree.as_mut()) {
                tree.open.insert(0, session(n));
            }
        }
        self.tree.touch();
        cx.notify();
    }

    fn demo_answer(&mut self, seq: u64, requests: &[pb::PendingRequest], cx: &mut Context<Self>) {
        let requests = requests.iter().cloned().map(Into::into).collect();
        let update = ApprovalsUpdate::Pending { seq, result: Ok(Box::new(Pending { requests })) };
        self.approvals.update(cx, |approvals, cx| approvals.apply(update, cx));
    }

    /// The demo only: the host's list of pending requests is now these, all of `session_id`. For the view tests and the
    /// screenshots, which have no host.
    pub fn demo_pending(&mut self, seq: u64, session_id: &str, numbers: &[usize], cx: &mut Context<Self>) {
        let requests: Vec<_> = numbers.iter().map(|n| request(*n, session_id)).collect();
        self.demo_answer(seq, &requests, cx);
    }

    pub(crate) fn demo_motion(&mut self, selected: &str, cx: &mut Context<Self>) {
        self.tree.set_listed(false);
        self.approvals.update(cx, |approvals, cx| approvals.demo_loaded(false, cx));
        let session_id = selected.to_owned();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WAIT).await;
            let mut requests = Vec::new();
            let answered = this.update(cx, |store, cx| {
                store.tree.set_listed(true);
                store.demo_answer(1, &requests, cx);
                cx.notify();
            });
            if answered.is_err() {
                return;
            }
            let mut arrived = 0;
            for (step, count) in STEPS.into_iter().enumerate() {
                cx.background_executor().timer(BETWEEN).await;
                requests.extend((arrived..arrived + count.min(2)).map(|n| request(n, &session_id)));
                let arrive = this.update(cx, |store, cx| {
                    store.demo_arrive(arrived, count, cx);
                    store.demo_answer(step as u64 + 2, &requests, cx);
                });
                if arrive.is_err() {
                    return;
                }
                arrived += count;
            }
        })
        .detach();
    }
}
