//! Drives the accounts book for the Go test that runs both hosts on one data directory
//! (`cmd/fugue/contract_rust_secrets_test.go`). Not part of the host.
//!
//! `credentials_probe <data_dir>` runs one command per line of stdin until it closes, and prints
//! `ok` after each: `unlock <password>`; `add <label> <key>` and `add-chatgpt <label> <refresh>`
//! add an account; `accounts` prints `account <provider> <label> <secret> <windows>` for each;
//! `usage <label> <percent>` saves a reading. The secrets are a test's and travel only over its
//! pipes.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use fugue_credentials::{Book, ChatGptTokens, Kind, LimitWindow, Provider};
use fugue_platform::clock::SystemClock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_platform::redact::Secret;
use fugue_storage::Store;
use fugue_vault::{SqlKeyringStore, Vault};

const CLOSE_DEADLINE: Duration = Duration::from_secs(10);

async fn command(line: &str, vault: &Vault, book: &Arc<Book>, out: &mut impl Write) -> Result<(), Error> {
    let io = |err: std::io::Error| Error::wrap(Code::Internal, "probe stdio", err);
    let value = |text: &str| Secret::new(text.as_bytes().to_vec());
    let mut words = line.splitn(3, ' ');
    match (words.next(), words.next(), words.next()) {
        (Some("unlock"), Some(password), None) => vault.unlock(value(password)).await?,
        (Some("add"), Some(label), Some(key)) => {
            book.add_api_key(Provider::Anthropic, label, value(key)).await?;
        }
        (Some("add-chatgpt"), Some(label), Some(refresh)) => {
            let text = |held: &str| Secret::new(held.to_owned());
            let tokens = ChatGptTokens {
                client_id: "client".to_owned(),
                access: text("rust-access"),
                refresh: text(refresh),
                id: text("rust-id"),
                expires_at: UNIX_EPOCH + Duration::from_secs(1_800_000_000),
                scopes: vec!["openid".to_owned()],
            };
            book.add_chatgpt(label, &tokens).await?;
        }
        (Some("usage"), Some(label), Some(percent)) => {
            let used_percent = percent.parse().map_err(|_| Error::new(Code::InvalidArgument, "bad percent"))?;
            let held = book.list().await?.into_iter().find(|a| a.label == label);
            let held = held.ok_or_else(|| Error::new(Code::NotFound, "account not found"))?;
            book.save_usage(&held.id, vec![LimitWindow { label: "Weekly".to_owned(), used_percent, resets_at: 500 }]).await?;
        }
        (Some("accounts"), None, None) => {
            for held in book.list().await? {
                let secret = match held.kind {
                    Kind::ApiKey => String::from_utf8_lossy(book.api_key(&held.id).await?.reveal()).into_owned(),
                    Kind::ChatGpt => book.chatgpt_tokens(&held.id).await?.refresh.reveal().clone(),
                };
                let windows: Vec<String> = held.usage.iter().map(|w| format!("{}={}", w.label, w.used_percent)).collect();
                let provider = if held.provider == Provider::Anthropic { "anthropic" } else { "openai" };
                writeln!(out, "account {provider} {} {secret} {}", held.label, windows.join(",")).map_err(io)?;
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
    let book = Arc::new(Book::new(Arc::clone(&store), vault.clone(), clock, ids));
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|err| Error::wrap(Code::Internal, "probe stdio", err))?;
        command(&line, &vault, &book, &mut out).await?;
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
            let _ = writeln!(std::io::stderr(), "credentials_probe: {err}");
            ExitCode::FAILURE
        }
    }
}
