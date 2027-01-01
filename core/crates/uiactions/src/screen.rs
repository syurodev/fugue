//! What a module declares of one screen. A registration reads:
//! `Screen::new("example.editor", "Example").target("id", 64).field(Field::new(..)).user_only("passphrase")`.

use crate::text::is_clean;
use crate::value::Target;
use crate::{Code, MAX_TARGET_BYTES};

/// One screen an agent may open.
#[derive(Clone, Debug)]
pub struct Screen {
    /// `module.screen`.
    pub id: &'static str,
    pub title: &'static str,
    /// The keys that name one item on the screen; none for a screen without items.
    pub target: Vec<TargetKey>,
    /// The views of an item an agent may ask for. The module is not told which was asked.
    pub views: Vec<&'static str>,
    /// What an agent may fill; none for a screen that is only opened.
    pub fields: Vec<Field>,
    /// What only the user fills, so that an agent knows to ask for it.
    pub user_only: Vec<&'static str>,
    /// Refused while the vault is locked.
    pub needs_vault: bool,
}

/// One key of a target.
#[derive(Clone, Debug)]
pub struct TargetKey {
    pub name: &'static str,
    pub max_bytes: usize,
}

impl Screen {
    pub fn new(id: &'static str, title: &'static str) -> Self {
        Self { id, title, target: Vec::new(), views: Vec::new(), fields: Vec::new(), user_only: Vec::new(), needs_vault: false }
    }

    /// Adds a key of the target. A request gives every key, or none for a new form.
    pub fn target(mut self, name: &'static str, max_bytes: usize) -> Self {
        self.target.push(TargetKey { name, max_bytes });
        self
    }

    pub fn view(mut self, name: &'static str) -> Self {
        self.views.push(name);
        self
    }

    pub fn field(mut self, field: Field) -> Self {
        self.fields.push(field);
        self
    }

    pub fn user_only(mut self, name: &'static str) -> Self {
        self.user_only.push(name);
        self
    }

    pub fn needs_vault(mut self) -> Self {
        self.needs_vault = true;
        self
    }

    /// Why this target is not one of the screen's. A target is empty, or has every declared key
    /// and no other, each value short and clean.
    pub(crate) fn target_refusal(&self, target: &Target) -> Option<Code> {
        if target.is_empty() {
            return None;
        }
        if target.iter().count() != self.target.len() {
            return Some(Code::InvalidTarget);
        }
        let mut total = 0;
        for key in &self.target {
            let Some(value) = target.get(key.name) else { return Some(Code::InvalidTarget) };
            if value.len() > key.max_bytes {
                return Some(Code::TooLarge);
            }
            if value.is_empty() || !is_clean(value) {
                return Some(Code::InvalidTarget);
            }
            total += value.len();
        }
        (total > MAX_TARGET_BYTES).then_some(Code::TooLarge)
    }
}

/// What a field takes. There is no kind for a secret value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One line.
    Text,
    /// A host name: ASCII or punycode, so that no look-alike letter names another place.
    HostName,
    Int {
        min: i64,
        max: i64,
    },
    /// One of these, matched exactly.
    Enum(&'static [&'static str]),
    Bool,
    /// A path. The layer reads no file.
    Path,
    /// The name of another item. The module looks it up in [`crate::UiModule::check`].
    Ref,
    /// Long text with newlines and tabs. `syntax` tells the app how to colour it; empty for none.
    Multiline {
        syntax: &'static str,
    },
    /// Entries of one shape, each with these attributes. No list or multiline inside.
    List(Vec<Field>),
    /// The name of a stored secret seen from the workspace, never its value. The only kind whose
    /// field may be named like a secret.
    SecretRef,
}

/// What a field decides. The app guards a stored secret by it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    #[default]
    None,
    /// Where a stored secret is sent, or as whom.
    Endpoint,
    /// What is trusted there.
    TrustAnchor,
}

/// One field of a screen, or one attribute of a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: &'static str,
    /// What the user reads.
    pub label: &'static str,
    pub kind: Kind,
    pub role: Role,
    /// The most bytes of the value; 0 takes the default of the kind.
    pub max_bytes: usize,
}

impl Field {
    pub fn new(name: &'static str, label: &'static str, kind: Kind) -> Self {
        Self { name, label, kind, role: Role::None, max_bytes: 0 }
    }

    pub fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    pub fn max_bytes(mut self, bytes: usize) -> Self {
        self.max_bytes = bytes;
        self
    }
}
