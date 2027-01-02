//! The value of one field of a page an agent filled (FUG-515), and how a difference between two is written as lines.
//! Pure; its `Debug` prints no value.

use std::collections::BTreeMap;

use fugue_hostlink::{AgentField, AgentValue};

use crate::agent_script::foreign_letter;

/// The most lines one side of a difference is written as.
const LINES_MAX: usize = 40;
/// The most characters a value keeps in a line. More than a view draws, so that the view still says it was cut.
const CHARS_MAX: usize = 320;
/// The most characters the name of an attribute keeps.
const NAME_MAX: usize = 80;
/// Stands for a space at an end of a value, which would not be seen.
const SPACE_MARK: &str = "\u{2423}";

/// The value of one field: a text, or the entries of a list as the names and values of their attributes. The order of
/// the attributes of an entry is free.
#[derive(Clone)]
pub enum FieldValue {
    Text(String),
    List(Vec<Vec<(String, String)>>),
}

type Entry = Vec<(String, String)>;
/// An entry with its attributes in order.
type Keyed<'a> = Vec<&'a (String, String)>;

fn sorted(entry: &[(String, String)]) -> Keyed<'_> {
    let mut all: Vec<_> = entry.iter().collect();
    all.sort();
    all
}

fn same_entry(a: &[(String, String)], b: &[(String, String)]) -> bool {
    a.len() == b.len() && (a == b || sorted(a) == sorted(b))
}

impl PartialEq for FieldValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Text(a), Self::Text(b)) => a == b,
            (Self::List(a), Self::List(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_entry(a, b)),
            _ => false,
        }
    }
}

impl Eq for FieldValue {}

impl std::fmt::Debug for FieldValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(_) => f.write_str("Text(..)"),
            Self::List(entries) => write!(f, "List({})", entries.len()),
        }
    }
}

impl From<String> for FieldValue {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&str> for FieldValue {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<&AgentValue> for FieldValue {
    fn from(value: &AgentValue) -> Self {
        // The link lets no list into an entry of a list.
        let text = |field: &AgentField| match &field.value {
            AgentValue::Text(text) => text.clone(),
            AgentValue::List(_) => String::new(),
        };
        match value {
            AgentValue::Text(text) => Self::Text(text.clone()),
            AgentValue::List(entries) => {
                Self::List(entries.iter().map(|entry| entry.iter().map(|field| (field.name.clone(), text(field))).collect()).collect())
            }
        }
    }
}

/// The runs of spaces that are counted rather than drawn: a long one would push what follows out of sight.
const SPACES_COUNTED: usize = 3;

/// A value as a line keeps it: bounded, a space at either end or beside another one made visible and a long run of them
/// counted.
fn written(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars().peekable();
    let (mut first, mut room) = (true, CHARS_MAX + 1);
    while let Some(c) = chars.next() {
        if room == 0 {
            break;
        }
        room -= 1;
        if c == ' ' {
            let mut run = 1;
            while chars.next_if_eq(&' ').is_some() {
                run += 1;
            }
            match run {
                1 if !first && chars.peek().is_some() => out.push(' '),
                _ if run < SPACES_COUNTED => out.push_str(&SPACE_MARK.repeat(run)),
                _ => out.push_str(&format!("<{run} spaces>")),
            }
        } else {
            out.push(c);
        }
        first = false;
    }
    out
}

/// How one side of a difference is written.
pub(crate) struct Lines<'a, 'l> {
    /// The other side.
    pub(crate) other: Option<&'a FieldValue>,
    /// The label of an attribute, where it has one.
    pub(crate) label: &'a dyn Fn(&str) -> Option<&'l str>,
    /// True for an attribute that decides where the secret goes or what is trusted.
    pub(crate) deciding: &'a dyn Fn(&str) -> bool,
}

/// One side of a difference.
#[derive(Default)]
pub(crate) struct Side {
    pub(crate) lines: Vec<String>,
    /// For the lines that hold letters of two scripts: which letter, in words of the app.
    pub(crate) notes: Vec<String>,
}

/// Which of `entries` have an equal one among `others`, wherever it stands, each matched once.
fn matched<'a>(entries: &'a [Entry], others: &'a [Entry]) -> Vec<bool> {
    let mut left = BTreeMap::<Keyed<'_>, usize>::new();
    for entry in others {
        *left.entry(sorted(entry)).or_default() += 1;
    }
    entries.iter().map(|entry| left.get_mut(&sorted(entry)).filter(|count| **count > 0).map(|count| *count -= 1).is_some()).collect()
}

/// True where the entries that both lists have stand in another order: the longest run of them that both keep in the
/// same order is shorter than what they have in common. Entries that were added or taken out do not move the others.
fn reordered(entries: &[Entry], others: &[Entry]) -> bool {
    let theirs: Vec<Keyed<'_>> = others.iter().map(|entry| sorted(entry)).collect();
    // The length of the longest common sequence, one row of its table at a time.
    let mut row = vec![0usize; theirs.len() + 1];
    for entry in entries.iter().map(|entry| sorted(entry)) {
        let mut before = 0;
        for (at, other) in theirs.iter().enumerate() {
            let above = row[at + 1];
            row[at + 1] = if entry == *other { before + 1 } else { above.max(row[at]) };
            before = above;
        }
    }
    let common = matched(entries, others).into_iter().filter(|found| *found).count();
    row[theirs.len()] < common
}

impl FieldValue {
    /// Every text in the value.
    fn texts(&self) -> Vec<&str> {
        match self {
            Self::Text(text) => vec![text],
            Self::List(entries) => entries.iter().flatten().map(|(_, value)| value.as_str()).collect(),
        }
    }

    /// The value as lines to show beside the other one: a text is one; a list is one for each attribute of each entry
    /// that the other does not have anywhere, numbered by its entry, and the entries that are the same are only
    /// counted. Entries and attributes that decide come first.
    pub(crate) fn lines(&self, how: &Lines<'_, '_>) -> Side {
        let beside = how.other.map(Self::texts).unwrap_or_default();
        let entries = match self {
            Self::Text(text) => {
                let notes = foreign_letter(text, &beside).map(|letter| format!("Contains {letter}"));
                return Side { lines: vec![written(text)], notes: notes.into_iter().collect() };
            }
            Self::List(entries) => entries,
        };
        let others: &[Entry] = match how.other {
            Some(Self::List(others)) => others,
            _ => &[],
        };
        let mut differing: Vec<(usize, &Entry)> = entries
            .iter()
            .zip(matched(entries, others))
            .enumerate()
            .filter_map(|(at, (entry, found))| (!found).then_some((at + 1, entry)))
            .collect();
        let same = entries.len() - differing.len();
        differing.sort_by_key(|(_, entry)| !entry.iter().any(|(name, _)| (how.deciding)(name)));
        let (mut lines, mut notes, mut more, mut unseen) = (Vec::new(), Vec::new(), 0usize, 0usize);
        for (number, entry) in differing {
            if entry.is_empty() {
                match lines.len() < LINES_MAX {
                    true => lines.push(format!("{number}. (no values)")),
                    false => more += 1,
                }
            }
            let mut values: Vec<_> = entry.iter().collect();
            values.sort_by_key(|(name, _)| !(how.deciding)(name));
            for (name, value) in values {
                if lines.len() < LINES_MAX {
                    let label: String = (how.label)(name).unwrap_or(name).chars().take(NAME_MAX).collect();
                    lines.push(format!("{number}. {label}: {}", written(value)));
                    let note = foreign_letter(value, &beside).map(|letter| format!("Entry {number} contains {letter}"));
                    notes.extend(note.filter(|note| notes.last() != Some(note)));
                } else {
                    more += 1;
                    unseen += usize::from((how.deciding)(name));
                }
            }
        }
        if same > 0 {
            let moved = reordered(entries, others);
            let order = if moved { ", in another order" } else { "" };
            lines.insert(0, format!("{same} {} unchanged{order}", if same == 1 { "entry" } else { "entries" }));
        }
        if more > 0 {
            let decide = if unseen > 0 { format!(", {unseen} of them deciding where the secret goes") } else { String::new() };
            lines.push(format!("{more} more {} not shown{decide}", if more == 1 { "line" } else { "lines" }));
        }
        Side { lines, notes }
    }
}

#[cfg(test)]
#[path = "agent_value_tests.rs"]
mod tests;
