//! What a module gives the layer. Read the guide in `lib.rs` first.

use std::future::{ready, Future};
use std::pin::Pin;

use fugue_platform::errcode::Error;

use crate::action::{Action, Effect};
use crate::screen::Screen;
use crate::value::{Draft, Saved, Target};

/// A future a module or a port answers with.
pub type Answer<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// One module of the app, registered once at host start.
pub trait UiModule: Send + Sync {
    /// Lower snake case, such as `example`.
    fn id(&self) -> &'static str;

    /// Its screens. Asked once, at registration.
    fn screens(&self) -> Vec<Screen>;

    /// The actions an agent may ask the user to start on them. Asked once, at registration.
    fn actions(&self) -> Vec<Action> {
        Vec::new()
    }

    /// Whether this content changes anything. Asked when the agent asks, and again of what the
    /// user starts. A module that cannot tell answers [`Effect::Change`].
    fn effect(&self, action: &str, target: &Target, draft: &Draft) -> Effect {
        let _ = (action, target, draft);
        Effect::Change
    }

    /// One plain sentence that tells the user what this one will do.
    fn describe(&self, action: &str, target: &Target, draft: &Draft) -> String {
        let _ = (action, target, draft);
        String::new()
    }

    /// The item `target` names, as saved. Asked only for a target that has the screen's keys.
    /// A module whose screens have no target keeps this: no target is known.
    fn resolve<'a>(&'a self, at: At<'a>, target: &'a Target) -> Answer<'a, Result<Found, TargetError>> {
        let _ = (at, target);
        Box::pin(ready(Err(TargetError::NotVisible)))
    }

    /// The fields of a draft against the module's own save rules, and against what is saved. The
    /// rules of each [`crate::Kind`] have passed; `draft` holds only the fields that were sent, and
    /// `saved` is empty for a new form. [`crate::Kind::Ref`] values are looked up here.
    fn check<'a>(&'a self, at: At<'a>, draft: &'a Draft, saved: &'a Saved) -> Answer<'a, Result<(), Invalid>> {
        let _ = (at, draft, saved);
        Box::pin(ready(Ok(())))
    }
}

/// Where a request is.
#[derive(Clone, Copy, Debug)]
pub struct At<'a> {
    /// The screen id.
    pub screen: &'static str,
    /// The workspace of the session: nothing outside it may be seen.
    pub workspace: &'a str,
}

/// An item a target named.
pub struct Found {
    /// The target in the one form the module knows the item by.
    /// It has the screen's keys and keeps the rules of a sent one, or the request fails: the app gets
    /// it, and sends it back when the user declines.
    pub target: Target,
    /// Its saved values by field name. No secret.
    pub saved: Saved,
    pub load: Load,
}

/// Whether the screen may read its data as soon as it opens. The app does as told; an event that
/// carries a draft is always `OnClick`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    Auto,
    /// For a read that is costly or goes far.
    OnClick,
}

/// Why there is no item.
#[derive(Debug)]
pub enum TargetError {
    /// Not there, or not visible from this workspace: one answer for both.
    NotVisible,
    Failed(Error),
}

/// Why a draft does not fit.
#[derive(Debug)]
pub enum Invalid {
    /// This registered field. A `'static` name cannot carry a value of the draft.
    Field(&'static str),
    /// The fields do not fit together and none is to blame.
    Whole,
    /// The check could not be made.
    Failed(Error),
}
