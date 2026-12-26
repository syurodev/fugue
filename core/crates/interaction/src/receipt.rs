//! The one-use receipt of an approval of one of Fugue's own tools. It is good for exactly the
//! binding it was issued for, once.

use fugue_platform::errcode::{Code, Error};

use crate::owner::{overdue, vault_locked, Owner};
use crate::types::{Answer, Binding, Kind};

/// What a claimed receipt carries.
pub struct Receipt {
    pub request_id: String,
    pub operation_id: String,
    /// The chosen option of a selection.
    pub selected_option: String,
    /// The answers of a question, without secret values.
    pub answers: Vec<Answer>,
}

impl Owner {
    /// Consumes a receipt at the point of use. `kind` is what the caller is about to do with it:
    /// only a [`Kind::Confirm`] receipt lets a tool run. Refused while the vault is locked, after
    /// the deadline, for another binding and the second time.
    pub fn claim_receipt(&self, receipt_id: &str, kind: Kind, expected: &Binding) -> Result<Receipt, Error> {
        if receipt_id.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "receipt ID and expected binding are required"));
        }
        let (mut state, now) = self.state();
        if !self.vault_unlocked() {
            return Err(vault_locked());
        }
        let entry = state
            .by_request
            .values()
            .find(|entry| entry.ticket.resolution.as_ref().is_some_and(|resolution| resolution.receipt_id == receipt_id))
            .ok_or_else(|| Error::new(Code::NotFound, "interaction receipt not found"))?;
        let request = &entry.ticket.request;
        if overdue(request, now) {
            return Err(Error::new(Code::DeadlineExceeded, "interaction receipt has expired"));
        }
        if request.kind != kind {
            return Err(Error::new(Code::PermissionDenied, "interaction receipt kind does not match claim"));
        }
        if request.binding != *expected {
            return Err(Error::new(Code::PermissionDenied, "interaction receipt binding does not match execution context"));
        }
        let request_id = entry.ticket.request_id.clone();
        let ticket = state.forget(&request_id).map(|entry| entry.ticket.without_secrets());
        let ticket = ticket.ok_or_else(|| Error::new(Code::NotFound, "interaction receipt not found"))?;
        let resolution = ticket.resolution.ok_or_else(|| Error::new(Code::NotFound, "interaction receipt not found"))?;
        Ok(Receipt {
            request_id,
            operation_id: ticket.request.operation_id.clone(),
            selected_option: resolution.selected_option,
            answers: resolution.answers,
        })
    }
}
