//! Error codes and what a client sees, against vectors recorded from the Go host
//! (`internal/platform/errcode`).

use std::collections::BTreeMap;
use std::error::Error as StdError;
use std::fmt;
use std::io;
use std::time::Duration;

use crate::errcode::{code_of, expose, user_message_of, Cause, Code, Error};
use serde::Deserialize;

#[derive(Deserialize)]
struct Vectors {
    codes: Vec<CodeVector>,
    chains: Vec<ChainVector>,
}

#[derive(Deserialize)]
struct CodeVector {
    code: String,
    public: bool,
}

#[derive(Deserialize)]
struct ChainVector {
    name: String,
    chain: Vec<Link>,
    text: String,
    code_of: String,
    expose_code: String,
    expose_message: String,
    user_message: String,
}

#[derive(Deserialize)]
struct Link {
    kind: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    user: bool,
}

/// An error without a code, as `fmt.Errorf` and `errors.New` make one.
#[derive(Debug)]
struct Plain(String, Option<Cause>);

impl fmt::Display for Plain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.1 {
            Some(cause) => write!(f, "{}: {cause}", self.0),
            None => f.write_str(&self.0),
        }
    }
}

impl StdError for Plain {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        self.1.as_deref().map(|cause| cause as &(dyn StdError + 'static))
    }
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!("../../testdata/errcode.json")).unwrap()
}

async fn elapsed() -> Cause {
    Box::new(tokio::time::timeout(Duration::ZERO, std::future::pending::<()>()).await.unwrap_err())
}

async fn cancelled() -> Cause {
    let task = tokio::spawn(std::future::pending::<()>());
    task.abort();
    Box::new(task.await.unwrap_err())
}

fn leaked_message(message: &str) -> &'static str {
    Box::leak(message.to_owned().into_boxed_str())
}

async fn build(chain: &[Link]) -> Cause {
    let mut err: Option<Cause> = None;
    for link in chain.iter().rev() {
        let code = || Code::parse(&link.code).unwrap();
        err = Some(match link.kind.as_str() {
            "ctx_canceled" => cancelled().await,
            "ctx_deadline" => elapsed().await,
            "uncoded" => Box::new(Plain(link.message.clone(), err)),
            _ if link.user => Box::new(Error::user(code(), leaked_message(&link.message))),
            _ => Box::new(match err {
                Some(cause) => Error::wrap(code(), link.message.clone(), cause),
                None => Error::new(code(), link.message.clone()),
            }),
        });
    }
    err.unwrap()
}

/// The vectors are fixed files now. `vendor.attachment_too_large` is a row of the Rust host alone
/// (FUG-703), which the Go host never had.
#[test]
fn every_go_code_has_the_same_wire_value_and_visibility() {
    let go: BTreeMap<String, bool> = vectors().codes.into_iter().map(|c| (c.code, c.public)).collect();
    let rust: BTreeMap<String, bool> = Code::ALL.iter().map(|c| (c.as_str().to_owned(), c.is_public())).collect();
    assert_eq!(rust.len(), Code::ALL.len(), "two variants share a wire value");
    assert_eq!(rust, go);
    for code in Code::ALL {
        assert_eq!(Code::parse(code.as_str()), Some(*code));
    }
    assert_eq!(Code::parse("no.such_code"), None);
}

#[tokio::test]
async fn chains_classify_and_expose_as_the_go_host_does() {
    let chains = vectors().chains;
    assert!(!chains.is_empty());
    for case in chains {
        let err = build(&case.chain).await;
        let name = &case.name;
        assert_eq!(code_of(err.as_ref()).as_str(), case.code_of, "{name}");
        let (code, message) = expose(err.as_ref());
        assert_eq!((code.as_str(), message), (case.expose_code.as_str(), case.expose_message), "{name}");
        assert_eq!(user_message_of(err.as_ref()).unwrap_or_default(), case.user_message, "{name}");
        // The two runtimes word their own cancellation errors differently.
        if !case.text.is_empty() {
            assert_eq!(err.to_string(), case.text, "{name}");
        }
    }
}

#[test]
fn a_coded_error_inside_an_io_error_is_still_found() {
    let err = io::Error::other(Error::new(Code::PermissionDenied, "no"));
    assert_eq!(code_of(&err), Code::PermissionDenied);
    assert_eq!(expose(&err), (Code::PermissionDenied, "no".to_owned()));
}

#[tokio::test]
async fn the_value_of_a_panicked_task_never_shows_through_a_wrapper() {
    #[allow(clippy::disallowed_types)]
    async fn panicked() -> tokio::task::JoinError {
        tokio::spawn(async { panic!("sk-live-0123456789") }).await.unwrap_err()
    }
    let causes: [Cause; 3] = [
        Box::new(panicked().await),
        Box::new(io::Error::other(panicked().await)),
        Box::new(Plain("join".to_owned(), Some(Box::new(panicked().await)))),
    ];
    for cause in causes {
        let err = Error::wrap(Code::Unavailable, "worker", cause);
        assert_eq!(err.to_string(), "unavailable: worker: task panicked");
        assert_eq!(format!("{err:?}"), "unavailable: worker: task panicked");
        assert!(StdError::source(&err).is_some_and(|source| source.to_string() == "task panicked"));
    }
}

#[test]
fn debug_prints_no_more_than_display() {
    struct Loud;
    impl fmt::Debug for Loud {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("sk-live-0123456789")
        }
    }
    impl fmt::Display for Loud {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("quiet")
        }
    }
    impl StdError for Loud {}

    let err = Error::wrap(Code::Unavailable, "store", Loud);
    assert_eq!(format!("{err:?}"), "unavailable: store: quiet");
    assert_eq!(err.to_string(), "unavailable: store: quiet");
}
