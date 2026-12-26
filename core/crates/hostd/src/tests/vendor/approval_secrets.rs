//! The answers of secret questions: where their value goes, and where it never does.

use fugue_platform::errcode::Code;
use fugue_secretstore::Caller;

use super::approvals::{question, reply};
use super::*;
use crate::services::interaction::{Given, Reply};

const TYPED: &str = "typed-only-once-4711";

#[tokio::test(flavor = "multi_thread")]
async fn a_secret_answer_reaches_the_vendor_and_the_store_and_nothing_else() {
    let (host, session) = Host::working().await;
    let ticket = host.ask(question("ask-1", true)).await;
    let given = Given {
        question_id: "q1".to_owned(),
        value: Some(Secret::new(TYPED.as_bytes().to_vec())),
        save_name: "asked-key".to_owned(),
        ..Default::default()
    };
    let answer = Reply { answers: vec![given], ..reply(&ticket, "answer-1", "answered", "") };
    host.approvals().answer(answer).await.unwrap();
    host.answered(1).await;
    assert_eq!(host.whole(0).answers["q1"], [TYPED]);
    let saved = host.approvals().secrets.list(Caller::App, Some(Scope::global())).await.unwrap();
    assert!(saved.iter().any(|meta| meta.name == "asked-key"), "the answer was not saved");
    let recorded = host.decisions_recorded(&session).await;
    let body = host.sealed(&session, &recorded[0]).await;
    assert!(!body.contains(TYPED) && !body.contains("answers"), "{body}");
    assert!(!host.transcripts.redact(TYPED).contains(TYPED), "the vendor's echo would not be masked");
    assert!(!host.log().contains(TYPED), "the log holds the secret");

    // A stored value is named by its id and opened by the host.
    let id = saved.iter().find(|meta| meta.name == "token").unwrap().secret_id.clone();
    let ticket = host.ask(question("ask-2", true)).await;
    let given = Given { question_id: "q1".to_owned(), secret_id: id, ..Default::default() };
    let answer = Reply { answers: vec![given], ..reply(&ticket, "answer-2", "answered", "") };
    host.approvals().answer(answer).await.unwrap();
    host.answered(2).await;
    assert_eq!(host.whole(1).answers["q1"], [SECRET]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secret_value_goes_only_to_a_secret_question() {
    let (host, _) = Host::working().await;
    let ticket = host.ask(question("ask-1", false)).await;
    let given = Given { question_id: "q1".to_owned(), value: Some(Secret::new(TYPED.as_bytes().to_vec())), ..Default::default() };
    let answer = Reply { answers: vec![given], ..reply(&ticket, "answer-1", "answered", "") };
    assert_eq!(host.approvals().answer(answer).await.unwrap_err().code(), Code::InvalidArgument);
    let stored = Given { question_id: "q1".to_owned(), secret_id: "any".to_owned(), ..Default::default() };
    let answer = Reply { answers: vec![stored], ..reply(&ticket, "answer-2", "answered", "") };
    assert_eq!(host.approvals().answer(answer).await.unwrap_err().code(), Code::InvalidArgument);
    assert_eq!(host.approvals().pending().len(), 1);
    host.stop().await;
}
