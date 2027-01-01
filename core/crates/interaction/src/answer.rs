//! A user's answer: what may be answered, and what an answer records. The first answer wins and
//! the request never changes after it.

use std::collections::HashSet;

use fugue_platform::errcode::{Code, Error};

use crate::owner::{expired, not_found, vault_locked, Owner};
use crate::spec::bounded;
use crate::state::{Now, State};
use crate::types::{Answer, Choice, Decision, Kind, Outcome, Question, Resolution, Spec, Ticket};
use crate::{MAX_ANSWER_BYTES, MAX_NOTE_BYTES, MAX_OPTIONS, MAX_QUESTIONS, MAX_SECRET_ANSWER_BYTES};

impl Owner {
    /// Records the answer to a request that waits. While the vault is locked only a denial is
    /// taken. A vendor's request never yields a receipt or a grant.
    pub fn answer(&self, decision: Decision) -> Result<Ticket, Error> {
        if decision.request_id.is_empty() {
            return Err(invalid("interaction request ID is required"));
        }
        if decision.incarnation.is_empty() || decision.incarnation != self.incarnation() {
            return Err(Error::new(Code::InteractionStaleIncarnation, "interaction request belongs to a previous incarnation"));
        }
        self.change(|state, now| self.record(state, now, decision))
    }

    /// The user started what a [`Kind::Action`] request asks for: the only way to end one as
    /// [`Outcome::Started`]. It succeeds once, while the request waits and the vault is unlocked.
    pub fn start(&self, request_id: &str) -> Result<(), Error> {
        self.change(|state, now| {
            if !self.vault_unlocked() {
                return Err(vault_locked());
            }
            let entry = state.by_request.get(request_id).ok_or_else(not_found)?;
            if entry.ticket.request.kind != Kind::Action {
                return Err(not_offered("outcome not offered"));
            }
            if entry.ticket.resolution.is_some() {
                return Err(answered());
            }
            if entry.overdue(now) {
                state.expire(request_id, now);
                return Err(expired());
            }
            state.resolve(request_id, Resolution::new(Outcome::Started, now.wall), now);
            Ok(())
        })
    }

    fn record(&self, state: &mut State, now: Now, decision: Decision) -> Result<Ticket, Error> {
        let id = decision.request_id.clone();
        let entry = state.by_request.get(&id).ok_or_else(not_found)?;
        if entry.ticket.resolution.is_some() {
            return Err(answered());
        }
        if entry.overdue(now) {
            state.expire(&id, now);
            return Err(expired());
        }
        check_limits(&entry.ticket, &decision)?;
        if !self.vault_unlocked() && decision.outcome != Outcome::Denied {
            return Err(vault_locked());
        }
        let mut resolution = Resolution::new(decision.outcome, now.wall);
        apply(&entry.ticket.request, decision, &mut resolution)?;
        // An approval of one of Fugue's own tools is good for one run of exactly what was shown.
        let allows = matches!(resolution.outcome, Outcome::AllowedOnce | Outcome::AllowedSession);
        let answered = resolution.outcome == Outcome::Answered;
        if !entry.ticket.request.relayed && (allows || answered) {
            resolution.receipt_id = self.new_id()?;
        }
        // The key is the one of the policy the user was asked under: after a change of that
        // policy nothing looks it up.
        let grant = entry.grant.clone().filter(|_| resolution.outcome == Outcome::AllowedSession);
        state.resolve(&id, resolution, now);
        let ticket = state.by_request.get(&id).ok_or_else(not_found)?.ticket.clone().without_secrets();
        if let Some(grant) = grant {
            state.grant(grant);
        }
        Ok(ticket)
    }
}

fn invalid(message: &'static str) -> Error {
    Error::new(Code::InvalidArgument, message)
}

fn answered() -> Error {
    Error::new(Code::InteractionAlreadyAnswered, "interaction request has already been answered")
}

fn not_offered(message: &'static str) -> Error {
    Error::new(Code::InteractionOptionNotOffered, message)
}

fn too_large(message: &'static str) -> Error {
    Error::new(Code::InteractionTextTooLarge, message)
}

/// The outcome is offered, the option exists and nothing is larger than it may be.
fn check_limits(ticket: &Ticket, decision: &Decision) -> Result<(), Error> {
    if !ticket.offered().contains(&decision.outcome) {
        return Err(not_offered("outcome not offered"));
    }
    let request = &ticket.request;
    let known = |options: &[Choice]| options.iter().any(|option| option.id == decision.option_id);
    if !decision.option_id.is_empty() && !known(&request.options) {
        return Err(not_offered("option not offered"));
    }
    if decision.outcome == Outcome::Denied && decision.text.len() > MAX_NOTE_BYTES {
        return Err(too_large("deny note exceeds size limit"));
    }
    if decision.text.len() > MAX_ANSWER_BYTES {
        return Err(too_large("answer text exceeds size limit"));
    }
    if decision.answers.len() > MAX_QUESTIONS {
        return Err(invalid("number of answers exceeds limit"));
    }
    for answer in &decision.answers {
        if answer.text.len() > MAX_ANSWER_BYTES {
            return Err(too_large("question answer text exceeds size limit"));
        }
        if answer.option_ids.len() > MAX_OPTIONS {
            return Err(invalid("number of selected options exceeds limit"));
        }
    }
    Ok(())
}

/// Fills the resolution with what this kind of request takes from an answer, and refuses the
/// rest. The messages are the Go host's.
fn apply(spec: &Spec, decision: Decision, resolution: &mut Resolution) -> Result<(), Error> {
    let Decision { outcome, option_id, text, answers, answered_by, .. } = decision;
    resolution.answered_by = answered_by;
    if spec.relayed {
        return match outcome {
            Outcome::Answered if spec.kind == Kind::Confirm => {
                if option_id.is_empty() {
                    return Err(invalid("relayed approval must choose one of the vendor options"));
                }
                resolution.selected_option = offered_option(spec, option_id)?;
                refuse(!answers.is_empty(), "relayed decision must not carry question answers")?;
                resolution.text = text;
                Ok(())
            }
            Outcome::Answered => answer_questions(spec, &option_id, &text, answers, resolution),
            Outcome::Denied => {
                refuse(!option_id.is_empty(), "relayed denial must not specify an option ID")?;
                refuse(!answers.is_empty(), "relayed decision must not carry question answers")?;
                bounded(&text, MAX_NOTE_BYTES, "deny note")?;
                resolution.text = text;
                Ok(())
            }
            _ => Err(not_offered("outcome not offered")),
        };
    }
    match spec.kind {
        Kind::Confirm => {
            refuse(!option_id.is_empty(), "confirm decision must not specify an option ID")?;
            refuse(!answers.is_empty(), "confirm decision must not carry question answers")?;
            if outcome == Outcome::Denied {
                bounded(&text, MAX_NOTE_BYTES, "deny note")?;
                resolution.text = text;
            }
        }
        Kind::Select => {
            refuse(!text.is_empty(), "select decision carries no text")?;
            refuse(!answers.is_empty(), "select decision must not carry question answers")?;
            if outcome == Outcome::AllowedOnce {
                resolution.selected_option = offered_option(spec, option_id)?;
            } else {
                refuse(!option_id.is_empty(), "denied selection must not specify an option ID")?;
            }
        }
        Kind::Question => {
            if outcome == Outcome::Answered {
                return answer_questions(spec, &option_id, &text, answers, resolution);
            }
            refuse(!option_id.is_empty(), "question decision must not specify a top-level option ID")?;
            refuse(!text.is_empty(), "question decision carries text only inside answers")?;
            refuse(!answers.is_empty(), "cancelled question decision carries no answers")?;
        }
        Kind::Action => {
            refuse(!text.is_empty(), "action decision carries no text")?;
            refuse(!answers.is_empty(), "action decision must not carry question answers")?;
        }
    }
    Ok(())
}

fn refuse(when: bool, message: &'static str) -> Result<(), Error> {
    if when {
        Err(invalid(message))
    } else {
        Ok(())
    }
}

fn answer_questions(spec: &Spec, option_id: &str, text: &str, answers: Vec<Answer>, resolution: &mut Resolution) -> Result<(), Error> {
    refuse(!option_id.is_empty(), "question decision must not specify a top-level option ID")?;
    refuse(!text.is_empty(), "question decision carries text only inside answers")?;
    check_answers(&spec.questions, &answers)?;
    resolution.answers = answers;
    Ok(())
}

fn offered_option(spec: &Spec, option_id: String) -> Result<String, Error> {
    if spec.options.iter().any(|option| option.id == option_id) {
        Ok(option_id)
    } else {
        Err(not_offered("option not offered"))
    }
}

/// Every question is answered once, with something, and only with what it offers.
fn check_answers(questions: &[Question], answers: &[Answer]) -> Result<(), Error> {
    refuse(answers.len() != questions.len(), "question decision must answer every question exactly once")?;
    let mut seen = HashSet::new();
    for answer in answers {
        let question = questions
            .iter()
            .find(|question| question.id == answer.question_id)
            .ok_or_else(|| invalid("answer references an unknown question"))?;
        refuse(!seen.insert(&question.id), "question answered more than once")?;
        check_answer(question, answer)?;
    }
    Ok(())
}

fn check_answer(question: &Question, answer: &Answer) -> Result<(), Error> {
    let secret = answer.secret_value.as_ref().map_or(0, |value| value.reveal().len());
    refuse(!question.secret && secret > 0, "non-secret question cannot carry a secret value")?;
    if question.secret {
        refuse(!answer.text.is_empty(), "secret question answer must not use plain text")?;
        if secret > MAX_SECRET_ANSWER_BYTES {
            return Err(Error::new(Code::SecretsValueTooLarge, "secret answer exceeds the 64 KiB limit"));
        }
    }
    bounded(&answer.text, MAX_ANSWER_BYTES, "answer text")?;
    refuse(answer.option_ids.len() > 1 && !question.multi_select, "question without multiple selection accepts at most one option")?;
    let mut chosen = HashSet::new();
    for id in &answer.option_ids {
        if !question.options.iter().any(|option| option.id == *id) || !chosen.insert(id) {
            return Err(not_offered("option not offered"));
        }
    }
    refuse(answer.option_ids.is_empty() && answer.text.is_empty() && secret == 0, "answer requires an option, text, or secret value")
}
