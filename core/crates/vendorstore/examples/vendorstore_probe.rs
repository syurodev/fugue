//! Drives the vendor store for the Go tests that run both hosts on one data directory
//! (`cmd/fugue/contract_rust_vendorstore_test.go`). Not part of the host.
//!
//! `vendorstore_probe <data_dir> <unix_nanos> <password>` unlocks the stored keyring with a clock
//! fixed at that time, prints `generation <n>`, then runs one command per line of stdin until it
//! closes: `apply <operation json>` prints `result <code> <sequence>`, `view` prints one line of
//! JSON with everything the reads return, `tables` prints every vendor row. The data is that of a
//! test.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use base64::prelude::{Engine, BASE64_STANDARD};
use fugue_platform::clock::FakeClock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_platform::redact::Secret;
use fugue_storage::Store;
use fugue_vault::{SqlKeyringStore, Vault};
use fugue_vendorstore::{Config, VendorStore};

#[path = "vendorstore_probe/input.rs"]
mod input;
#[path = "vendorstore_probe/tables.rs"]
mod tables;
#[path = "vendorstore_probe/view.rs"]
mod view;

const CLOSE_DEADLINE: Duration = Duration::from_secs(10);

pub(crate) fn internal(what: &'static str) -> impl Fn(serde_json::Error) -> Error {
    move |err| Error::wrap(Code::Internal, what, err.to_string())
}

pub(crate) fn decode(text: &str) -> Result<Secret<Vec<u8>>, Error> {
    BASE64_STANDARD.decode(text).map(Secret::new).map_err(|_| Error::new(Code::InvalidArgument, "not base64"))
}

async fn run(data_dir: PathBuf, nanos: u64, password: String) -> Result<(), Error> {
    let io = |err: std::io::Error| Error::wrap(Code::Internal, "probe stdio", err);
    let clock = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_nanos(nanos)));
    let ids = UuidV7::new(clock.clone(), Arc::new(OsRandom));
    let store = Arc::new(Store::open(&data_dir, clock.as_ref(), &ids)?);
    let vault = Vault::new(SqlKeyringStore::new(Arc::clone(&store)), &ids, Arc::new(OsRandom), clock.clone())?;
    vault.unlock(Secret::new(password.into_bytes())).await?;
    let vendor = VendorStore::new(Arc::clone(&store), vault.clone(), clock, Arc::new(OsRandom), Config::default())?;
    let mut out = std::io::stdout();
    writeln!(out, "generation {}", store.incarnation().lock_generation).map_err(io)?;
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(io)?;
        match line.split_once(' ').unwrap_or((&line, "")) {
            ("apply", operation) => {
                let operation = serde_json::from_str(operation).map_err(internal("read the operation"))?;
                let (code, sequence) = match input::apply(&vendor, operation).await {
                    Ok(sequence) => ("ok", sequence),
                    Err(err) => (err.code().as_str(), 0),
                };
                writeln!(out, "result {code} {sequence}").map_err(io)?;
            }
            ("tables", _) => {
                for row in tables::dump(&store).await? {
                    writeln!(out, "{row}").map_err(io)?;
                }
            }
            ("view", _) => writeln!(out, "{}", view::view(&vendor).await?).map_err(io)?,
            _ => return Err(Error::new(Code::InvalidArgument, "unknown probe command")),
        }
        writeln!(out, "ok").map_err(io)?;
    }
    vendor.close(CLOSE_DEADLINE).await?;
    vault.shutdown(CLOSE_DEADLINE).await?;
    store.close(CLOSE_DEADLINE).await
}

fn main() -> ExitCode {
    fugue_platform::panics::install();
    let mut args = std::env::args().skip(1);
    let (Some(data_dir), Some(Ok(nanos)), Some(password)) = (args.next(), args.next().map(|a| a.parse()), args.next()) else {
        return ExitCode::from(2);
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build();
    let outcome = match runtime {
        Ok(runtime) => runtime.block_on(run(PathBuf::from(data_dir), nanos, password)),
        Err(err) => Err(Error::wrap(Code::Internal, "start the runtime", err)),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let _ = writeln!(std::io::stderr(), "vendorstore_probe: {err}");
            ExitCode::FAILURE
        }
    }
}
