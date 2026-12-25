//! Drives the secret store for the Go tests that run both hosts on one data directory
//! (`cmd/fugue/contract_rust_secrets_test.go`). Not part of the host.
//!
//! `secretstore_probe <data_dir>` runs one command per line of stdin until it closes, and prints
//! `ok` after each: `unlock <password>`; `put <name> <value>` prints `id <id> <sequence>`;
//! `secrets` prints `secret <name> <value>` per user secret, then `known <n>`; `changes` prints
//! `change <sequence> <kind> <name>`. The values are a test's and travel only over its pipes.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::clock::SystemClock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_platform::redact::Secret;
use fugue_secretstore::{Owner, Scope, SecretStore};
use fugue_storage::Store;
use fugue_vault::{SqlKeyringStore, Vault};

const CLOSE_DEADLINE: Duration = Duration::from_secs(10);

async fn command(line: &str, vault: &Vault, secrets: &SecretStore, out: &mut impl Write) -> Result<(), Error> {
    let io = |err: std::io::Error| Error::wrap(Code::Internal, "probe stdio", err);
    let value = |text: &str| Secret::new(text.as_bytes().to_vec());
    let mut words = line.splitn(3, ' ');
    match (words.next(), words.next(), words.next()) {
        (Some("unlock"), Some(password), None) => vault.unlock(value(password)).await?,
        (Some("put"), Some(name), Some(text)) => {
            let (meta, sequence) = secrets.put(Scope::global(), name, "from rust", value(text)).await?;
            writeln!(out, "id {} {sequence}", meta.secret_id).map_err(io)?;
        }
        (Some("secrets"), None, None) => {
            for meta in secrets.list(None).await? {
                let opened = secrets.open(Owner::User, &meta.secret_id).await?;
                writeln!(out, "secret {} {}", meta.name, String::from_utf8_lossy(opened.reveal())).map_err(io)?;
            }
            writeln!(out, "known {}", secrets.known_values().await?.values.len()).map_err(io)?;
        }
        (Some("changes"), None, None) => {
            let changes = secrets.changes_since(0).await;
            let changes = changes.map_err(|_| Error::new(Code::Internal, "read the changes"))?;
            for change in changes {
                writeln!(out, "change {} {} {}", change.sequence, change.kind, change.name).map_err(io)?;
            }
        }
        _ => return Err(Error::new(Code::InvalidArgument, "unknown probe command")),
    }
    writeln!(out, "ok").map_err(io)
}

async fn run(data_dir: PathBuf) -> Result<(), Error> {
    let clock = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7::new(clock.clone(), Arc::new(OsRandom)));
    let store = Arc::new(Store::open(&data_dir, &SystemClock, ids.as_ref())?);
    let vault = Vault::new(SqlKeyringStore::new(Arc::clone(&store)), ids.as_ref(), Arc::new(OsRandom), clock.clone())?;
    let secrets = SecretStore::new(Arc::clone(&store), vault.clone(), clock, ids);
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|err| Error::wrap(Code::Internal, "probe stdio", err))?;
        command(&line, &vault, &secrets, &mut out).await?;
    }
    vault.shutdown(CLOSE_DEADLINE).await?;
    store.close(CLOSE_DEADLINE).await
}

fn main() -> ExitCode {
    fugue_platform::panics::install();
    let Some(data_dir) = std::env::args_os().nth(1) else { return ExitCode::from(2) };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build();
    let outcome = match runtime {
        Ok(runtime) => runtime.block_on(run(PathBuf::from(data_dir))),
        Err(err) => Err(Error::wrap(Code::Internal, "start the runtime", err)),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let _ = writeln!(std::io::stderr(), "secretstore_probe: {err}");
            ExitCode::FAILURE
        }
    }
}
