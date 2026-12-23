//! The host's model list names the session's model and marks its row, and is read on demand. A running session's chip
//! needs the name without the menu having been opened, and a picked model needs its mark (FUG-578), so the list is read
//! once for each model the session is described with.

use fugue_hostlink::ComposerCommand;

use crate::composer_model::ComposerState;

impl ComposerState {
    /// The read of the list, the first time the shown session is described with this model. Asked once: an id the list
    /// does not hold, or a read that failed, leaves things as they are.
    pub(crate) fn read_label(&mut self) -> Vec<ComposerCommand> {
        let Some(model) = self.info().map(|info| info.model.clone()) else { return Vec::new() };
        // The default model has no id to name, and with no list there is no mark to move.
        let nothing_to_do = model.is_empty() && self.models.is_none() && self.label_asked.is_none();
        if nothing_to_do || self.label_asked.as_ref() == Some(&model) {
            return Vec::new();
        }
        self.label_asked = Some(model);
        self.read_models()
    }
}
