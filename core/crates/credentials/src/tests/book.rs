use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_platform::clock::{FakeClock, SystemClock};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{OsRandom, Sequence};
use fugue_platform::redact::Secret;
use fugue_storage::{db_error, Store};
use fugue_vault::{SqlKeyringStore, Vault};

use crate::{Account, Book, ChatGptTokens, Kind, LimitWindow, Provider};

/// The minimum-cost keyring of the Go host's tests; its password is `master-pw`.
const KEYRING: &str = include_str!("../../../../../internal/vault/testdata/keyring-cheap.json");

static DIRS: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    dir: PathBuf,
    store: Arc<Store>,
    vault: Vault,
    book: Arc<Book>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn secret(text: &str) -> Secret<Vec<u8>> {
    Secret::new(text.as_bytes().to_vec())
}

async fn fixture() -> Fixture {
    let n = DIRS.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("fugue-credentials-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let store = Arc::new(Store::open(&dir, &SystemClock, &Sequence::new("host")).unwrap());
    store
        .call(|conn| {
            conn.execute("INSERT INTO vault_meta (id, data) VALUES ('keyring', ?)", [KEYRING.as_bytes()])
                .map_err(|err| db_error("seed the keyring", err))
        })
        .await
        .unwrap();
    let clock = Arc::new(FakeClock::new(at(1_793_613_600)));
    let vault = Vault::new(SqlKeyringStore::new(Arc::clone(&store)), &Sequence::new("vault"), Arc::new(OsRandom), clock.clone()).unwrap();
    vault.unlock(secret("master-pw")).await.unwrap();
    let book = Arc::new(Book::new(Arc::clone(&store), vault.clone(), clock, Arc::new(Sequence::new("acct"))));
    Fixture { dir, store, vault, book }
}

fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds)
}

fn code<T>(result: Result<T, Error>) -> Code {
    match result {
        Ok(_) => panic!("accepted"),
        Err(err) => err.code(),
    }
}

fn tokens(refresh: &str) -> ChatGptTokens {
    ChatGptTokens {
        client_id: "client".to_owned(),
        access: Secret::new("access-token".to_owned()),
        refresh: Secret::new(refresh.to_owned()),
        id: Secret::new("id-token".to_owned()),
        expires_at: at(1_800_000_000),
        scopes: vec!["openid".to_owned()],
    }
}

async fn add_key(f: &Fixture) -> Account {
    f.book.add_api_key(Provider::Anthropic, "  work  ", secret("sk-ant-0123456789")).await.unwrap()
}

#[tokio::test]
async fn a_key_is_sealed_and_opens_only_while_unlocked() {
    let f = fixture().await;
    let added = add_key(&f).await;
    assert_eq!((added.label.as_str(), added.signed_in), ("work", true));
    assert_eq!(f.book.get(&added.id).await.unwrap(), added);
    assert_eq!(f.book.list().await.unwrap(), vec![added.clone()]);
    assert_eq!(f.book.api_key(&added.id).await.unwrap().reveal(), b"sk-ant-0123456789");
    let sealed: Vec<u8> =
        f.store.call(|conn| Ok(conn.query_row("SELECT secret FROM credential_accounts", [], |r| r.get(0)).unwrap())).await.unwrap();
    assert!(!sealed.windows(6).any(|w| w == b"sk-ant"));
    assert_eq!(code(f.book.chatgpt_tokens(&added.id).await), Code::FailedPrecondition);
    f.vault.lock();
    assert_eq!(code(f.book.api_key(&added.id).await), Code::FailedPrecondition);
    assert_eq!(code(f.book.add_api_key(Provider::Anthropic, "l", secret("k")).await), Code::FailedPrecondition);
    assert_eq!(f.book.list().await.unwrap().len(), 1);
}

#[tokio::test]
async fn an_edited_row_does_not_open() {
    for statement in ["UPDATE credential_accounts SET provider = 'openai'", "UPDATE credential_accounts SET id = 'other'"] {
        let f = fixture().await;
        let added = add_key(&f).await;
        f.store.call(move |conn| conn.execute_batch(statement).map_err(|e| db_error("edit", e))).await.unwrap();
        let id = if statement.contains("SET id") { "other" } else { &added.id };
        assert!(f.book.api_key(id).await.is_err(), "{statement}");
    }
}

#[tokio::test]
async fn what_add_refuses() {
    let f = fixture().await;
    for (label, key) in [("", "k"), ("   ", "k"), ("l", "")] {
        assert_eq!(code(f.book.add_api_key(Provider::Anthropic, label, secret(key)).await), Code::InvalidArgument);
    }
    let long = "l".repeat(201);
    assert_eq!(code(f.book.add_api_key(Provider::OpenAi, &long, secret("k")).await), Code::InvalidArgument);
    assert_eq!(code(f.book.add_chatgpt("l", &tokens("")).await), Code::InvalidArgument);
    assert_eq!(code(f.book.get("none").await), Code::NotFound);
    assert_eq!(code(f.book.delete("none").await), Code::NotFound);
    assert_eq!(code(f.book.set_signed_in("none", true).await), Code::NotFound);
    assert_eq!(code(f.book.save_usage("none", Vec::new()).await), Code::NotFound);
    assert!(f.book.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn markers_only_move_later_and_usage_merges_by_label() {
    let f = fixture().await;
    let id = add_key(&f).await.id;
    for seconds in [200, 100] {
        f.book.mark_exhausted(&id, at(seconds)).await.unwrap();
        f.book.mark_cooldown(&id, at(seconds)).await.unwrap();
    }
    let window = |label: &str, used_percent, resets_at| LimitWindow { label: label.to_owned(), used_percent, resets_at };
    f.book.save_usage(&id, vec![window("5-hour", 40.0, 500), window("Weekly", 10.0, 0)]).await.unwrap();
    // A lower reading of the same window is stale; a new reset and a reading without one replace.
    f.book.save_usage(&id, vec![window("5-hour", 30.0, 500)]).await.unwrap();
    f.book.save_usage(&id, vec![window("Weekly", 5.0, 0), window("Opus", 1.0, 9)]).await.unwrap();
    let held = f.book.get(&id).await.unwrap();
    assert_eq!((held.exhausted_until, held.cooldown_until), (Some(at(200)), Some(at(200))));
    assert_eq!(held.usage, vec![window("5-hour", 40.0, 500), window("Weekly", 5.0, 0), window("Opus", 1.0, 9)]);
    assert!(held.observed_at.is_some());
    f.book.save_usage(&id, vec![window("5-hour", 50.0, 600)]).await.unwrap();
    assert_eq!(f.book.get(&id).await.unwrap().usage[0], window("5-hour", 50.0, 600));
    f.book.delete(&id).await.unwrap();
    assert!(f.book.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_refresh_stores_the_new_tokens_and_keeps_the_client_id() {
    let f = fixture().await;
    let added = f.book.add_chatgpt("plan", &tokens("first")).await.unwrap();
    assert_eq!(added.kind, Kind::ChatGpt);
    f.book.set_signed_in(&added.id, false).await.unwrap();
    let kept = f.book.refresh_chatgpt(&added.id, |_| async { Ok(None) }).await.unwrap();
    assert_eq!(kept.refresh.reveal(), "first");
    assert!(!f.book.get(&added.id).await.unwrap().signed_in);

    let moved =
        f.book.refresh_chatgpt(&added.id, |current| async move { Ok(Some(ChatGptTokens { client_id: "other".to_owned(), ..current })) });
    assert_eq!(code(moved.await), Code::InvalidArgument);
    let failed = f.book.refresh_chatgpt(&added.id, |_| async { Err(Error::new(Code::Unavailable, "no")) });
    assert_eq!(code(failed.await), Code::Unavailable);

    f.book.refresh_chatgpt(&added.id, |_| async { Ok(Some(tokens("second"))) }).await.unwrap();
    let held = f.book.chatgpt_tokens(&added.id).await.unwrap();
    assert_eq!((held.refresh.reveal().as_str(), held.scopes.len(), held.expires_at), ("second", 1, at(1_800_000_000)));
    assert!(f.book.get(&added.id).await.unwrap().signed_in);
    assert!(!format!("{held:?}").contains("second"));
}

#[tokio::test]
async fn a_caller_that_goes_away_does_not_lose_rotated_tokens() {
    let f = fixture().await;
    let id = f.book.add_chatgpt("plan", &tokens("first")).await.unwrap().id;
    let (entered, inside) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let (book, account) = (Arc::clone(&f.book), id.clone());
    let caller = tokio::spawn(async move {
        book.refresh_chatgpt(&account, |_| async move {
            let _ = entered.send(());
            let _ = released.await;
            Ok(Some(tokens("rotated")))
        })
        .await
    });
    inside.await.unwrap();
    caller.abort();
    let _ = caller.await;
    release.send(()).unwrap();
    // Waits for the account's lock, which the first refresh holds until it has stored.
    let next = f.book.refresh_chatgpt(&id, |_| async { Ok(None) }).await.unwrap();
    assert_eq!(next.refresh.reveal(), "rotated");
}
