//! The language a fenced block is read in (FUG-716): the one its fence names, else a guess from its code. The source
//! of a text is never written to: the painter and the headers ask here when they read the tag, so what is parsed and
//! copied is what came in.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use gpui::SharedString;

use crate::guess;

/// The tag of a block the app fences itself (math, a text shown as written): no guess and no name in its header.
pub const NO_GUESS: &str = "as-written";
/// The name of a block no rule names; it stays plain.
const PLAIN: &str = "text";
/// How many guesses are kept before all are dropped.
const KEPT: usize = 512;

thread_local! {
    /// By what the rules read of a block: its length past that and a hash.
    static GUESSED: RefCell<HashMap<(bool, u64), Option<&'static str>>> = RefCell::default();
}

/// `guess::language`, run once for a block: a view asks at every draw and at every piece of a streamed answer.
fn kept(code: &str) -> Option<&'static str> {
    let mut hasher = DefaultHasher::new();
    let read = code.len().min(guess::READ);
    code.as_bytes().get(..read).hash(&mut hasher);
    let key = (code.len() > guess::READ, hasher.finish());
    GUESSED.with(|guessed| {
        let mut guessed = guessed.borrow_mut();
        if let Some(language) = guessed.get(&key) {
            return *language;
        }
        #[cfg(test)]
        tests::RUNS.with(|runs| runs.set(runs.get() + 1));
        let language = guess::language(code);
        if guessed.len() >= KEPT {
            guessed.clear();
        }
        guessed.insert(key, language);
        language
    })
}

/// The language of a block whose fence names `tag`, if any: what the header shows and the painter reads. `None` for
/// the app's own fences.
pub fn language_of(tag: Option<SharedString>, code: &str) -> Option<SharedString> {
    match tag {
        Some(tag) if tag == NO_GUESS => None,
        Some(tag) => Some(tag),
        None => Some(kept(code).unwrap_or(PLAIN).into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local!(pub(super) static RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

    #[test]
    fn a_named_tag_stays_a_bare_one_is_guessed_and_the_apps_own_has_no_name() {
        assert_eq!(language_of(Some("rust".into()), "git status").as_deref(), Some("rust"));
        assert_eq!(language_of(None, "git status").as_deref(), Some("bash"));
        assert_eq!(language_of(None, "hello there").as_deref(), Some("text"));
        assert_eq!(language_of(Some(NO_GUESS.into()), "git status"), None);
    }

    #[test]
    fn a_block_is_judged_once_however_often_it_is_drawn() {
        for _ in 0..3 {
            assert_eq!(language_of(None, "cargo build").as_deref(), Some("bash"));
            assert_eq!(language_of(None, "nothing known").as_deref(), Some("text"));
        }
        assert_eq!(RUNS.with(std::cell::Cell::get), 2);
    }
}
