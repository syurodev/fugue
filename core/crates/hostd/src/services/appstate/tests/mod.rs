//! The service over a real store with a clock that does not move.

use std::path::PathBuf;
use std::time::Duration;

use fugue_platform::clock::{FakeClock, SystemClock};
use fugue_platform::ids::{OsRandom, UuidV7};

use super::*;

const WINDOW: &str = "0198f000-0000-7000-8000-000000000001";

struct Fixture {
    dir: PathBuf,
    hub: Arc<EventHub>,
    service: Arc<AppState>,
    clock: Arc<FakeClock>,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("fugue-hostd-appstate-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700).create(&dir).unwrap();
        let ids = UuidV7::new(Arc::new(SystemClock), Arc::new(OsRandom));
        let store = Arc::new(Store::open(&dir, &SystemClock, &ids).unwrap());
        let hub = EventHub::new("test".to_owned());
        let clock = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_millis(1_000_100)));
        let time: Arc<dyn Clock> = clock.clone();
        let service = AppState::open(store, Arc::clone(&hub), time).unwrap();
        Self { dir, hub, service, clock }
    }

    async fn put(&self, command: &str, window: &str, expected: u64, layout: &str) -> RpcResult<u64> {
        let request = PutWindowRequest {
            command_id: command.to_owned(),
            window_id: window.to_owned(),
            expected_revision: expected,
            layout: layout.as_bytes().to_vec(),
            ..Default::default()
        };
        self.service.put_window(request).await.map(|response| response.revision)
    }

    async fn snapshot(&self) -> (String, u64) {
        let mut subscription = self.hub.subscribe(TOPIC, None).await.unwrap();
        let (state, seq) = subscription.take_snapshot().unwrap();
        (String::from_utf8(state).unwrap(), seq)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[tokio::test]
async fn the_snapshot_is_the_bytes_go_writes() {
    let fx = Fixture::new("snapshot");
    assert!(fx.hub.is_app_only(TOPIC));
    assert_eq!(fx.snapshot().await, (r#"{"windows":[]}"#.to_owned(), 0));

    fx.put("c1", WINDOW, 0, "{ \"schema_version\": 1, \"title\": \"<a&b>\" }").await.unwrap();
    fx.clock.advance(Duration::from_millis(900));
    let preferences =
        PutPreferencesRequest { command_id: "c2".to_owned(), preferences: br#"{"schema_version":2}"#.to_vec(), ..Default::default() };
    fx.service.put_preferences(preferences).await.unwrap();

    let window = format!(
        r#"{{"window_id":"{WINDOW}","revision":1,"layout":{{"schema_version":1,"title":"\u003ca\u0026b\u003e"}},"updated_at":"1970-01-01T00:16:40.1Z"}}"#
    );
    let want = format!(r#"{{"windows":[{window}],"preferences":{{"revision":1,"preferences":{{"schema_version":2}}}}}}"#);
    assert_eq!(fx.snapshot().await, (want, 2));
}

#[tokio::test]
async fn a_revision_is_checked_and_a_command_runs_once() {
    let fx = Fixture::new("cas");
    let layout = r#"{"schema_version":1}"#;
    assert_eq!(fx.put("c1", WINDOW, 0, layout).await.unwrap(), 1);
    assert_eq!(fx.put("c1", WINDOW, 0, layout).await.unwrap(), 1);
    let reused = fx.put("c1", WINDOW, 1, layout).await.unwrap_err();
    assert_eq!(reused.message(), "command_id was already used for a different command");
    let stale = fx.put("c2", WINDOW, 0, layout).await.unwrap_err();
    assert_eq!(stale.message(), "store the window layout");
    assert_eq!(fx.put("c3", WINDOW, 1, layout).await.unwrap(), 2);
    assert_eq!(fx.snapshot().await.1, 2, "a replay and a refusal journal nothing");
}

#[tokio::test]
async fn sixteen_windows_are_the_most() {
    let fx = Fixture::new("cap");
    let id = |at: u32| format!("0198f000-0000-7000-8000-{at:012}");
    for at in 0..16 {
        fx.put(&at.to_string(), &id(at), 0, r#"{"schema_version":1}"#).await.unwrap();
    }
    let refused = fx.put("more", &id(16), 0, r#"{"schema_version":1}"#).await.unwrap_err();
    assert_eq!(refused.code(), fugue_rpc::ErrorCode::ResourceExhausted);
    assert_eq!(crate::errors::reason(&refused), "appstate.too_many_windows");
    assert_eq!(refused.message(), "store the window layout");
    assert_eq!(fx.service.list_windows().await.unwrap().windows.len(), 16);
}

#[tokio::test]
async fn the_journal_is_bounded_and_a_cursor_before_it_starts_over() {
    let fx = Fixture::new("journal");
    let layout = br#"{"schema_version":1}"#;
    fx.service
        .store
        .call(move |db| {
            let mut revision = 0;
            for _ in 0..store::JOURNAL_RETENTION + 2 {
                match store::put_window(db, WINDOW, revision, layout, 0) {
                    Ok(written) => revision = written.revision,
                    Err(_) => return Err(Error::new(Code::Internal, "put")),
                }
            }
            Ok(())
        })
        .await
        .unwrap();

    let topic = topic::Topic::new(Arc::clone(&fx.service.store));
    let last = u64::try_from(store::JOURNAL_RETENTION).unwrap() + 2;
    let since = |seq| crate::events::DurableTopic::since(&topic, seq);
    assert!(since(1).await.unwrap().is_none(), "the second change is gone");
    let kept = since(2).await.unwrap().unwrap();
    assert_eq!(kept.len(), usize::try_from(store::JOURNAL_RETENTION).unwrap());
    assert_eq!(&*kept[0].payload, format!(r#"{{"window_id":"{WINDOW}","revision":3}}"#).as_bytes());
    assert!(since(last).await.unwrap().unwrap().is_empty());
    assert!(since(u64::MAX).await.unwrap().unwrap().is_empty());
}
