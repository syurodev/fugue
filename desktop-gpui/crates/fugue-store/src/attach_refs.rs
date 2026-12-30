//! What a tray puts into a write: the files with their bytes, and the files and folders that go by their path alone
//! (FUG-704). A continuation of `attach_model.rs`.

use fugue_hostlink::{Upload, MAX_REFERENCE_TOTAL_BYTES};

use fugue_hostlink::FileKind;

use super::{next_id, Attached, FileSource, Offered, Tray};

impl Tray {
    /// Takes in what was opened or named. A reference waits for nothing.
    pub(super) fn push(&mut self, offered: Offered) {
        let (reference, source) = match offered.source {
            FileSource::Named(reference) => (Some(reference), None),
            bytes => (None, Some(bytes)),
        };
        self.items.push(Attached {
            id: next_id(),
            kind: FileKind::Other,
            name: offered.name,
            media_type: offered.media_type,
            size: offered.size,
            accepted: reference.is_some(),
            reference,
            source,
            data: None,
            thumb: None,
            refusal: None,
        });
    }

    /// Why `offered` cannot join: the host takes only so many bytes of names and paths in one message.
    pub(super) fn too_long(&self, offered: &Offered) -> Option<String> {
        let FileSource::Named(new) = &offered.source else { return None };
        let held = self.items.iter().filter_map(|i| i.reference.as_ref().map(|r| i.name.len() + r.path.len()));
        let total = held.sum::<usize>() + offered.name.len() + new.path.len();
        (total > MAX_REFERENCE_TOTAL_BYTES)
            .then(|| format!("\"{}\" was not added: the paths of the files are too long together.", offered.name))
    }

    /// The files of a write, in the order added, sharing their bytes. `references` is false for a host that takes
    /// none: their paths then go in the text (`lines`). Only call with nothing blocking.
    pub fn uploads(&self, references: bool) -> Vec<Upload> {
        self.items
            .iter()
            .filter_map(|i| match &i.reference {
                Some(reference) => {
                    references.then(|| Upload { name: i.name.clone(), reference: Some(reference.clone()), ..Upload::default() })
                }
                None => i.data.clone().map(|data| Upload { name: i.name.clone(), media_type: i.media_type.clone(), data, reference: None }),
            })
            .collect()
    }

    /// The paths among `ids` as they are written into a text, one on a line.
    pub(crate) fn lines(&self, ids: &[u64]) -> String {
        let named = self.items.iter().filter(|i| ids.contains(&i.id));
        named.filter_map(|i| i.reference.as_ref().map(|r| r.line.as_str())).collect::<Vec<_>>().join("\n")
    }
}
