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
