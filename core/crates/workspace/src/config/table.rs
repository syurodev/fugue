//! A strict reading of one TOML table: every key is taken by its exact name and type, and a key
//! nobody takes is refused.

use toml::{Table, Value};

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
    table: Table,
}

impl Reader {
    pub fn root(table: Table) -> Self {
        Self { path: String::new(), table }
    }

    fn at(&self, key: &str) -> String {
        match self.path.as_str() {
            "" => key.to_owned(),
            path => format!("{path}.{key}"),
        }
    }

    fn take<T>(&mut self, key: &str, read: impl FnOnce(Value) -> Option<T>) -> Result<Option<T>> {
        match self.table.remove(key) {
            None => Ok(None),
            Some(value) => read(value).map(Some).ok_or_else(|| invalid(self.at(key), "invalid TOML type")),
        }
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
        self.take(key, strings)
    }

    fn reader(&self, key: &str, table: Table) -> Reader {
        Reader { path: self.at(key), table }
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
        let mut reader = self.reader(key, table);
        let out = read(&mut reader)?;
        reader.finish()?;
        Ok(Some(out))
    }

    /// The array of tables `key`.
    pub fn tables<T>(&mut self, key: &str, mut read: impl FnMut(&mut Reader) -> Result<T>) -> Result<Option<Vec<T>>> {
        let Some(items) = self.take(key, |value| match value {
            Value::Array(items) => items
                .into_iter()
                .map(|item| match item {
                    Value::Table(table) => Some(table),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>(),
            _ => None,
        })?
        else {
            return Ok(None);
        };
        items
            .into_iter()
            .map(|table| {
                let mut reader = self.reader(key, table);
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
            Some(key) => Err(invalid(self.at(key), "unknown configuration key")),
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
