//! One answer of the user: who may give it is decided in `rpc`, what it may do by the owner. A
//! secret answer is opened or masked before the vendor can hear of it and saved through the secret
//! store; its value is never logged, published or recorded. The port of `interaction_answer.go`.

use std::sync::Arc;

use fugue_interaction::{Answer, Decision, Kind, Outcome, Ticket};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_secretstore::{validate_public_name, validate_scope, Caller, Owner as SecretOwner, PutSecret, Scope};
use sha2::{Digest, Sha256};

use super::Approvals;

/// The most bytes of the command id of a secret that is saved, as the secret store takes it.
const SAVE_COMMAND_BYTES: usize = 128;

/// The answer to one question, as the client sent it.
#[derive(Default)]
pub(crate) struct Given {
    pub(crate) question_id: String,
    pub(crate) option_ids: Vec<String>,
    pub(crate) text: String,
    pub(crate) secret_id: String,
    pub(crate) value: Option<Secret<Vec<u8>>>,
    pub(crate) save_name: String,
    pub(crate) save_kind: String,
    pub(crate) save_scope: String,
}

#[derive(Default)]
pub(crate) struct Reply {
    pub(crate) command_id: String,
    pub(crate) incarnation: String,
    pub(crate) request_id: String,
    pub(crate) outcome: String,
    pub(crate) option_id: String,
    pub(crate) text: String,
    pub(crate) answers: Vec<Given>,
    /// The connection that sent it, for the log.
    pub(crate) client: String,
}

/// A secret answer to be saved once the answer is taken.
struct Save {
    command_id: String,
    scope: Scope,
    name: String,
    value: Secret<Vec<u8>>,
}

fn part(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

impl Reply {
    /// A digest of everything the command asks for, so that its id never stands for two answers.
    fn meaning(&self, salt: &[u8; 32]) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(salt);
        for field in [&self.request_id, &self.outcome, &self.option_id, &self.text] {
            part(&mut hash, field.as_bytes());
        }
        for given in &self.answers {
            for field in [&given.question_id, &given.text, &given.secret_id, &given.save_name, &given.save_kind, &given.save_scope] {
                part(&mut hash, field.as_bytes());
            }
            hash.update((given.option_ids.len() as u64).to_le_bytes());
            for option in &given.option_ids {
                part(&mut hash, option.as_bytes());
            }
            part(&mut hash, given.value.as_ref().map_or(&[][..], |value| value.reveal()));
        }
        hash.finalize().into()
    }
}

fn invalid(message: &'static str) -> Error {
    Error::new(Code::InvalidArgument, message)
}

fn not_offered() -> Error {
    Error::new(Code::InteractionOptionNotOffered, "outcome not offered")
}

/// What may carry a secret value, and where it may be saved.
fn check_secret(ticket: &Ticket, outcome: Outcome, given: &Given) -> Result<(), Error> {
    if !given.save_name.is_empty() && given.value.is_none() {
        return Err(invalid("save_secret_name requires a direct secret_value"));
    }
    if !given.secret_id.is_empty() && given.value.is_some() {
        return Err(invalid("cannot specify both secret_id and secret_value"));
    }
    let request = &ticket.request;
    if outcome != Outcome::Answered || !request.relayed || request.kind != Kind::Question {
        return Err(invalid("secret answers are only valid for answered relayed questions"));
    }
    if !request.questions.iter().any(|question| question.id == given.question_id && question.secret) {
        return Err(invalid("secret answer targets a non-secret or unknown question"));
    }
    Ok(())
}

fn save_of(command_id: &str, given: &Given, value: &Secret<Vec<u8>>) -> Result<Save, Error> {
    let kind = if given.save_kind.is_empty() { "global".to_owned() } else { given.save_kind.clone() };
    let scope = Scope { kind, id: given.save_scope.clone() };
    validate_scope(&scope)?;
    validate_public_name(&given.save_name)?;
    let command_id = format!("{command_id}:save:{}", given.question_id);
    if command_id.len() > SAVE_COMMAND_BYTES {
        return Err(invalid("command_id is too long"));
    }
    Ok(Save { command_id, scope, name: given.save_name.clone(), value: value.clone() })
}

impl Approvals {
    /// Takes one answer, once per `command_id`.
    pub(crate) async fn answer(self: &Arc<Self>, reply: Reply) -> Result<(), Error> {
        if reply.command_id.is_empty() {
            return Err(invalid("command_id is required"));
        }
        if reply.request_id.is_empty() {
            return Err(invalid("interaction request ID is required"));
        }
        if reply.incarnation.is_empty() {
            return Err(invalid("incarnation is required"));
        }
        if reply.incarnation != self.owner.incarnation() {
            return Err(Error::new(Code::InteractionStaleIncarnation, "interaction request belongs to a previous incarnation"));
        }
        let id = Sha256::digest(reply.command_id.as_bytes()).into();
        let meaning = reply.meaning(self.answered.salt());
        let service = Arc::clone(self);
        self.answered.run(id, meaning, async move { service.take(reply).await }).await
    }

    async fn take(&self, reply: Reply) -> Result<(), Error> {
        let not_found = || Error::new(Code::InteractionNotFound, "interaction request not found");
        let ticket = self.owner.lookup(&reply.request_id).ok_or_else(not_found)?;
        if ticket.resolution.is_some() {
            return Err(Error::new(Code::InteractionAlreadyAnswered, "interaction request has already been answered"));
        }
        let outcome = Outcome::parse(&reply.outcome).filter(|outcome| ticket.offered().contains(outcome)).ok_or_else(not_offered)?;
        let (mut answers, mut saves) = (Vec::with_capacity(reply.answers.len()), Vec::new());
        for given in reply.answers {
            let secret_question = ticket.request.questions.iter().any(|q| q.id == given.question_id && q.secret);
            let carries = !given.secret_id.is_empty() || given.value.is_some() || !given.save_name.is_empty();
            if carries {
                check_secret(&ticket, outcome, &given)?;
                if !given.save_name.is_empty() {
                    self.values.require_unlocked()?;
                }
            }
            if let Some(value) = &given.value {
                // What is not text would reach the vendor changed.
                if std::str::from_utf8(value.reveal()).is_err() {
                    return Err(invalid("secret_value is not valid UTF-8"));
                }
                if !given.save_name.is_empty() {
                    saves.push(save_of(&reply.command_id, &given, value)?);
                }
            }
            // Before the answer is taken, so before the vendor can echo it. A value of the store
            // is masked already.
            if secret_question {
                if let Some(value) = &given.value {
                    self.mask_once(value.clone()).await?;
                }
                if !given.text.is_empty() {
                    self.mask_once(Secret::new(given.text.clone().into_bytes())).await?;
                }
            }
            let value =
                if given.secret_id.is_empty() { given.value } else { Some(self.values.open(SecretOwner::User, &given.secret_id).await?) };
            answers.push(Answer { question_id: given.question_id, option_ids: given.option_ids, text: given.text, secret_value: value });
        }
        self.owner.answer(Decision {
            incarnation: reply.incarnation,
            request_id: reply.request_id,
            outcome,
            option_id: reply.option_id,
            text: reply.text,
            answers,
            answered_by: reply.client,
        })?;
        // As the Go host: saved once the answer is taken. A failure is told, and the answer stands.
        for save in saves {
            let Save { command_id, scope, name, value } = save;
            let put = PutSecret { command_id, scope, name, description: String::new(), value };
            self.secrets.put(Caller::App, put).await?;
        }
        Ok(())
    }

    /// Building the detector takes a while: not on the runtime's thread.
    async fn mask_once(&self, value: Secret<Vec<u8>>) -> Result<(), Error> {
        let redactor = Arc::clone(&self.redactor);
        tokio::task::spawn_blocking(move || redactor.add_once(value))
            .await
            .map_err(|err| Error::wrap(Code::Internal, "mask a secret answer", err))
    }
}
