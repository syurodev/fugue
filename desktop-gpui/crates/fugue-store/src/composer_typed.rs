//! The text typed in a composer, mirrored in its store (FUG-430). A session shown in two windows has one composer store
//! and one view of it in each window; each view reports what is typed and takes what the other reported, so both
//! windows show the same text. The key names the target the text was typed for, so text typed for another target is
//! never put in a view that shows this one.

#[derive(Debug, Default)]
pub(crate) struct TypedText {
    key: Option<String>,
    text: String,
}

impl TypedText {
    /// Records `text` as what is typed for `key`. True when that differs from what was held, so a view that sets its own
    /// input from the mirror does not report the same text back.
    pub(crate) fn set(&mut self, key: &str, text: &str) -> bool {
        if self.key.as_deref() == Some(key) && self.text == text {
            return false;
        }
        self.key = Some(key.to_owned());
        self.text = text.to_owned();
        true
    }

    /// What is typed for `key`, if the mirror holds text for it.
    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        (self.key.as_deref() == Some(key)).then_some(self.text.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_changes_the_mirror_once_and_the_same_text_again_changes_nothing() {
        let mut typed = TypedText::default();
        assert!(typed.set("session:a", "hi"));
        assert!(!typed.set("session:a", "hi"), "a view that took the text must not echo it");
        assert!(typed.set("session:a", "hi there"));
        assert_eq!(typed.get("session:a"), Some("hi there"));
    }

    #[test]
    fn text_typed_for_one_target_is_not_given_for_another() {
        let mut typed = TypedText::default();
        typed.set("session:a", "hi");
        assert_eq!(typed.get("session:b"), None);
        assert!(typed.set("session:b", ""));
        assert_eq!(typed.get("session:a"), None);
    }
}
