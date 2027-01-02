//! The value of one field of a page an agent filled (FUG-515), and how a difference between two is written as lines.
//! Pure; its `Debug` prints no value.

use fugue_hostlink::{AgentField, AgentValue};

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

fn same_entry(a: &[(String, String)], b: &[(String, String)]) -> bool {
    let sorted = |entry: &[(String, String)]| {
        let mut all: Vec<(String, String)> = entry.to_vec();
        all.sort();
        all
    };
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

/// A value as a line keeps it: bounded, and with a space at either end made visible.
fn written(value: &str) -> String {
    if let Some((end, _)) = value.char_indices().nth(CHARS_MAX) {
        // Its end is not drawn, so nothing is said of it.
        return value[..end].to_owned();
    }
    let inner = value.trim_start_matches(' ');
    let before = value.len() - inner.len();
    let kept = inner.trim_end_matches(' ');
    format!("{}{kept}{}", SPACE_MARK.repeat(before), SPACE_MARK.repeat(inner.len() - kept.len()))
}

impl FieldValue {
    /// The value as lines to show beside `other`: a text is one; a list is one for each attribute of each entry that
    /// `other` does not have in that place, numbered by its entry, and the entries that are the same are only counted.
    /// `label` gives the label of an attribute, where it has one. The work is bounded beyond comparing the entries.
    pub(crate) fn lines<'a>(&self, other: Option<&Self>, label: impl Fn(&str) -> Option<&'a str>) -> Vec<String> {
        let entries = match self {
            Self::Text(text) => return vec![written(text)],
            Self::List(entries) => entries,
        };
        let others: &[Vec<(String, String)>] = match other {
            Some(Self::List(others)) => others,
            _ => &[],
        };
        let (mut lines, mut same, mut more) = (Vec::new(), 0usize, 0usize);
        for (at, entry) in entries.iter().enumerate() {
            if others.get(at).is_some_and(|other| same_entry(entry, other)) {
                same += 1;
                continue;
            }
            let number = at + 1;
            if entry.is_empty() {
                match lines.len() < LINES_MAX {
                    true => lines.push(format!("{number}. (no values)")),
                    false => more += 1,
                }
            }
            for (name, value) in entry {
                if lines.len() < LINES_MAX {
                    let name: String = label(name).unwrap_or(name).chars().take(NAME_MAX).collect();
                    lines.push(format!("{number}. {name}: {}", written(value)));
                } else {
                    more += 1;
                }
            }
        }
        if same > 0 {
            lines.insert(0, format!("{same} {} unchanged", if same == 1 { "entry" } else { "entries" }));
        }
        if more > 0 {
            lines.push(format!("{more} more {} not shown", if more == 1 { "line" } else { "lines" }));
        }
        lines
    }
}

#[cfg(test)]
#[path = "agent_value_tests.rs"]
mod tests;
