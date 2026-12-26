//! Where in a file a fault is, as `ValidateConfig` answers it: a line and a column, both from 1,
//! the column counted in bytes. The answer matches the Go decoder for the vectors of
//! `testdata/parity.json`.

use toml_edit::{ImDocument, Item, TableLike, Value};

use crate::Error;

/// One step from the top of a file to the value at fault.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Step {
    Key(String),
    Index(usize),
}

/// The line and column of the byte `offset` of `text`.
fn line_column(text: &str, offset: usize) -> (u32, u32) {
    let before = &text.as_bytes()[..offset.min(text.len())];
    let line = before.iter().filter(|byte| **byte == b'\n').count() + 1;
    let column = before.len() - before.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1) + 1;
    (u32::try_from(line).unwrap_or(u32::MAX), u32::try_from(column).unwrap_or(u32::MAX))
}

/// Where a file that does not parse stops making sense.
pub(crate) fn syntax(text: &str, mut error: Error) -> Error {
    if let Err(found) = ImDocument::parse(text) {
        error.position = found.span().map(|span| line_column(text, span.start));
    }
    error
}

/// Sets the position of an error that names a path into `text`.
pub(crate) fn place(text: &str, mut error: Error) -> Error {
    if let Some(offset) = ImDocument::parse(text).ok().and_then(|doc| offset_of(doc.as_item(), &error.trail)) {
        error.position = Some(line_column(text, offset));
    }
    error
}

enum Node<'a> {
    Item(&'a Item),
    Value(&'a Value),
    Table(&'a dyn TableLike),
}

impl<'a> Node<'a> {
    fn table(&self) -> Option<&'a dyn TableLike> {
        match self {
            Self::Item(item) => item.as_table_like(),
            Self::Value(value) => value.as_inline_table().map(|table| table as &dyn TableLike),
            Self::Table(table) => Some(*table),
        }
    }

    fn at(&self, index: usize) -> Option<Node<'a>> {
        match self {
            Self::Item(Item::ArrayOfTables(tables)) => tables.get(index).map(|table| Node::Table(table)),
            Self::Item(Item::Value(value)) => value.as_array().and_then(|array| array.get(index)).map(Node::Value),
            Self::Value(value) => value.as_array().and_then(|array| array.get(index)).map(Node::Value),
            _ => None,
        }
    }
}

/// A key may hold what was typed where it does not belong, a password among them: not printed.
impl std::fmt::Debug for Step {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Step")
    }
}

/// The offset of what the last step of `trail` names: a value, or the key of a table and of a key
/// that nobody takes.
fn offset_of(root: &Item, trail: &[Step]) -> Option<usize> {
    let mut node = Node::Item(root);
    for (at, step) in trail.iter().enumerate() {
        let last = at + 1 == trail.len();
        node = match step {
            Step::Key(name) => {
                let (key, item) = node.table()?.get_key_value(name)?;
                if last {
                    let value = item.as_value().and_then(Value::span);
                    return value.or_else(|| key.span()).map(|span| span.start);
                }
                Node::Item(item)
            }
            Step::Index(index) => {
                let next = node.at(*index)?;
                if last {
                    return match next {
                        Node::Value(value) => value.span().map(|span| span.start),
                        _ => None,
                    };
                }
                next
            }
        };
    }
    None
}

/// The offset of a key nobody takes: the key itself, also when it opens a table.
pub(crate) fn place_key(text: &str, mut error: Error) -> Error {
    let Some((last, above)) = error.trail.split_last() else {
        return error;
    };
    let found = ImDocument::parse(text).ok().and_then(|doc| {
        let mut node = Node::Item(doc.as_item());
        for step in above {
            node = match step {
                Step::Key(name) => Node::Item(node.table()?.get_key_value(name)?.1),
                Step::Index(index) => node.at(*index)?,
            };
        }
        let Step::Key(name) = last else {
            return None;
        };
        let (key, item) = node.table()?.get_key_value(name)?;
        let span = key.span().or_else(|| item.span());
        span.map(|span| span.start)
    });
    error.position = found.map(|offset| line_column(text, offset));
    error
}
