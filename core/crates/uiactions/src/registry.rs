//! The screens, registered by their modules at host start. A module registers all of its screens
//! or none.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, PoisonError, RwLock};

use fugue_platform::errcode::{Code, Error};

use crate::draft::is_secret_name;
use crate::{Snapshot, DEFAULT_FIELD_BYTES, MAX_DRAFT_BYTES, MAX_DRAFT_FIELDS};

/// The kind of value a field takes. There is no secret kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldType {
    Text,
    Int,
    Enum,
    Bool,
    Path,
    Ref,
}

impl FieldType {
    /// The wire value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Int => "int",
            Self::Enum => "enum",
            Self::Bool => "bool",
            Self::Path => "path",
            Self::Ref => "ref",
        }
    }
}

/// Why an item could not be read. An item that does not exist and one that another workspace
/// holds are the same answer.
#[derive(Debug)]
pub enum ItemError {
    NotVisible,
    Failed(Error),
}

/// Why a reference did not resolve. Not found, not visible and ambiguous are the same answer.
#[derive(Debug)]
pub enum ResolveError {
    NotResolved,
    Failed(Error),
}

type Validate = dyn Fn(&str) -> bool + Send + Sync;
type Resolve = dyn Fn(&str, &str) -> Result<(), ResolveError> + Send + Sync;
type Item = dyn Fn(&str, &str) -> Result<Snapshot, ItemError> + Send + Sync;
/// `Err` names the field that does not fit, or nothing.
type DraftCheck = dyn Fn(&BTreeMap<String, String>, &Snapshot) -> Result<(), Option<String>> + Send + Sync;

/// One field an agent may prefill. `validate` is the module's own save rule and reads nothing;
/// `resolve`, for a reference, is a read in the workspace.
#[derive(Clone)]
pub struct Field {
    pub name: String,
    pub kind: FieldType,
    /// The most bytes of the value; 0 means [`DEFAULT_FIELD_BYTES`].
    pub max_bytes: usize,
    /// The accepted values of an enum, matched exactly.
    pub values: Vec<String>,
    /// A text field that holds a host name: ASCII or punycode only.
    pub host: bool,
    /// The bounds of an int; both 0 means any.
    pub min: u32,
    pub max: u32,
    pub validate: Option<Arc<Validate>>,
    /// Takes the workspace and the value.
    pub resolve: Option<Arc<Resolve>>,
}

impl Field {
    /// A field with no rule beyond its type.
    pub fn new(name: &str, kind: FieldType) -> Self {
        Self { name: name.to_string(), kind, max_bytes: 0, values: Vec::new(), host: false, min: 0, max: 0, validate: None, resolve: None }
    }
}

/// One screen an agent may open. Its calls may block.
#[derive(Clone)]
pub struct Screen {
    /// `module.screen`.
    pub id: String,
    pub title: String,
    pub module: String,
    /// What the screen can open on; empty when nothing.
    pub item_kind: String,
    pub fields: Vec<Field>,
    /// The screen checks nothing while the vault is locked.
    pub needs_vault: bool,
    /// Reads the saved item of a workspace; required with an `item_kind`.
    pub item: Option<Arc<Item>>,
    /// Checks fields against each other and against the saved item.
    pub draft_check: Option<Arc<DraftCheck>>,
}

impl Screen {
    /// A screen of `module` with no item and no field.
    pub fn new(module: &str, name: &str, title: &str) -> Self {
        Self {
            id: format!("{module}.{name}"),
            title: title.to_string(),
            module: module.to_string(),
            item_kind: String::new(),
            fields: Vec::new(),
            needs_vault: false,
            item: None,
            draft_check: None,
        }
    }
}

/// The screens by id.
#[derive(Default)]
pub struct Registry {
    screens: RwLock<BTreeMap<String, Arc<Screen>>>,
}

impl Registry {
    /// Registers every screen of one module, or none when one breaks a rule.
    pub fn register_module(&self, module: &str, screens: Vec<Screen>) -> Result<(), Error> {
        let prepared = screens.into_iter().map(|screen| prepare(module, screen)).collect::<Result<Vec<_>, _>>()?;
        let mut registered = self.screens.write().unwrap_or_else(PoisonError::into_inner);
        let mut ids = HashSet::new();
        if let Some(twice) = prepared.iter().find(|screen| registered.contains_key(&screen.id) || !ids.insert(&screen.id)) {
            return Err(invalid(&format!("duplicate screen id {}", twice.id)));
        }
        registered.extend(prepared.into_iter().map(|screen| (screen.id.clone(), Arc::new(screen))));
        Ok(())
    }

    /// The screen with exactly this id.
    pub fn lookup(&self, id: &str) -> Option<Arc<Screen>> {
        self.screens.read().unwrap_or_else(PoisonError::into_inner).get(id).cloned()
    }

    /// The screens sorted by id.
    pub fn screens(&self) -> Vec<Arc<Screen>> {
        self.screens.read().unwrap_or_else(PoisonError::into_inner).values().cloned().collect()
    }
}

fn invalid(detail: &str) -> Error {
    Error::new(Code::Internal, format!("the screen registration is not valid: {detail}"))
}

fn is_id_part(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Checks one screen and fills in its defaults.
fn prepare(module: &str, mut screen: Screen) -> Result<Screen, Error> {
    let id = screen.id.clone();
    if !is_id_part(module) || screen.module != module {
        return Err(invalid(&format!("screen {id} is not owned by module {module}")));
    }
    if !id.split_once('.').is_some_and(|(owner, name)| owner == module && is_id_part(name)) {
        return Err(invalid(&format!("screen id {id} must be module.screen")));
    }
    if screen.title.trim().is_empty() || screen.title.contains(['\r', '\n']) {
        return Err(invalid(&format!("screen {id} needs a one line title")));
    }
    if !screen.item_kind.is_empty() && screen.item.is_none() {
        return Err(invalid(&format!("screen {id} has an item kind and no item lookup")));
    }
    if screen.fields.len() > MAX_DRAFT_FIELDS {
        return Err(invalid(&format!("screen {id} has too many fields")));
    }
    let mut seen = HashSet::new();
    for field in &mut screen.fields {
        let name = field.name.clone();
        if !is_id_part(&name) {
            return Err(invalid(&format!("screen {id} has a field name that is not lower snake case")));
        }
        if is_secret_name(&name) {
            return Err(invalid(&format!("screen {id} registers the secret-looking field {name}")));
        }
        if field.kind == FieldType::Enum && field.values.is_empty() {
            return Err(invalid(&format!("field {name} of {id} has no values")));
        }
        if field.kind == FieldType::Ref && field.resolve.is_none() {
            return Err(invalid(&format!("ref field {name} of {id} has no resolver")));
        }
        if field.max_bytes > MAX_DRAFT_BYTES {
            return Err(invalid(&format!("field {name} of {id} has an invalid max_bytes")));
        }
        if field.max_bytes == 0 {
            field.max_bytes = DEFAULT_FIELD_BYTES;
        }
        if !seen.insert(name.clone()) {
            return Err(invalid(&format!("screen {id} repeats field {name}")));
        }
    }
    Ok(screen)
}
