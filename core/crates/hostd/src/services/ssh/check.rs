//! `Test` and `TrustHostKey` (`probe.go`, `trust.go`).

use std::sync::{Arc, PoisonError};
use std::time::UNIX_EPOCH;

use fugue_platform::errcode::{Code, Error};
use fugue_storage::db_error;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::client::{Report, StepEvent};
use super::connect::{Attempt, Kept};
use super::model::{invalid, Config};
use super::store;
use super::SshConfigs;

/// The most fingerprints a configuration trusts.
const MAX_TRUSTED: usize = 64;
/// Room for every event of one test: two hops and a retry make fewer.
const EVENTS: usize = 64;

/// One message of a test.
#[derive(Debug)]
pub(crate) enum Progress {
    Step(StepEvent),
    /// The last message.
    Done {
        ok: bool,
        failed: Option<StepEvent>,
        warnings: Vec<&'static str>,
    },
}

pub(crate) type Tested = mpsc::Receiver<Result<Progress, Error>>;

/// `SHA256:` and the 43 unpadded base64 characters of an OpenSSH fingerprint.
fn valid_fingerprint(fingerprint: &str) -> bool {
    let base64 = |b: u8| b.is_ascii_alphanumeric() || b == b'+' || b == b'/';
    fingerprint.strip_prefix("SHA256:").is_some_and(|rest| rest.len() == 43 && rest.bytes().all(base64))
}

impl SshConfigs {
    /// What a lock cancels.
    fn until_lock(&self) -> CancellationToken {
        self.locked.lock().unwrap_or_else(PoisonError::into_inner).child_token()
    }

    /// Connects the way a forward does, reports each step as it runs, opens one `session` channel
    /// and closes everything (ssh.mdx §8). A failed step is a result; an error means that the
    /// configuration or its secret could not be read. A caller that leaves ends the test, and so
    /// does a vault lock, a delete or a change of what it connects with.
    pub(crate) async fn test(self: &Arc<Self>, id: String, workspace_id: String) -> Result<Tested, Error> {
        // Taken before the check, so that a lock after it is not missed.
        let locked = self.until_lock();
        self.unlocked()?;
        // Begun before the row is read, so that a change after the read is not missed.
        let Some(run) = self.tests.begin(&id) else {
            return Err(Error::new(Code::Unavailable, "too many ssh tests are running; wait for one to end"));
        };
        self.load(id.clone(), workspace_id).await?;
        let (events, received) = mpsc::channel(EVENTS);
        let sink = events.clone();
        let sink = move |event| {
            // A caller that does not read loses events, never the host its memory.
            let _ = sink.try_send(Ok(Progress::Step(event)));
        };
        let report = Arc::new(Report::new(Some(Box::new(sink)), Arc::clone(&self.logger)));
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let kept = Kept::default();
            let attempt = async {
                let client = this.attempt(id, &kept, |jump| run.through(jump), &report).await?;
                client.probe(&report).await?;
                Ok::<_, Attempt>(())
            };
            let outcome = tokio::select! {
                () = locked.cancelled() => None,
                () = run.stopped() => None,
                () = events.closed() => return,
                outcome = attempt => Some(outcome),
            };
            let done = |ok: bool| {
                let failed = if ok { None } else { report.failed() };
                Ok(Progress::Done { ok, failed, warnings: report.warnings() })
            };
            let last = match outcome {
                None => {
                    report.cancel();
                    done(false)
                }
                Some(Ok(())) => done(true),
                Some(Err(Attempt::Step(_))) => done(false),
                Some(Err(Attempt::Other(error))) => Err(error),
            };
            // A caller that stops reading keeps no place among the running tests.
            drop(run);
            let _ = events.send(last).await;
        });
        Ok(received)
    }

    /// Records `fingerprint` as trusted for the configuration. It writes neither `known_hosts`
    /// nor the SSH config (SSH-05). It is the only way past an unknown or changed host key, and
    /// it trusts that one key.
    pub(crate) async fn trust_host_key(self: &Arc<Self>, id: String, workspace_id: String, fingerprint: String) -> Result<Config, Error> {
        if !valid_fingerprint(&fingerprint) {
            return Err(invalid("fingerprint must be a SHA256 host key fingerprint"));
        }
        let epoch = self.unlocked()?;
        let this = Arc::clone(self);
        super::finish(async move {
            let _one = this.writes.lock().await;
            let now = this.clock.now().duration_since(UNIX_EPOCH).unwrap_or_default();
            let vault = this.vault.clone();
            let (config, body) = this
                .store
                .call(move |conn| {
                    let tx = conn.transaction().map_err(|e| db_error("begin trust ssh host key", e))?;
                    let (mut config, mut body) = store::load_visible(&tx, &id, &workspace_id)?.open(&vault)?;
                    if !body.trusted_host_keys.contains(&fingerprint) {
                        if body.trusted_host_keys.len() >= MAX_TRUSTED {
                            return Err(invalid("the configuration already trusts the maximum number of host keys"));
                        }
                        body.trusted_host_keys.push(fingerprint);
                        config.updated_at = now;
                        store::update(&tx, &vault, &config, &body)?;
                    }
                    vault.with_unlocked(&epoch, || tx.commit().map_err(|e| db_error("commit trust ssh host key", e)))?;
                    config.trusted_host_keys.clone_from(&body.trusted_host_keys);
                    Ok::<_, Error>((config, body))
                })
                .await?;
            let config = this.with_secret(config, &body);
            // Here, and not by the caller, who may have gone.
            this.publish("host_key_trusted", &config.id, &config.scope.workspace_id);
            Ok(config)
        })
        .await
    }
}
