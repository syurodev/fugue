//! The workspace memory as the Go host stored it (`storage/testdata/go_written`): the entry, its
//! history and the search index the Go host filled.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;

use fugue_platform::clock::SystemClock;
use fugue_platform::ids::Sequence;

use super::*;
use crate::{ListFilter, SearchInput};

const DATABASE: &[u8] = include_bytes!("../../../storage/testdata/go_written/database.fixture");
const WORKSPACE: &str = "contract-ws-1";

#[tokio::test]
async fn what_the_go_host_wrote_is_listed_and_found_by_its_index() {
    let scratch = Scratch::new();
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(scratch.0.join("fugue.db")).unwrap();
    file.write_all(DATABASE).unwrap();
    drop(file);
    let store = Arc::new(Store::open(&scratch.0, &SystemClock, &Sequence::new("host")).unwrap());
    let memory = Memory::new(Parts {
        store: store.clone(),
        clock: Arc::new(FakeClock::new(start())),
        ids: Arc::new(Sequence::new("rust")),
        scanner: Arc::new(Scanner),
        workspaces: Arc::new(FakeWorkspaces(FileMap::default())),
        events: Arc::new(Events::default()),
        limits: Limits::default(),
    });

    let filter = ListFilter { workspace_id: WORKSPACE.to_owned(), kind: None, verified: None, author: None, validity: None };
    let listed = memory.list(filter).await.unwrap();
    assert_eq!(listed.len(), 1);
    let entry = &listed[0];
    assert_eq!((entry.label.as_str(), entry.kind), ("run the tests", Kind::Howto));
    assert_eq!(entry.body, "First the tests.\nThen the lint.\n");
    assert_eq!(entry.keywords, ["checks", "kiểm thử"]);
    assert_eq!(memory.history(WORKSPACE, &entry.id).await.unwrap().len(), 1);

    // Both indexes are the Go host's: a word, and a word typed without its marks.
    for query in ["target", "kiem thu"] {
        let input = SearchInput { workspace_id: WORKSPACE.to_owned(), query: query.to_owned(), ..SearchInput::default() };
        let found = memory.search(input).await.unwrap();
        assert_eq!(found.results.iter().map(|hit| hit.id.as_str()).collect::<Vec<_>>(), [entry.id.as_str()], "{query}");
        assert!(!found.approximate, "{query}");
    }
    store.close(std::time::Duration::from_secs(10)).await.unwrap();
}
