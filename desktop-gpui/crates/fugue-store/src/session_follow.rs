//! The windows' share of the followed sessions (FUG-430): each window reports the sessions it shows, the store follows their union
//! (`shown_union.rs`) and keeps one pane per session, a window that would pass the app-wide cap is refused whole, and a session the
//! host stops listing is announced to every window.

use fugue_hostlink::FollowRefused;
use gpui::Context;

use crate::shown_union::WindowKey;
use crate::store::{SessionStore, SessionsGone, ANY_WINDOW};

impl SessionStore {
    /// The set of sessions one window shows in its Session slots. The link follows the union of every window's set, and each
    /// session of it has one pane (a transcript and a composer) however many windows show it. A set that would push the union
    /// over `MAX_FOLLOWED` is refused whole: nothing changes and `follow_refused` says so for that window.
    pub fn show_sessions(&mut self, window: WindowKey, ids: &[String], cx: &mut Context<Self>) -> Result<(), FollowRefused> {
        let result = self.shown.set(window, ids);
        match &result {
            Err(refused) => self.follow_refused = Some((window, refused.clone())),
            Ok(()) => {
                if self.follow_refused.as_ref().is_some_and(|(by, _)| *by == window) {
                    self.follow_refused = None;
                }
                self.follow_union(cx);
            }
        }
        cx.notify();
        result
    }

    /// A window is gone: what only it showed is not followed any more.
    pub(crate) fn release_window(&mut self, window: WindowKey, cx: &mut Context<Self>) {
        self.shown.release(window);
        if self.follow_refused.as_ref().is_some_and(|(by, _)| *by == window) {
            self.follow_refused = None;
        }
        self.follow_union(cx);
        cx.notify();
    }

    /// Makes the union of the windows' sets the shown panes, and pins them in the tree reads.
    fn follow_union(&mut self, cx: &mut Context<Self>) {
        let union = self.shown.union();
        // The union is under the cap by construction, so the panes take it.
        if self.panes.show(&union, cx).is_ok() {
            // The host pins every shown session in its tree answers, so a slot keeps its title and workspace.
            let reads = self.tree.set_shown(&union);
            self.reads(reads, cx);
        }
    }

    /// The last set `window` asked for that was refused for being too many, until it asks for one that is taken or this is
    /// dismissed. A refusal that came from the link thread belongs to every window.
    pub fn follow_refused(&self, window: WindowKey) -> Option<&FollowRefused> {
        self.follow_refused.as_ref().filter(|(by, _)| *by == window || *by == ANY_WINDOW).map(|(_, refused)| refused)
    }

    /// The shown sessions the host no longer lists (deleted or archived): every window is told, so its slots show a
    /// placeholder (`SessionsGone`).
    pub fn reap_gone_sessions(&mut self, cx: &mut Context<Self>) {
        let (gone, reads) = self.tree.reap();
        self.reads(reads, cx);
        if !gone.is_empty() {
            cx.emit(SessionsGone { session_ids: gone });
        }
    }

    pub fn dismiss_follow_refused(&mut self, window: WindowKey, cx: &mut Context<Self>) {
        if self.follow_refused(window).is_some() {
            self.follow_refused = None;
            cx.notify();
        }
    }
}
