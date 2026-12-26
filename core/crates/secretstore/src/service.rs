//! `fugue.secrets.v1` behind its checks: who calls, replayed commands, and the `secrets` topic.

use std::future::Future;
use std::sync::Arc;
#[cfg(test)]
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use fugue_platform::clock::rfc3339_utc;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use serde::Serialize;
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;
use tokio_util::task::TaskTracker;

use crate::dedup::{Answer, Claimed, Dedup, Fingerprint};
use crate::name::Scope;
use crate::store::{value_size, ChangesError, Meta, SecretStore, MAX_VALUE_BYTES};

/// Writes that run at once; a further caller waits before its own starts.
pub(crate) const MAX_WRITES: usize = 32;
/// A command id longer than this is refused: the memory of them is bounded.
const MAX_COMMAND_ID_BYTES: usize = 128;

/// Who calls, from the connection's handshake and never from a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    /// The desktop app.
    App,
    /// Another local client: TUI, CLI or the app's background process.
    Local,
    /// Anything else, such as an attached vendor session.
    Session,
}

/// One `secrets` journal entry.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct Change {
    pub sequence: u64,
    /// `secret_put` or `secret_deleted`.
    pub kind: String,
    pub secret_id: String,
    pub scope: Scope,
    pub name: String,
}

/// The metadata of every user secret, at a journal position.
#[derive(Debug, Clone)]
#[allow(missing_docs)]
pub struct Snapshot {
    pub secrets: Vec<Meta>,
    pub sequence: u64,
}

impl Snapshot {
    /// The state of a `secrets` topic snapshot.
    pub fn payload(&self) -> Result<Vec<u8>, Error> {
        #[derive(Serialize)]
        struct Row<'a> {
            secret_id: &'a str,
            scope_kind: &'a str,
            #[serde(skip_serializing_if = "str::is_empty")]
            scope_id: &'a str,
            name: &'a str,
            #[serde(skip_serializing_if = "str::is_empty")]
            description: &'a str,
            created_at: String,
            updated_at: String,
        }
        #[derive(Serialize)]
        struct Wire<'a> {
            secrets: Vec<Row<'a>>,
        }
        let secrets = self
            .secrets
            .iter()
            .map(|m| Row {
                secret_id: &m.secret_id,
                scope_kind: &m.scope.kind,
                scope_id: &m.scope.id,
                name: &m.name,
                description: &m.description,
                created_at: rfc3339_utc(m.created_at),
                updated_at: rfc3339_utc(m.updated_at),
            })
            .collect();
        go_json(&Wire { secrets })
    }
}

/// The payload of one `secrets` event.
pub fn event_payload(secret_id: &str, scope: &Scope, name: &str) -> Result<Vec<u8>, Error> {
    #[derive(Serialize)]
    struct Wire<'a> {
        secret_id: &'a str,
        scope_kind: &'a str,
        #[serde(skip_serializing_if = "str::is_empty")]
        scope_id: &'a str,
        name: &'a str,
    }
    go_json(&Wire { secret_id, scope_kind: &scope.kind, scope_id: &scope.id, name })
}

/// JSON with the characters Go's encoder escapes and serde's does not.
fn go_json(value: &impl Serialize) -> Result<Vec<u8>, Error> {
    let text = serde_json::to_string(value).map_err(|e| Error::wrap(Code::Internal, "marshal a secret event", e))?;
    // Outside strings the output is ASCII punctuation, so every one of these is inside one.
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            _ => out.push(c),
        }
    }
    Ok(out.into_bytes())
}

/// A put of one secret.
pub struct PutSecret {
    pub command_id: String,
    pub scope: Scope,
    pub name: String,
    pub description: String,
    pub value: Secret<Vec<u8>>,
}

type Publish = Box<dyn Fn(u64, &'static str, Vec<u8>) + Send + Sync>;
type Mutated = Box<dyn Fn() -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// The service of the secret store.
pub struct SecretService {
    store: SecretStore,
    publish: Publish,
    mutated: Mutated,
    dedup: Dedup,
    /// The writes under way. Each runs on its own, so that it outlives its caller.
    writes: TaskTracker,
    slots: Arc<Semaphore>,
    /// Runs between the last check and the start of a write.
    #[cfg(test)]
    pub(crate) starting: Mutex<Option<Hook>>,
}

#[cfg(test)]
type Hook = Box<dyn Fn(&SecretService) + Send + Sync>;

fn require_app(caller: Caller) -> Result<(), Error> {
    if caller != Caller::App {
        return Err(Error::new(Code::PermissionDenied, "only the app client may access the secret store"));
    }
    Ok(())
}

/// What the `secrets` topic shows is for the clients of this machine, not for a vendor session.
fn require_client(caller: Caller) -> Result<(), Error> {
    if caller == Caller::Session {
        return Err(Error::new(Code::PermissionDenied, "a session may not read the secret store"));
    }
    Ok(())
}

fn require_command(command_id: &str) -> Result<(), Error> {
    if command_id.is_empty() {
        return Err(Error::new(Code::InvalidArgument, "command_id is required"));
    }
    if command_id.len() > MAX_COMMAND_ID_BYTES {
        return Err(Error::new(Code::InvalidArgument, "command_id is too long"));
    }
    Ok(())
}

fn wrap(message: &'static str) -> impl Fn(Error) -> Error {
    move |e| Error::wrap(e.code(), message, e)
}

impl SecretService {
    /// `publish` receives each committed change of the `secrets` topic; `mutated` runs before it
    /// and the answer, so a new value is masked before anything can show it.
    pub fn new<M>(
        store: SecretStore,
        publish: impl Fn(u64, &'static str, Vec<u8>) + Send + Sync + 'static,
        mutated: impl Fn() -> M + Send + Sync + 'static,
    ) -> Self
    where
        M: Future<Output = ()> + Send + 'static,
    {
        Self {
            store,
            publish: Box::new(publish),
            mutated: Box::new(move || Box::pin(mutated())),
            dedup: Dedup::default(),
            writes: TaskTracker::new(),
            slots: Arc::new(Semaphore::new(MAX_WRITES)),
            #[cfg(test)]
            starting: Mutex::default(),
        }
    }

    /// Refuses further writes and waits up to `deadline` for those under way.
    pub async fn close(&self, deadline: Duration) -> Result<(), Error> {
        self.slots.close();
        self.writes.close();
        let waited = tokio::time::timeout(deadline, self.writes.wait()).await;
        waited.map_err(|_| Error::new(Code::DeadlineExceeded, "secret writes did not end in time"))
    }

    #[cfg(test)]
    pub(crate) fn writing(&self) -> usize {
        self.writes.len()
    }

    /// Starts `work` as a task of its own, once one of the slots is free.
    async fn start<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, Error>> + Send + 'static,
    ) -> Result<JoinHandle<Result<T, Error>>, Error> {
        let closed = || Error::new(Code::Canceled, "the secret service is closed");
        let slot = Arc::clone(&self.slots).acquire_owned().await.map_err(|_| closed())?;
        // Counted before the last check, so that a `close` from here on waits for the task.
        let _starting = self.writes.token();
        if self.slots.is_closed() {
            return Err(closed());
        }
        #[cfg(test)]
        if let Some(hook) = self.starting.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            hook(self);
        }
        Ok(self.writes.spawn(async move {
            let _slot = slot;
            work.await
        }))
    }

    /// Runs `write` once per command id, on a task of its own: a caller that goes away leaves no
    /// committed secret unmasked or unannounced. A repeat waits for the first and gets its
    /// answer, which is given only once the value is masked.
    async fn once<W>(
        self: &Arc<Self>,
        command_id: &str,
        print: Fingerprint,
        what: &'static str,
        write: impl FnOnce(Arc<Self>) -> W,
    ) -> Result<Answer, Error>
    where
        W: Future<Output = Result<(Answer, u64, &'static str, Meta), Error>> + Send + 'static,
    {
        let claim = loop {
            match self.dedup.claim(command_id, print)? {
                Claimed::Answered(answer) => return Ok(answer),
                Claimed::Running(first) => {
                    if let Some(answer) = first.answer().await {
                        return answer;
                    }
                }
                Claimed::Ours(claim) => break claim,
            }
        };
        let (this, write) = (Arc::clone(self), write(Arc::clone(self)));
        let work = self.start(async move {
            let written = match write.await {
                Ok((answer, sequence, kind, meta)) => {
                    (this.mutated)().await;
                    this.announce(sequence, kind, &meta);
                    Ok(answer)
                }
                Err(error) => Err(wrap(what)(error)),
            };
            claim.settle(&written);
            written
        });
        work.await?.await.map_err(|e| Error::wrap(Code::Internal, what, e))?
    }

    /// Metadata of the user secrets; works while locked.
    pub async fn list(&self, caller: Caller, scope: Option<Scope>) -> Result<Vec<Meta>, Error> {
        require_app(caller)?;
        self.store.list(scope).await.map_err(wrap("list secrets"))
    }

    /// The `secrets` topic snapshot.
    pub async fn snapshot(&self, caller: Caller) -> Result<Snapshot, Error> {
        require_client(caller)?;
        self.store.snapshot().await.map_err(wrap("read secret snapshot"))
    }

    /// The `secrets` topic catch-up.
    pub async fn changes_since(&self, caller: Caller, after: u64) -> Result<Vec<Change>, ChangesError> {
        require_client(caller).map_err(ChangesError::Failed)?;
        self.store.changes_since(after).await
    }

    /// Creates or updates a secret.
    pub async fn put(self: &Arc<Self>, caller: Caller, put: PutSecret) -> Result<Meta, Error> {
        require_app(caller)?;
        require_command(&put.command_id)?;
        let PutSecret { command_id, scope, name, description, value } = put;
        // Before the value is hashed or takes a write slot.
        if value.reveal().len() > MAX_VALUE_BYTES {
            return Err(value_size());
        }
        let print = self.dedup.fingerprint(&[
            b"put",
            scope.kind.as_bytes(),
            scope.id.as_bytes(),
            name.as_bytes(),
            description.as_bytes(),
            value.reveal(),
        ]);
        let answer = self.once(&command_id, print, "put secret", |this| async move {
            let (meta, sequence) = this.store.put(scope, &name, &description, value).await?;
            Ok((Answer::Put(meta.clone()), sequence, "secret_put", meta))
        });
        match answer.await? {
            Answer::Put(meta) => Ok(meta),
            // Unreachable: the fingerprint tells a put from a delete.
            Answer::Deleted => Err(Error::new(Code::Internal, "put secret")),
        }
    }

    /// Deletes a secret by id.
    pub async fn delete(self: &Arc<Self>, caller: Caller, command_id: String, secret_id: String) -> Result<bool, Error> {
        require_app(caller)?;
        require_command(&command_id)?;
        let print = self.dedup.fingerprint(&[b"delete", secret_id.as_bytes()]);
        self.once(&command_id, print, "delete secret", |this| async move {
            let (meta, sequence) = this.store.delete(&secret_id).await?;
            Ok((Answer::Deleted, sequence, "secret_deleted", meta))
        })
        .await?;
        Ok(true)
    }

    fn announce(&self, sequence: u64, kind: &'static str, meta: &Meta) {
        // Serialising four strings does not fail; a subscriber would catch up from the journal.
        if let Ok(payload) = event_payload(&meta.secret_id, &meta.scope, &meta.name) {
            (self.publish)(sequence, kind, payload);
        }
    }
}
