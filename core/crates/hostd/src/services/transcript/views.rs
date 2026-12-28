//! The views of several stored items at once. What the cache does not hold is read in as few store
//! calls as the bounds of one call allow, never one call an item: each call queues behind the writes
//! of the running sessions.

use fugue_platform::errcode::{Code, Error};
use fugue_transcript::Kind;
use fugue_vendorstore::StoredItem;

use super::cache::ViewKey;
use super::content::{self, View};
use super::read::hides_text;
use super::Transcripts;

impl Transcripts {
    /// The redacted views of `items`, in their order. Only an item whose revision changed is read,
    /// decrypted and redacted again. The caller checks the vault afterwards.
    pub(super) async fn views_for(&self, session: &str, items: &[StoredItem]) -> Result<Vec<View>, Error> {
        let generation = self.mask.generation();
        let mut views = vec![View::default(); items.len()];
        // Where each missing view goes, with the epoch of the cache from before anything was read:
        // a view read before a lock dropped the cache is not kept.
        let mut missing = Vec::new();
        for (at, item) in items.iter().enumerate() {
            let key = ViewKey { session: session.to_owned(), item: item.id.clone(), revision: item.revision };
            match self.views.get(&key, generation) {
                Ok(view) => views[at] = view,
                Err(epoch) if item.payload_id.is_empty() || hides_text(item) => self.views.put(key, generation, epoch, &View::default()),
                Err(epoch) => missing.push((at, key, epoch)),
            }
        }
        let mut missing = missing.into_iter().peekable();
        while missing.peek().is_some() {
            let ids = missing.clone().map(|(at, ..)| items[at].payload_id.clone()).collect();
            let opened = self.store.open_payloads(session, ids).await?;
            if opened.is_empty() {
                return Err(Error::new(Code::Internal, "the transcript payloads were not read"));
            }
            // One call's plaintext is turned into views and dropped before the next is read.
            for (plain, (at, key, epoch)) in opened.into_iter().zip(&mut missing) {
                let kind = Kind::parse(&items[at].kind);
                let content = content::decode(kind, plain?.reveal())?;
                views[at] = content.map(|content| content::item_view(content, kind, self.mask.as_ref())).unwrap_or_default();
                self.views.put(key, generation, epoch, &views[at]);
            }
        }
        Ok(views)
    }
}
