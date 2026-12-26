//! What memory hands a model. Each field is masked whole, as it is read, before anything cuts or
//! escapes it: a mask over the finished text does not find a value that was cut short or
//! rewritten. A search of a workspace the mask changes runs over the masked text alone
//! (`search/corpus.rs`).

use std::sync::Arc;

use crate::entry::Entry;
use crate::sql::EntryRow;
use crate::store::Memory;

/// A text with every protected value replaced.
pub type Mask = Arc<dyn Fn(&str) -> String + Send + Sync>;

impl Memory {
    /// This memory, whose `get`, `get_by_label`, `overview` and `search` mask every field they
    /// return with `mask`, and search the masked text. The other calls are as before.
    #[must_use]
    pub fn masking_with(&self, mask: Mask) -> Self {
        Self { mask: Some(mask), ..self.clone() }
    }

    /// Whether it changed one of `texts`.
    fn mask_all<'a>(&self, texts: impl Iterator<Item = &'a mut String>) -> bool {
        let Some(mask) = &self.mask else { return false };
        let mut changed = false;
        for text in texts.filter(|text| !text.is_empty()) {
            let masked = mask(text);
            changed |= masked != *text;
            *text = masked;
        }
        changed
    }

    /// Whether the mask changes `text`: then nobody may find an entry by it.
    pub(crate) fn hides(&self, text: &str) -> bool {
        self.mask.as_ref().is_some_and(|mask| mask(text) != text)
    }

    pub(crate) fn mask_entry(&self, entry: &mut Entry) {
        let fields = [&mut entry.label, &mut entry.summary, &mut entry.body, &mut entry.invalid_reason, &mut entry.superseded_by];
        self.mask_all(fields.into_iter().chain(&mut entry.keywords));
        let statuses = entry.anchor_statuses.iter_mut().map(|status| &mut status.anchor);
        let anchors = entry.anchors.iter_mut().chain(statuses);
        self.mask_all(anchors.flat_map(|anchor| [&mut anchor.root_name, &mut anchor.rel_path]));
    }

    /// The fields a search reads and returns, and whether one of them changed. The anchors stay:
    /// their files are read by them, and a search shows none.
    pub(crate) fn mask_row(&self, row: &mut EntryRow) -> bool {
        let fields = [&mut row.label, &mut row.summary, &mut row.body, &mut row.invalid_reason, &mut row.superseded_by];
        self.mask_all(fields.into_iter().chain(&mut row.keywords))
    }
}
