//! Drives the vault over the database for the Go tests that run both hosts on one data directory
//! (`cmd/fugue/contract_rust_vault_test.go`). Not part of the host.
//!
//! `vault_probe <data_dir>` prints `generation <n>`, then runs one command per line of stdin until
//! it closes: `setup <password>` prints `recovery <key>`, `unlock <password>` and `recover <key>`
//! print `unlocked`. The secrets are those of a test and travel only over its pipes.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::clock::SystemClock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_platform::redact::Secret;
use fugue_storage::Store;
use fugue_vault::{SqlKeyringStore, State, Vault};

const CLOSE_DEADLINE: Duration = Duration::from_secs(10);

async fn run(data_dir: PathBuf) -> Result<(), Error> {
    let io = |err: std::io::Error| Error::wrap(Code::Internal, "probe stdio", err);
    let clock = Arc::new(SystemClock);
    let ids = UuidV7::new(clock.clone(), Arc::new(OsRandom));
    let store = Arc::new(Store::open(&data_dir, &SystemClock, &ids)?);
    let vault = Vault::new(SqlKeyringStore::new(Arc::clone(&store)), &ids, Arc::new(OsRandom), clock)?;
    let mut out = std::io::stdout();
    writeln!(out, "generation {}", store.incarnation().lock_generation).map_err(io)?;
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(io)?;
        let Some((command, argument)) = line.split_once(' ') else {
            return Err(Error::new(Code::InvalidArgument, "unknown probe command"));
        };
        let secret = Secret::new(argument.as_bytes().to_vec());
        match command {
            "setup" => {
                let key = vault.setup(secret).await?;
                writeln!(out, "recovery {}", key.reveal()).map_err(io)?;
            }
            "unlock" => vault.unlock(secret).await?,
            "recover" => vault.unlock_with_recovery(secret).await?,
            _ => return Err(Error::new(Code::InvalidArgument, "unknown probe command")),
        }
        if vault.snapshot().state == State::Unlocked {
            writeln!(out, "unlocked").map_err(io)?;
        }
        vault.lock();
        writeln!(out, "ok").map_err(io)?;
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
            let _ = writeln!(std::io::stderr(), "vault_probe: {err}");
            ExitCode::FAILURE
        }
    }
}
