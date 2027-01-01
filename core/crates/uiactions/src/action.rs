//! An action a module lets the agent ask the user to do, and what the module reports of it.

/// One action of a screen. It takes that screen's target and fields, so it has no schema of its own:
/// `Action::new("example.send", "Send", "example.editor").count("sent").field("state", FieldLife::Changes)`.
#[derive(Clone, Debug)]
pub struct Action {
    /// `module.action`.
    pub id: &'static str,
    /// What the user reads.
    pub label: &'static str,
    /// The screen the user starts it on.
    pub screen: &'static str,
    /// The numbers an outcome may carry: at most [`crate::MAX_COUNTS`], of short names.
    pub counts: Vec<&'static str>,
    /// The texts an outcome may carry.
    pub fields: Vec<(&'static str, FieldLife)>,
}

impl Action {
    pub fn new(id: &'static str, label: &'static str, screen: &'static str) -> Self {
        Self { id, label, screen, counts: Vec::new(), fields: Vec::new() }
    }

    pub fn count(mut self, name: &'static str) -> Self {
        self.counts.push(name);
        self
    }

    pub fn field(mut self, name: &'static str, life: FieldLife) -> Self {
        self.fields.push((name, life));
        self
    }
}

/// Whether an outcome field may still change after the action is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldLife {
    Fixed,
    /// The result waits for something, such as a decision of the user.
    Changes,
}

/// Whether running an action with this content changes anything.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Effect {
    Read,
    /// The one assumed: Plan mode refuses it.
    #[default]
    Change,
}

/// What came of an action, in the one shape every module uses. The layer keeps only declared names,
/// and bounds and masks the texts: `Outcome::ok().count("sent", 10)`.
#[derive(Clone)]
pub struct Outcome {
    pub(crate) result: &'static str,
    pub(crate) counts: Vec<(&'static str, i64)>,
    pub(crate) error: Option<(&'static str, String)>,
    pub(crate) items: Vec<Outcome>,
    /// The steps that were not kept.
    pub(crate) omitted: usize,
    pub(crate) fields: Vec<(&'static str, String)>,
}

impl Outcome {
    fn of(result: &'static str) -> Self {
        Self { result, counts: Vec::new(), error: None, items: Vec::new(), omitted: 0, fields: Vec::new() }
    }

    pub fn ok() -> Self {
        Self::of("ok")
    }

    /// `code` is a stable word; `message` may say more.
    pub fn failed(code: &'static str, message: impl Into<String>) -> Self {
        Self::of("failed").error(code, message)
    }

    /// Some of it was done: say which with [`Outcome::item`].
    pub fn partial() -> Self {
        Self::of("partial")
    }

    pub fn error(mut self, code: &'static str, message: impl Into<String>) -> Self {
        self.error = Some((code, message.into()));
        self
    }

    pub fn count(mut self, name: &'static str, number: i64) -> Self {
        self.counts.push((name, number));
        self
    }

    /// One step of an action that has several: its result, counts and error.
    pub fn item(mut self, step: Outcome) -> Self {
        self.items.push(step);
        self
    }

    pub fn field(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.fields.push((name, value.into()));
        self
    }

    /// The places of the steps in the order they are given up for room: the `ok` ones from the end
    /// first, the failed ones last.
    pub(crate) fn given_up(&self) -> impl Iterator<Item = usize> + '_ {
        let places = move |ok: bool| (0..self.items.len()).rev().filter(move |at| (self.items[*at].result == "ok") == ok);
        places(true).chain(places(false))
    }
}
