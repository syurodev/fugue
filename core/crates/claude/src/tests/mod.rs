use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;

use fugue_transcript::Redactor;

use crate::Normalizer;

mod agents;
mod between_turns;
mod between_turns_kept;
mod controls;
mod cut_off;
mod golden;
mod grant;
mod inbound;
mod launch;
mod own_turn;
mod parity;
mod peer;
mod real_cli;
mod requesting;
mod review;
mod security;
mod send_now;
mod send_now_stop;
mod session;
mod session_cut;
mod session_faults;
mod session_review;

struct Plain;

impl Redactor for Plain {
    fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        Cow::Borrowed(text)
    }
}

fn normalizer() -> Normalizer {
    Normalizer::new("session-1", Arc::new(Plain))
}

/// The Go tests' recorded frames, the vectors of this crate.
fn testdata(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../internal/vendoradapter/claude/testdata").join(path)
}

fn read(path: &str) -> String {
    let path = testdata(path);
    match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) => panic!("read {}: {error}", path.display()),
    }
}
