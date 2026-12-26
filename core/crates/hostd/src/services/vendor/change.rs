//! What the actor does for a live control: it says whether the session takes one, and records a
//! change once the vendor confirmed it. The control itself runs beside the actor (`controls.rs`),
//! so that the actor goes on reading the vendor, whose answer travels on the same stream.

use fugue_vendor_contract::SessionState;

use super::actor::{Actor, Fault};
use super::failure::{state_refused, Failed};
use super::live::Change;
use crate::config::LogLevel;

impl Actor {
    pub(super) fn admit(&self) -> Result<(), Failed> {
        match self.state.kind {
            SessionState::Ready | SessionState::Running | SessionState::AwaitingApproval | SessionState::Waiting => Ok(()),
            SessionState::Starting | SessionState::Detached | SessionState::Closed => Err(state_refused()),
        }
    }

    pub(super) async fn apply(&mut self, change: Change) -> Result<(), Fault> {
        let mut event = Self::state_event(self.state);
        match change {
            // The record follows what the session reports, never what was asked for.
            Change::Mode => return self.sync_permission_mode().await,
            Change::Model(model) => {
                event.model = Some(model.clone());
                self.append(event).await?;
                self.info.model = model;
            }
            Change::Effort { level, note } => {
                let renoted = self.host.activity.effort_note(&self.info.id) != note;
                // Before the event that tells of it, so that a client woken by the event reads it.
                self.host.activity.set_effort_note(&self.info.id, note);
                let moved = level != self.info.effort;
                // A note that changed is news too, also where the level stands.
                if !moved && !renoted {
                    return Ok(());
                }
                event.effort = moved.then(|| level.clone());
                self.append(event).await?;
                if moved {
                    self.info.effort = level;
                    self.log(LogLevel::Info, &format!("vendor session effort changed effort={}", self.info.effort));
                }
            }
        }
        Ok(())
    }
}
