//! A change made while a connection is being set up: no secret goes where it was not given for,
//! and a test of what was changed ends.

use std::sync::Arc;

use super::super::client::{Hop, Report};
use super::super::connect::{Attempt, Kept};
use super::super::held::Purpose;
use super::connect::{outcome, to};
use super::server::{ed25519, relay, Fake, Flow, Options, Relay, PASSWORD as REMOTE_PASSWORD};
use super::*;

const NEW_SECRET: &str = "for-the-new-server";

/// A target behind a jump whose connection waits, and the server the target is moved to.
struct Moving {
    fx: Fixture,
    _bastion: Fake,
    gate: Relay,
    old: Fake,
    new: Fake,
    jump: Config,
    target: Config,
}

async fn moving(save_mode: SaveMode) -> Moving {
    let fx = Fixture::new().await;
    let bastion = Fake::start(Options::default()).await;
    let gate = relay(bastion.port, Flow::Held).await;
    let old = Fake::start(Options { keys: vec![ed25519(2)], ..Options::default() }).await;
    let new = Fake::start(Options { keys: vec![ed25519(3)], ..Options::default() }).await;
    let jump = fx.save_with(to("bastion", gate.port), REMOTE_PASSWORD).await.unwrap();
    let jump = fx.trust(&jump, &bastion.fingerprint()).await.unwrap();
    let draft = Draft { proxy_jump_id: jump.id.clone(), save_mode: Some(save_mode), ..to("target", old.port) };
    let secret = if save_mode == SaveMode::Never { "" } else { REMOTE_PASSWORD };
    let target = fx.save_with(draft, secret).await.unwrap();
    let target = fx.trust(&target, &old.fingerprint()).await.unwrap();
    Moving { fx, _bastion: bastion, gate, old, new, jump, target }
}

/// One attempt, as a tunnel makes it: no change stops it from outside.
async fn attempt(ssh: Arc<SshConfigs>, id: String, kept: Kept) -> Option<Code> {
    let report = Arc::new(Report::new(None, Arc::clone(&ssh.logger)));
    match ssh.attempt(id, &kept, |_| {}, &report).await {
        Ok(_) => None,
        Err(Attempt::Step(failure)) => Some(failure.error.code()),
        Err(Attempt::Other(error)) => Some(error.code()),
    }
}

fn passwords(server: &Fake) -> Vec<String> {
    server.seen.passwords.lock().unwrap().clone()
}

#[tokio::test]
async fn a_new_password_is_not_sent_to_the_server_the_attempt_started_with() {
    let mut m = moving(SaveMode::UntilRestart).await;
    let running = tokio::spawn(attempt(Arc::clone(&m.fx.ssh), m.target.id.clone(), Kept::default()));
    m.gate.reached().await;
    let moved = Draft { port: u32::from(m.new.port), ..edit(&m.target) };
    m.fx.save_with(moved, NEW_SECRET).await.unwrap();
    m.gate.flow.send(Flow::Passing).unwrap();
    assert_eq!(running.await.unwrap(), Some(Code::SSHPasswordRequired));
    assert_eq!(passwords(&m.old), [""; 0]);
    assert_eq!(passwords(&m.new), [""; 0]);
}

#[tokio::test]
async fn a_provided_password_waits_for_the_connection_it_was_given_for() {
    let mut m = moving(SaveMode::Never).await;
    let running = tokio::spawn(attempt(Arc::clone(&m.fx.ssh), m.target.id.clone(), Kept::default()));
    m.gate.reached().await;
    let moved = Draft { port: u32::from(m.new.port), ..edit(&m.target) };
    m.fx.save(moved).await.unwrap();
    let id = m.target.id.clone();
    m.fx.ssh.provide_secret(id.clone(), String::new(), Secret::new(NEW_SECRET.into())).await.unwrap();
    m.gate.flow.send(Flow::Passing).unwrap();
    assert_eq!(running.await.unwrap(), Some(Code::SSHPasswordRequired));
    assert_eq!(passwords(&m.old), [""; 0]);
    assert_eq!(m.fx.ssh.held.provided(&id).as_deref(), Some(NEW_SECRET.as_bytes()));
}

#[tokio::test]
async fn a_secret_of_the_old_values_does_not_serve_the_new_row() {
    let fx = Fixture::new().await;
    let new = Fake::start(Options::default()).await;
    let draft = Draft { save_mode: Some(SaveMode::UntilRestart), ..to("db", 1) };
    let before = fx.save_with(draft, REMOTE_PASSWORD).await.unwrap();
    let after = fx.save(Draft { port: u32::from(new.port), ..edit(&before) }).await.unwrap();
    fx.trust(&after, &new.fingerprint()).await.unwrap();
    // As between the commit of a save and the drop of what was held.
    fx.ssh.held.keep(&after.id, Purpose::of(&before), Secret::new(REMOTE_PASSWORD.into()));
    let tried = attempt(Arc::clone(&fx.ssh), after.id.clone(), Kept::default()).await;
    assert_eq!(tried, Some(Code::SSHPasswordRequired));
    assert_eq!(passwords(&new), [""; 0]);
    // What one client was given is bound the same way.
    let kept = Kept::default();
    kept.lock().unwrap().insert(after.id.clone(), (Purpose::of(&before), Secret::new(REMOTE_PASSWORD.into())));
    let never = fx.save(Draft { save_mode: Some(SaveMode::Never), ..edit(&after) }).await.unwrap();
    let tried = attempt(Arc::clone(&fx.ssh), never.id.clone(), kept).await;
    assert_eq!(tried, Some(Code::SSHPasswordRequired));
    assert_eq!(passwords(&new), [""; 0]);
}

/// Begins a test of the target and waits until it connects its jump.
async fn testing(m: &mut Moving) -> super::super::check::Tested {
    let tested = m.fx.ssh.test(m.target.id.clone(), String::new()).await.unwrap();
    m.gate.reached().await;
    tested
}

async fn ended_by_the_change(tested: super::super::check::Tested) {
    let ended = tokio::time::timeout(Duration::from_secs(10), outcome(tested)).await.unwrap();
    // The step that ran was that of the jump, whose connection waits.
    let (_, hop, code) = ended.failure();
    assert_eq!((hop, code), (Hop::Jump, Code::Canceled));
}

#[tokio::test]
async fn a_change_of_what_a_test_connects_with_ends_it() {
    for change_jump in [false, true] {
        let mut m = moving(SaveMode::Forever).await;
        let tested = testing(&mut m).await;
        let changed = if change_jump { &m.jump } else { &m.target };
        m.fx.save(Draft { user: "other".to_owned(), ..edit(changed) }).await.unwrap();
        ended_by_the_change(tested).await;
    }
}

#[tokio::test]
async fn a_delete_of_what_a_test_connects_with_ends_it() {
    for delete_jump in [false, true] {
        let mut m = moving(SaveMode::Forever).await;
        let tested = testing(&mut m).await;
        let gone = if delete_jump { &m.jump } else { &m.target };
        m.fx.ssh.delete(gone.id.clone(), String::new(), true).await.unwrap();
        ended_by_the_change(tested).await;
    }
}

#[tokio::test]
async fn a_new_name_does_not_end_a_test() {
    let mut m = moving(SaveMode::Forever).await;
    let tested = testing(&mut m).await;
    m.fx.save(Draft { name: "renamed".to_owned(), ..edit(&m.target) }).await.unwrap();
    m.gate.flow.send(Flow::Passing).unwrap();
    assert!(outcome(tested).await.ok);
}
