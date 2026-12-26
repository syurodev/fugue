//! The newest plan of a session, redacted: what a work item shows of a session linked to it. The
//! port of `LatestRedactedPlan`.
//!
//! Callers: `services::workitems`.

use fugue_platform::errcode::Error;
use fugue_transcript::{Content, Kind};

use super::read::{values_changing, MASK_ATTEMPTS};
use super::{content, locked_meanwhile, Transcripts};

pub(crate) struct Plan {
    pub(crate) item_id: String,
    /// When the item last changed, as it was stored; empty when unknown.
    pub(crate) changed_at: String,
    /// The one-based step the session is at; 0 when unknown.
    pub(crate) current_step: i64,
    pub(crate) steps: Vec<String>,
}

impl Transcripts {
    /// Which protected values a plan read now is masked with: it changes when they do. Each read
    /// holds it only for itself; who puts several into one answer compares it around them all.
    pub(crate) fn mask_generation(&self) -> u64 {
        self.mask.generation()
    }

    /// `None` when the session has no plan, or the vault is locked or locked meanwhile.
    pub(crate) async fn latest_plan(&self, session: &str) -> Result<Option<Plan>, Error> {
        let Some(epoch) = self.read_epoch().await? else { return Ok(None) };
        let (item, data) = match self.store.latest_plan_item(session).await {
            Ok(Some(found)) => found,
            Ok(None) => return Ok(None),
            Err(err) if locked_meanwhile(&err) => return Ok(None),
            Err(err) => return Err(err),
        };
        let mut generation = self.mask.generation();
        for _ in 0..MASK_ATTEMPTS {
            let decoded = match &data {
                Some(data) => content::decode(Kind::Plan, data.reveal())?,
                None => None,
            };
            let mut steps = Vec::new();
            if let Some(mut decoded) = decoded {
                content::redact(&mut decoded, self.mask.as_ref());
                if let Content::Plan(plan) = decoded {
                    steps = plan.steps;
                }
            }
            if !self.masked_alike(&mut generation) {
                continue;
            }
            let changed_at = if item.updated_at.is_empty() { &item.created_at } else { &item.updated_at };
            return Ok(self.still(&epoch).then(|| Plan {
                item_id: item.id.clone(),
                changed_at: changed_at.clone(),
                current_step: item.metadata.current_step,
                steps,
            }));
        }
        Err(values_changing())
    }
}
