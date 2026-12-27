use std::sync::Arc;

use fugue_platform::ids::{OsRandom, Random, RandomError};

use super::*;

/// Fills with 0, 1, 2 and so on.
struct Counting;

impl Random for Counting {
    fn fill(&self, buf: &mut [u8]) -> Result<(), RandomError> {
        buf.iter_mut().zip(0u8..).for_each(|(byte, at)| *byte = at);
        Ok(())
    }
}

struct Failing;

impl Random for Failing {
    fn fill(&self, _buf: &mut [u8]) -> Result<(), RandomError> {
        Err(RandomError("no entropy".into()))
    }
}

fn tokens() -> Arc<SessionTokens> {
    SessionTokens::new(Arc::new(OsRandom))
}

fn typed(text: &str) -> Secret<String> {
    Secret::new(text.to_owned())
}

#[test]
fn a_token_holds_the_whole_entropy_and_only_its_sha256_is_kept() {
    let tokens = SessionTokens::new(Arc::new(Counting));
    let (token, _grant) = tokens.mint("s", "assistant", "w").unwrap();
    let all: String = (0u8..32).map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(token.reveal(), &all);
    assert_eq!(tokens.state().entries[0].hash, <Hash>::from(Sha256::digest(all.as_bytes())));
    assert_eq!(format!("{token:?} {token}"), "[redacted] [redacted]");
    let binding = tokens.verify(&token).unwrap();
    assert!(!format!("{binding:?}").contains(&all));
}

#[test]
fn only_the_very_token_is_accepted() {
    let tokens = tokens();
    let (first, _first) = tokens.mint("s-1", "assistant", "w").unwrap();
    let (second, _second) = tokens.mint("s-2", "member", "w").unwrap();
    let of_first = tokens.verify(&first).unwrap();
    let of_second = tokens.verify(&second).unwrap();
    assert_eq!((of_first.session_id.as_str(), of_first.role.as_str()), ("s-1", "assistant"));
    assert_eq!((of_second.session_id.as_str(), of_second.role.as_str()), ("s-2", "member"));
    let right = first.reveal();
    let other_end = if right.ends_with('0') { "1" } else { "0" };
    let near = format!("{}{other_end}", &right[..right.len() - 1]);
    for wrong in ["", &right[..right.len() - 1], &near, &format!("{right}0"), &format!(" {right}")] {
        assert_eq!(tokens.verify(&typed(wrong)), None, "a near token was accepted");
    }
}

#[test]
fn the_comparison_looks_at_every_byte() {
    let base = [7u8; 32];
    assert!(same(&base, &base));
    for at in 0..32 {
        let mut other = base;
        other[at] ^= 1;
        assert!(!same(&base, &other), "byte {at} is not compared");
    }
}

#[test]
fn a_dropped_or_revoked_grant_ends_the_token_of_its_run_alone() {
    let tokens = tokens();
    let (old, old_grant) = tokens.mint("s", "assistant", "w").unwrap();
    let (new, new_grant) = tokens.mint("s", "assistant", "w").unwrap();
    let old_binding = tokens.verify(&old).unwrap();
    let binding = tokens.verify(&new).unwrap();
    drop(old_grant);
    assert_eq!(tokens.verify(&old), None);
    assert!(!tokens.live(&old_binding));
    assert!(tokens.live(&binding), "a failed start ended another run");
    new_grant.revoke();
    assert_eq!(tokens.verify(&new), None);
    assert!(!tokens.live(&binding));
}

#[test]
fn a_closed_session_and_a_stopped_host_leave_no_token() {
    let tokens = tokens();
    let (closed, _closed) = tokens.mint("s-1", "assistant", "w").unwrap();
    let (kept, _kept) = tokens.mint("s-2", "assistant", "w").unwrap();
    tokens.revoke_session("s-1");
    assert_eq!(tokens.verify(&closed), None);
    assert!(tokens.verify(&kept).is_some());
    tokens.revoke_all();
    assert_eq!(tokens.verify(&kept), None);
    let (late, _late) = tokens.mint("s-3", "assistant", "w").unwrap();
    assert_eq!(tokens.verify(&late), None, "a token minted while the host stops works");
}

#[test]
fn a_random_source_that_fails_mints_nothing() {
    let tokens = SessionTokens::new(Arc::new(Failing));
    assert!(tokens.mint("s", "assistant", "w").is_err());
    assert!(tokens.state().entries.is_empty());
}
