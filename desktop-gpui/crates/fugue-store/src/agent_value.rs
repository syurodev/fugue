//! The value of one field of a page an agent filled (FUG-515), and how a difference between two is written as lines.
//! Pure; its `Debug` prints no value.

use fugue_hostlink::{AgentField, AgentValue};
use similar::{capture_diff_slices, Algorithm, DiffOp};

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

/// The runs of spaces that are counted rather than drawn: a long one would push what follows out of sight.
const SPACES_COUNTED: usize = 3;

/// A value as a line keeps it: bounded, a space at either end or beside another one made visible, a long run of them
/// counted, and with `spell` every letter outside plain ASCII written as its code.
fn written(value: &str, spell: bool) -> String {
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
        } else if spell && !c.is_ascii() {
            out.push_str(&format!("<U+{:04X}>", u32::from(c)));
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
    /// Write letters outside plain ASCII as their codes.
    pub(crate) spell: bool,
}

type Entry = Vec<(String, String)>;
/// An entry with its attributes in order.
type Keyed<'a> = Vec<&'a (String, String)>;

fn sorted(entry: &Entry) -> Keyed<'_> {
    let mut all: Vec<_> = entry.iter().collect();
    all.sort();
    all
}

/// The entries with their attributes in order, themselves in order, and where each stood.
fn ordered(entries: &[Entry]) -> (Vec<Keyed<'_>>, Vec<usize>) {
    let mut all: Vec<_> = entries.iter().map(sorted).zip(0..).collect();
    all.sort();
    all.into_iter().unzip()
}

/// Which of `entries` have an equal one among `others`, wherever it stands, each matched once: what two ordered lists
/// have in common is what the two lists have in common.
fn matched(entries: &[Entry], others: &[Entry]) -> Vec<bool> {
    let ((mine, stood), (theirs, _)) = (ordered(entries), ordered(others));
    let mut found = vec![false; entries.len()];
    for op in capture_diff_slices(Algorithm::Myers, &theirs, &mine) {
        if let DiffOp::Equal { new_index, len, .. } = op {
            stood[new_index..new_index + len].iter().for_each(|&at| found[at] = true);
        }
    }
    found
}

impl FieldValue {
    /// True when every value is plain ASCII.
    pub(crate) fn is_ascii(&self) -> bool {
        match self {
            Self::Text(text) => text.is_ascii(),
            Self::List(entries) => entries.iter().flatten().all(|(_, value)| value.is_ascii()),
        }
    }

    /// The value as lines to show beside the other one: a text is one; a list is one for each attribute of each entry
    /// that the other does not have anywhere, numbered by its entry, and the entries that are the same are only
    /// counted. Entries and attributes that decide come first.
    pub(crate) fn lines(&self, how: &Lines<'_, '_>) -> Vec<String> {
        let entries = match self {
            Self::Text(text) => return vec![written(text, how.spell)],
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
        let (mut lines, mut more, mut unseen) = (Vec::new(), 0usize, 0usize);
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
                    lines.push(format!("{number}. {label}: {}", written(value, how.spell)));
                } else {
                    more += 1;
                    unseen += usize::from((how.deciding)(name));
                }
            }
        }
        if same > 0 {
            let moved = same == entries.len() && same == others.len() && how.other != Some(self);
            let order = if moved { ", in another order" } else { "" };
            lines.insert(0, format!("{same} {} unchanged{order}", if same == 1 { "entry" } else { "entries" }));
        }
        if more > 0 {
            let decide = if unseen > 0 { format!(", {unseen} of them deciding where the secret goes") } else { String::new() };
            lines.push(format!("{more} more {} not shown{decide}", if more == 1 { "line" } else { "lines" }));
        }
        lines
    }
}

#[cfg(test)]
#[path = "agent_value_tests.rs"]
mod tests;
