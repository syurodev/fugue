//! The values that cross the layer: what an agent sends, what a module saved, and a target.

use std::collections::BTreeMap;
use std::fmt;

/// Field values by name: what an agent sent, and after the checks what a module and the app get.
pub type Draft = BTreeMap<String, Value>;
/// The saved values of the item a target names. No secret.
pub type Saved = Draft;
/// One entry of a list, by attribute name.
pub type Entry = BTreeMap<String, Value>;

/// One value.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Value {
    Text(String),
    Int(i64),
    Bool(bool),
    List(Vec<Entry>),
    /// Null, a fraction or an object: no field takes one.
    Other,
}

/// The kind of value only: a value never reaches a log by being printed.
impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Text(_) => "Text(..)",
            Self::Int(_) => "Int(..)",
            Self::Bool(_) => "Bool(..)",
            Self::List(_) => "List(..)",
            Self::Other => "Other",
        })
    }
}

impl Value {
    /// The text of a text-like field.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    /// What the value counts against the size of a draft.
    pub(crate) fn size(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Int(number) => number.to_string().len(),
            Self::Bool(_) => "false".len(),
            Self::List(entries) => entries.iter().flat_map(BTreeMap::values).map(Self::size).sum(),
            Self::Other => 0,
        }
    }
}

/// Which item a screen shows, by named keys, such as `folder` and `id`. Empty: a new form.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Target(BTreeMap<String, String>);

impl Target {
    /// Adds a key.
    pub fn with(mut self, key: &str, value: &str) -> Self {
        self.0.insert(key.to_string(), value.to_string());
        self
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(key, value)| (key.as_str(), value.as_str()))
    }
}

impl From<BTreeMap<String, String>> for Target {
    fn from(keys: BTreeMap<String, String>) -> Self {
        Self(keys)
    }
}
