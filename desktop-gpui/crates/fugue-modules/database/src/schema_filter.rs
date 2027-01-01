//! Which schemas show under a connection's filter, as the host matches them. An empty filter shows everything; an
//! entry is a name, `database.name`, or a pattern with `*`.

use std::collections::HashSet;

use crate::validate::MAX_FILTER_ENTRIES;

/// Why a change of the filter was not made, which the form says where it was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The filter holds as many entries as the host takes.
    Full,
    /// Nothing would be left of it, and an empty filter shows every schema.
    LastShown,
}

impl Refused {
    pub fn words(self) -> &'static str {
        match self {
            Self::Full => "At most 64 names or patterns. Remove one to add another.",
            Self::LastShown => "One schema stays ticked: with none, every schema would show.",
        }
    }
}

/// The filter with a typed name or pattern added.
pub fn added(filter: &[String], entry: &str) -> Result<Vec<String>, Refused> {
    let mut next = filter.to_vec();
    if next.iter().any(|held| held == entry) {
        return Ok(next);
    }
    if next.len() >= MAX_FILTER_ENTRIES {
        return Err(Refused::Full);
    }
    next.push(entry.to_owned());
    Ok(next)
}

fn is_pattern(entry: &str) -> bool {
    entry.contains('*')
}

/// `*` stands for any run of characters.
fn matches(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(last) = parts.next_back() else { return pattern == text };
    let Some(mut rest) = text.strip_prefix(first) else { return false };
    for part in parts {
        let Some(at) = rest.find(part) else { return false };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(last)
}

/// The names a filter writes out, looked up and not searched, and its patterns: 2,000 schemas under a long
/// filter stay cheap.
struct Split<'a> {
    names: HashSet<&'a str>,
    patterns: Vec<&'a str>,
}

impl<'a> Split<'a> {
    fn of(filter: &'a [String]) -> Self {
        let (patterns, names): (Vec<&str>, Vec<&str>) = filter.iter().map(String::as_str).partition(|entry| is_pattern(entry));
        Self { names: names.into_iter().collect(), patterns }
    }

    fn named(&self, name: &str, database: &str) -> bool {
        self.names.contains(name) || self.names.contains(format!("{database}.{name}").as_str())
    }

    fn held(&self, name: &str, database: &str) -> Option<&'a str> {
        self.patterns.iter().copied().find(|pattern| covers(pattern, name, database))
    }
}

/// How one schema of the server stands under a filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark<'a> {
    pub shown: bool,
    /// The pattern that shows it: its box cannot turn it off, the pattern has to change.
    pub pattern: Option<&'a str>,
}

/// The mark of each of `names`, the schemas of `database`.
pub fn marks<'a, 'n>(filter: &'a [String], names: impl IntoIterator<Item = &'n str>, database: &str) -> Vec<Mark<'a>> {
    let split = Split::of(filter);
    let mark = |name: &str| {
        let pattern = split.held(name, database);
        Mark { shown: filter.is_empty() || pattern.is_some() || split.named(name, database), pattern }
    };
    names.into_iter().map(mark).collect()
}

/// The entries of the filter that no box of the server's list stands for: patterns, and names it did not list.
pub fn own_entries<'a>(filter: &[String], names: impl IntoIterator<Item = &'a str>, database: &str) -> Vec<usize> {
    let listed: HashSet<&str> = names.into_iter().collect();
    let prefix = format!("{database}.");
    let boxed = |entry: &str| listed.contains(entry) || entry.strip_prefix(&prefix).is_some_and(|name| listed.contains(name));
    let own = filter.iter().enumerate().filter(|(_, entry)| is_pattern(entry) || !boxed(entry));
    own.map(|(at, _)| at).collect()
}

fn covers(entry: &str, name: &str, database: &str) -> bool {
    let qualified = entry.contains('.') && (matches(entry, &format!("{database}.{name}")) || entry == name);
    qualified || matches(entry, name)
}

/// The filter after one schema of the unfiltered list `all` is ticked or unticked. It goes back to empty only
/// when every schema shows and every entry is one of them, so that a hidden schema never comes back by ticking
/// another and a pattern or a schema of another database is never dropped. It is never emptied by unticking.
pub fn toggled(filter: &[String], all: &[String], database: &str, name: &str, on: bool) -> Result<Vec<String>, Refused> {
    let (patterns, named): (Vec<&String>, Vec<&String>) = filter.iter().partition(|entry| is_pattern(entry));
    let mut next: Vec<String> = if filter.is_empty() { all.to_vec() } else { named.into_iter().cloned().collect() };
    let qualified = format!("{database}.{name}");
    if !on {
        next.retain(|entry| entry != name && *entry != qualified);
    } else if !next.iter().any(|entry| entry == name) {
        next.push(name.to_owned());
    }
    let written = Split::of(&next);
    let every = patterns.is_empty() && all.iter().all(|schema| written.named(schema, database));
    if every && own_entries(&next, all.iter().map(String::as_str), database).is_empty() {
        return Ok(Vec::new());
    }
    next.extend(patterns.into_iter().cloned());
    if !on && next.is_empty() {
        return Err(Refused::LastShown);
    }
    Ok(next)
}

#[cfg(test)]
#[path = "schema_filter_tests.rs"]
mod tests;
