//! A title as it is compared: here because this crate already takes option labels apart, and the
//! host's order of a list by name needs the same tables (FUG-693).

use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

/// `title` with no accents and no case, and the Vietnamese `đ`, which has no decomposition, as `d`.
pub fn fold_title(title: &str) -> String {
    let folded: String = title.nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).collect();
    folded.replace('\u{111}', "d")
}
