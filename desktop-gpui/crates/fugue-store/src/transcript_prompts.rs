//! The session's earlier prompts (FUG-581), from the rows already loaded: no call of its own. A locked vault holds no
//! text, so there is no history behind it. A prompt whose text was cut is left out, so a recall never sends half of it.

use crate::items::Kind;
use crate::transcript::Transcript;

impl Transcript {
    /// The user's messages, oldest first.
    pub fn user_prompts(&self) -> Vec<String> {
        match self.rows() {
            Some(state) => state
                .rows()
                .iter()
                .filter(|row| row.r#type == "user")
                .filter_map(|row| state.text(&row.item_id))
                .filter(|text| !text.truncated)
                .map(|text| text.body.to_string())
                .collect(),
            None => self
                .items()
                .iter()
                .filter_map(|item| match &item.kind {
                    Kind::User(text) => Some(text.to_string()),
                    _ => None,
                })
                .collect(),
        }
    }
}
