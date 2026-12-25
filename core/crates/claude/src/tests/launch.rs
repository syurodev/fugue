//! The argv and environment the Go host builds for the same start specs
//! (`rust_launch_parity_test.go`).

use std::ffi::OsString;

use fugue_platform::redact::Secret;
use fugue_vendor_contract::{AccountHome, StartSpec};

use super::read;
use crate::{listing_argv, session_argv, session_env};

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct Case {
    name: String,
    model: String,
    effort: String,
    mode: String,
    resume: String,
    bridge_binary: String,
    bridge_socket: String,
    pre_approved: Option<Vec<String>>,
    token: String,
    config_dir: String,
    argv: Option<Vec<String>>,
    env: Option<Vec<String>>,
    refused: bool,
}

#[derive(serde::Deserialize)]
struct Vectors {
    host_env: Vec<String>,
    listing: Vec<String>,
    cases: Vec<Case>,
}

fn strings(argv: Vec<OsString>) -> Vec<String> {
    argv.into_iter().map(|a| a.into_string().unwrap()).collect()
}

#[test]
fn argv_and_environment_match_the_go_host() {
    // The file names the made-up resume ids by placeholder.
    let text = read("rust/launch.json")
        .replace("RESUME_ID_UPPER", "018E3A24-7EF5-7000-8000-000000000001")
        .replace("RESUME_ID", "018e3a24-7ef5-7000-8000-000000000001");
    let vectors: Vectors = serde_json::from_str(&text).unwrap();
    let host: Vec<(OsString, OsString)> =
        vectors.host_env.iter().map(|e| e.split_once('=').unwrap()).map(|(k, v)| (k.into(), v.into())).collect();
    assert_eq!(strings(listing_argv("/bin/claude".as_ref()).unwrap()), vectors.listing);
    assert!(vectors.cases.len() > 10);
    for case in vectors.cases {
        let spec = StartSpec {
            model: case.model,
            effort: case.effort,
            permission_mode: case.mode,
            resume_session_id: case.resume,
            bridge_binary: case.bridge_binary,
            bridge_socket: case.bridge_socket,
            bridge_pre_approved: case.pre_approved.unwrap_or_default(),
            session_token: Secret::new(case.token),
            home: AccountHome { config_dir: case.config_dir },
            ..StartSpec::default()
        };
        let argv = session_argv("/bin/claude".as_ref(), &spec);
        assert_eq!(argv.is_err(), case.refused, "{}", case.name);
        let Ok(argv) = argv else { continue };
        assert_eq!(strings(argv), case.argv.unwrap(), "{}", case.name);
        let env: Vec<String> =
            session_env(&host, &spec).iter().map(|(k, v)| format!("{}={}", k.to_str().unwrap(), v.to_str().unwrap())).collect();
        assert_eq!(env, case.env.unwrap(), "{}", case.name);
    }
}
