//! A strict reading of one TOML table: every key is taken by its exact name and type, and a key
//! nobody takes is refused.

use toml::{Table, Value};

use super::locate::Step;
use super::secret::contains_secret;
use crate::{Error, Kind, Result};

/// The most characters of a key an error carries.
const KEY_MAX: usize = 128;

pub(super) fn invalid(key: impl Into<String>, message: &'static str) -> Error {
    let mut err = Error::new(Kind::ConfigInvalid, message);
    // The names of unknown keys and tables are the file's own text.
    let key: String = key.into();
    let secret = contains_secret(&key) || key.split('.').any(contains_secret);
    err.key = Some(key.chars().take(KEY_MAX).collect::<String>()).filter(|key| !key.is_empty() && !secret);
    err
}

pub(super) struct Reader {
    path: String,
    trail: Vec<Step>,
    table: Table,
}

/// What was wrong with a key: its value, or that nobody takes it.
pub(super) enum Fault {
    Value,
    Unknown,
}

impl Reader {
    pub fn root(table: Table) -> Self {
        Self { path: String::new(), trail: Vec::new(), table }
    }

    fn at(&self, key: &str) -> String {
        match self.path.as_str() {
            "" => key.to_owned(),
            path => format!("{path}.{key}"),
        }
    }

    fn fault(&self, key: &str, fault: Fault, element: Option<usize>) -> Error {
        let message = match fault {
            Fault::Value => "invalid TOML type",
            Fault::Unknown => "unknown configuration key",
        };
        let mut error = invalid(self.at(key), message);
        error.trail = self.trail.clone();
        error.trail.push(Step::Key(key.to_owned()));
        error.trail.extend(element.map(Step::Index));
        error.unknown = matches!(fault, Fault::Unknown);
        error
    }

    fn take<T>(&mut self, key: &str, read: impl FnOnce(Value) -> Option<T>) -> Result<Option<T>> {
        self.take_items(key, |_| true, read)
    }

    /// [`Reader::take`] of an array: a wrong element is where the fault is.
    fn take_items<T>(&mut self, key: &str, item: impl Fn(&Value) -> bool, read: impl FnOnce(Value) -> Option<T>) -> Result<Option<T>> {
        let Some(value) = self.table.remove(key) else {
            return Ok(None);
        };
        let element = value.as_array().and_then(|items| items.iter().position(|one| !item(one)));
        read(value).map(Some).ok_or_else(|| self.fault(key, Fault::Value, element))
    }

    pub fn string(&mut self, key: &str) -> Result<Option<String>> {
        self.take(key, |value| match value {
            Value::String(text) => Some(text),
            _ => None,
        })
    }

    pub fn text(&mut self, key: &str) -> Result<String> {
        Ok(self.string(key)?.unwrap_or_default())
    }

    pub fn boolean(&mut self, key: &str) -> Result<Option<bool>> {
        self.take(key, |value| value.as_bool())
    }

    pub fn integer(&mut self, key: &str) -> Result<Option<i64>> {
        self.take(key, |value| value.as_integer())
    }

    pub fn strings(&mut self, key: &str) -> Result<Option<Vec<String>>> {
        self.take_items(key, Value::is_str, strings)
    }

    fn reader(&self, key: &str, index: Option<usize>, table: Table) -> Reader {
        let mut trail = self.trail.clone();
        trail.push(Step::Key(key.to_owned()));
        trail.extend(index.map(Step::Index));
        Reader { path: self.at(key), trail, table }
    }

    /// The table `key`, read by `read`, which must take every key of it.
    pub fn table<T>(&mut self, key: &str, read: impl FnOnce(&mut Reader) -> Result<T>) -> Result<Option<T>> {
        let Some(table) = self.take(key, |value| match value {
            Value::Table(table) => Some(table),
            _ => None,
        })?
        else {
            return Ok(None);
        };
        let mut reader = self.reader(key, None, table);
        let out = read(&mut reader)?;
        reader.finish()?;
        Ok(Some(out))
    }

    /// The array of tables `key`.
    pub fn tables<T>(&mut self, key: &str, mut read: impl FnMut(&mut Reader) -> Result<T>) -> Result<Option<Vec<T>>> {
        let Some(items) = self
            .take_items(key, Value::is_table, |value| match value {
                Value::Array(items) => items
                    .into_iter()
                    .map(|item| match item {
                        Value::Table(table) => Some(table),
                        _ => None,
                    })
                    .collect::<Option<Vec<_>>>(),
                _ => None,
            })
            // As Go: an array of the wrong things is named at its key, not at the element.
            .map_err(|mut error| {
                if matches!(error.trail.last(), Some(Step::Index(_))) {
                    error.trail.pop();
                    error.unknown = true;
                }
                error
            })?
        else {
            return Ok(None);
        };
        items
            .into_iter()
            .enumerate()
            .map(|(index, table)| {
                let mut reader = self.reader(key, Some(index), table);
                let out = read(&mut reader)?;
                reader.finish()?;
                Ok(out)
            })
            .collect::<Result<_>>()
            .map(Some)
    }

    /// The names of the keys still in the table.
    pub fn keys(&self) -> Vec<String> {
        self.table.keys().cloned().collect()
    }

    pub fn finish(&self) -> Result<()> {
        match self.table.keys().next() {
            Some(key) => Err(self.fault(key, Fault::Unknown, None)),
            None => Ok(()),
        }
    }
}

fn strings(value: Value) -> Option<Vec<String>> {
    match value {
        Value::Array(items) => items
            .into_iter()
            .map(|item| match item {
                Value::String(text) => Some(text),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}
