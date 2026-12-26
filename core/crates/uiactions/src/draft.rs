//! The values of a draft: what a field may take, cleaned and normalised.

use unicode_general_category::{get_general_category, GeneralCategory};
use unicode_normalization::UnicodeNormalization;

use crate::registry::{Field, FieldType};

/// One value as the agent sent it. A number keeps its spelling.
#[derive(Clone, PartialEq, Eq)]
pub enum DraftValue {
    Text(String),
    Number(String),
    Bool(bool),
    /// Null, a list or an object: no field takes one.
    Other,
}

impl DraftValue {
    /// What the value counts against the draft's size.
    pub(crate) fn size(&self) -> usize {
        match self {
            Self::Text(text) | Self::Number(text) => text.len(),
            Self::Bool(_) => "false".len(),
            Self::Other => 0,
        }
    }
}

/// Whether a field name looks like a secret's: one of the words between its underscores is
/// `passphrase`, `password`, `token`, `secret`, `keymaterial`, or `key` then `material`.
pub fn is_secret_name(name: &str) -> bool {
    let lowered = name.to_lowercase();
    let words: Vec<&str> = lowered.split('_').collect();
    words.iter().any(|word| matches!(*word, "passphrase" | "password" | "token" | "secret" | "keymaterial"))
        || words.windows(2).any(|pair| pair == ["key", "material"])
}

/// Whether the desktop can show the text as it is: no control, format (which holds every
/// bidirectional control), line or paragraph separator character. Combining marks and jamo are
/// ordinary input.
pub(crate) fn is_clean(text: &str) -> bool {
    text.chars().all(|c| {
        !c.is_control()
            && !matches!(
                get_general_category(c),
                GeneralCategory::Format | GeneralCategory::LineSeparator | GeneralCategory::ParagraphSeparator
            )
    })
}

/// The value as normalised text and as sent, or `None` when the field does not take it. A host
/// name must be ASCII as sent: normalisation would turn a look-alike into a letter and so change
/// the host the agent named.
pub(crate) fn normalize(field: &Field, raw: &DraftValue) -> Option<(String, String)> {
    let sent = match raw {
        DraftValue::Text(text) => text.clone(),
        DraftValue::Number(text) if field.kind == FieldType::Int => text.clone(),
        DraftValue::Bool(value) if field.kind == FieldType::Bool => value.to_string(),
        _ => return None,
    };
    if !is_clean(&sent) || (field.kind == FieldType::Text && field.host && !sent.is_ascii()) {
        return None;
    }
    let composed: String = sent.nfc().collect();
    is_clean(&composed).then_some((composed, sent))
}

/// The field's rule for its type.
pub(crate) fn type_allows(field: &Field, value: &str) -> bool {
    match field.kind {
        FieldType::Int => int_allows(field, value),
        FieldType::Enum => field.values.iter().any(|allowed| allowed == value),
        FieldType::Bool => value == "true" || value == "false",
        FieldType::Text => !field.host || value.is_ascii(),
        FieldType::Path | FieldType::Ref => !value.is_empty(),
    }
}

/// Decimal digits only: no sign, space or exponent.
fn int_allows(field: &Field, value: &str) -> bool {
    if value.is_empty() || value.len() > 9 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    value.parse::<u32>().is_ok_and(|number| number >= field.min && (field.max == 0 || number <= field.max))
}
