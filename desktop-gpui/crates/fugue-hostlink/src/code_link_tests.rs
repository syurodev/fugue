use super::*;
use crate::pb::host::HostEvent;

fn event(kind: &str, payload: &str) -> SubscribeResponse {
    let event = HostEvent { r#type: kind.to_owned(), payload: payload.as_bytes().to_vec(), sequence: 1 };
    SubscribeResponse { kind: Some(Kind::Event(event)) }
}

#[test]
fn the_hosts_word_of_a_changed_file_is_read_with_its_keys() {
    let payload = r#"{"workspace_id":"w","root_name":"app","path":"a/b","deleted":true}"#;
    let Some(CodeUpdate::Changed { at, deleted }) = changed(&event(EVENT_FILE_CHANGED, payload)) else { panic!("not a change") };
    assert!(at == FileAt { workspace_id: "w".into(), root: "app".into(), path: "a/b".into() } && deleted);
    assert!(changed(&event("other", payload)).is_none());
    assert!(changed(&event(EVENT_FILE_CHANGED, "{")).is_none());
}

#[tokio::test]
async fn the_watch_calls_of_a_window_go_one_after_the_other() {
    let mut turns = Turns::default();
    let (first, mut second, mut other) = (turns.take("w"), turns.take("w"), turns.take("x"));
    // Another window does not wait.
    other.wait().await;
    let second = tokio::spawn(async move {
        second.wait().await;
        second
    });
    tokio::task::yield_now().await;
    assert!(!second.is_finished(), "the second call waits for the first");
    drop(first);
    assert!(second.await.is_ok());
}

#[tokio::test]
async fn a_read_answers_with_the_session_it_asked_the_marks_of() {
    let (_dir, client) = crate::composer_link::refusal_tests::refusing_host().await;
    let (queue, mut updates) = tokio::sync::mpsc::channel(4);
    let at = FileAt { workspace_id: "w".into(), root: String::new(), path: "a".into() };
    let ask = MarksAsk { session_id: "s1".into(), full_old_line: 0 };
    dispatch(&client, &Updates::new(queue), CodeCommand::Read { owner: 1, at, stamp: String::new(), ask });
    let Some(Update::Code(CodeUpdate::Read { session, .. })) = updates.recv().await else { panic!("no answer") };
    assert_eq!(session, "s1");
}
