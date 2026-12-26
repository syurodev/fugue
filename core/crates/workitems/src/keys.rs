//! The forms of keys and the prefix a workspace's local keys start with.

use unicode_general_category::{get_general_category, GeneralCategory};

use crate::error::{invalid_key, Failure};

/// Checks `[A-Z][A-Z0-9]{0,5}`.
pub fn validate_key_prefix(prefix: &str) -> Result<(), Failure> {
    let mut bytes = prefix.bytes();
    let first = bytes.next().is_some_and(|b| b.is_ascii_uppercase());
    let rest = prefix.len() <= 6 && bytes.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    match first && rest {
        true => Ok(()),
        false => Err(invalid_key("key prefix must match [A-Z][A-Z0-9]{0,5}")),
    }
}

/// `[A-Z][A-Z0-9_]{1,9}-[1-9][0-9]{0,6}`.
pub(crate) fn is_jira_key(key: &str) -> bool {
    let Some((project, number)) = key.split_once('-') else { return false };
    let project_byte = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_';
    (2..=10).contains(&project.len())
        && project.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
        && project.bytes().all(project_byte)
        && (1..=7).contains(&number.len())
        && !number.starts_with('0')
        && number.bytes().all(|b| b.is_ascii_digit())
}

/// Checks the form of a Jira key.
pub fn validate_jira_key(key: &str) -> Result<(), Failure> {
    match is_jira_key(key) {
        true => Ok(()),
        false => Err(invalid_key("jira key must match [A-Z][A-Z0-9_]{1,9}-[1-9][0-9]{0,6}")),
    }
}

/// A letter or a decimal digit, as Go's `unicode.IsLetter` and `IsDigit` tell them.
fn in_word(c: char) -> bool {
    use GeneralCategory::{DecimalNumber, LowercaseLetter, ModifierLetter, OtherLetter, TitlecaseLetter, UppercaseLetter};
    matches!(get_general_category(c), UppercaseLetter | LowercaseLetter | TitlecaseLetter | ModifierLetter | OtherLetter | DecimalNumber)
}

/// The capital Latin letter a character stands for in a prefix, or itself for ASCII.
fn fold(c: char) -> Option<char> {
    if c.is_ascii() {
        return Some(c.to_ascii_uppercase());
    }
    let folded = match c {
        'đ' | 'Đ' => 'D',
        'á' | 'à' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ấ' | 'ầ' | 'ẩ' | 'ẫ' | 'ậ' => {
            'A'
        }
        'Á' | 'À' | 'Ả' | 'Ã' | 'Ạ' | 'Ă' | 'Ắ' | 'Ằ' | 'Ẳ' | 'Ẵ' | 'Ặ' | 'Â' | 'Ấ' | 'Ầ' | 'Ẩ' | 'Ẫ' | 'Ậ' => {
            'A'
        }
        'é' | 'è' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ' => 'E',
        'É' | 'È' | 'Ẻ' | 'Ẽ' | 'Ẹ' | 'Ê' | 'Ế' | 'Ề' | 'Ể' | 'Ễ' | 'Ệ' => 'E',
        'í' | 'ì' | 'ỉ' | 'ĩ' | 'ị' | 'Í' | 'Ì' | 'Ỉ' | 'Ĩ' | 'Ị' => 'I',
        'ó' | 'ò' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ớ' | 'ờ' | 'ở' | 'ỡ' | 'ợ' => {
            'O'
        }
        'Ó' | 'Ò' | 'Ỏ' | 'Õ' | 'Ọ' | 'Ô' | 'Ố' | 'Ồ' | 'Ổ' | 'Ỗ' | 'Ộ' | 'Ơ' | 'Ớ' | 'Ờ' | 'Ở' | 'Ỡ' | 'Ợ' => {
            'O'
        }
        'ú' | 'ù' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự' => 'U',
        'Ú' | 'Ù' | 'Ủ' | 'Ũ' | 'Ụ' | 'Ư' | 'Ứ' | 'Ừ' | 'Ử' | 'Ữ' | 'Ự' => 'U',
        'ý' | 'ỳ' | 'ỷ' | 'ỹ' | 'ỵ' | 'Ý' | 'Ỳ' | 'Ỷ' | 'Ỹ' | 'Ỵ' => 'Y',
        _ => return None,
    };
    Some(folded)
}

/// Up to six initials of the words of a workspace name; `WRK` when it has none.
pub fn default_key_prefix(workspace_name: &str) -> String {
    let mut prefix = String::new();
    for word in workspace_name.split(|c| !in_word(c)) {
        if prefix.len() >= 6 {
            break;
        }
        let first = prefix.is_empty();
        let initial = word.chars().filter_map(fold).find(|c| c.is_ascii_uppercase() || (!first && c.is_ascii_digit()));
        prefix.extend(initial);
    }
    if prefix.is_empty() {
        prefix.push_str("WRK");
    }
    prefix
}
