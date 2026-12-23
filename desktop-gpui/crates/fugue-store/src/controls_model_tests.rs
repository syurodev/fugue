use fugue_hostlink::{CallbackUrl, ContextUsage, ControlFailure, ControlsCommand, ControlsUpdate, McpAuth, McpServer, SessionInfo};

use crate::controls_model::{quota_heavy, Controls, McpWrite};

fn info(state: &str, model: &str) -> SessionInfo {
    SessionInfo { state: state.into(), model: model.into(), ..SessionInfo::default() }
}

fn live() -> Controls {
    let mut c = Controls::default();
    c.observe("s1", Some(&info("ready", "m")));
    c
}

fn tickets(commands: &[ControlsCommand]) -> (Option<u64>, Option<u64>) {
    let mut out = (None, None);
    for command in commands {
        match command {
            ControlsCommand::ReadUsage { ticket, .. } => out.0 = Some(*ticket),
            ControlsCommand::ReadMcp { ticket, .. } => out.1 = Some(*ticket),
            _ => {}
        }
    }
    out
}

fn usage(c: &mut Controls, ticket: u64, result: Result<u8, &str>) {
    let result = result
        .map(|percent| Box::new(ContextUsage { percent, ..ContextUsage::default() }))
        .map_err(|code| ControlFailure { code: code.into(), message: None });
    c.apply(ControlsUpdate::Usage { ticket, session_id: c.session_id().into(), result });
}

fn servers(c: &mut Controls, ticket: u64, list: &[(&str, &str)]) {
    let list = list.iter().map(|(name, status)| McpServer::new(name, status)).collect();
    c.apply(ControlsUpdate::Mcp { ticket, session_id: c.session_id().into(), result: Ok(list) });
}

/// Both reads answered.
fn loaded(list: &[(&str, &str)]) -> Controls {
    let mut c = live();
    let (u, m) = tickets(&c.ensure());
    usage(&mut c, u.unwrap(), Ok(10));
    servers(&mut c, m.unwrap(), list);
    c
}

#[test]
fn nothing_is_asked_before_the_session_is_live_and_each_thing_is_asked_once() {
    let mut c = Controls::default();
    for state in ["", "starting", "detached", "closed"] {
        c.observe("s1", Some(&info(state, "m")));
        assert!(!c.wants() && c.ensure().is_empty(), "{state}");
    }
    c.observe("s1", Some(&info("ready", "m")));
    assert_eq!(c.ensure().len(), 2);
    assert!(!c.wants() && c.ensure().is_empty(), "in flight");
}

#[test]
fn an_answer_that_is_late_or_for_another_session_is_dropped() {
    let mut c = live();
    let (old, _) = tickets(&c.ensure());
    c.observe("s2", Some(&info("ready", "m")));
    let (new, _) = tickets(&c.ensure());
    c.apply(ControlsUpdate::Usage { ticket: old.unwrap(), session_id: "s1".into(), result: Ok(Box::default()) });
    usage(&mut c, old.unwrap(), Ok(50));
    assert!(!c.usage().shown());
    usage(&mut c, new.unwrap(), Ok(50));
    assert_eq!(c.usage().value.map(|u| u.percent), Some(50));
}

#[test]
fn a_vendor_without_the_thing_shows_nothing_and_is_not_asked_again() {
    let mut c = live();
    let (u, _) = tickets(&c.ensure());
    usage(&mut c, u.unwrap(), Err("vendor.unsupported"));
    assert!(!c.usage().shown() && !c.wants());
    c.observe("s1", Some(&info("running", "m")));
    c.observe("s1", Some(&info("ready", "m")));
    assert!(tickets(&c.ensure()).0.is_none());
    assert!(c.refresh_usage().is_empty());
}

#[test]
fn a_failed_read_is_repeated_only_after_the_user_does_something() {
    let mut c = live();
    let (u, _) = tickets(&c.ensure());
    usage(&mut c, u.unwrap(), Err("unavailable"));
    assert!(c.usage().shown() && c.usage().error.is_some());
    c.observe("s1", Some(&info("ready", "m")));
    assert!(!c.wants(), "the same facts again are no reason");
    let (again, _) = tickets(&c.refresh_usage());
    usage(&mut c, again.unwrap(), Ok(3));
    assert!(c.usage().error.is_none());
}

#[test]
fn the_context_is_read_again_when_a_turn_ends_or_the_model_changes() {
    let mut c = loaded(&[]);
    c.observe("s1", Some(&info("running", "m")));
    assert!(!c.wants());
    c.observe("s1", Some(&info("ready", "m")));
    let (u, m) = tickets(&c.ensure());
    assert!(u.is_some() && m.is_none(), "the servers are not polled by turns");
    usage(&mut c, u.unwrap(), Ok(20));
    c.observe("s1", Some(&info("ready", "other")));
    assert!(tickets(&c.ensure()).0.is_some());
}

#[test]
fn a_write_needs_a_live_session_a_listed_server_and_no_other_write() {
    let mut c = loaded(&[("a", "connected")]);
    assert!(c.toggle("b", false, "c".into()).is_none(), "not listed");
    assert!(c.toggle("a", false, "c".into()).is_some());
    assert!(c.reconnect("a", "c".into()).is_none(), "one at a time");
    assert_eq!(c.busy(), Some(("a", McpWrite::Toggle)));
    c.observe("s1", Some(&info("closed", "m")));
    assert!(c.reconnect("a", "c".into()).is_none(), "stopped");
}

#[test]
fn a_refused_write_says_why_and_reads_the_servers_again() {
    let mut c = loaded(&[("a", "failed")]);
    let Some(ControlsCommand::Reconnect { ticket, .. }) = c.reconnect("a", "c".into()) else { panic!("reconnect") };
    let failure = ControlFailure { code: "vendor.session_state".into(), message: Some("not now".into()) };
    let follow = c.apply(ControlsUpdate::Written { ticket, session_id: "s1".into(), result: Err(failure) });
    assert_eq!(c.notice(), Some("not now"));
    assert!(tickets(&follow).1.is_some());
}

fn signing_in(url: &str) -> Controls {
    let mut c = loaded(&[("a", "needs-auth")]);
    let Some(ControlsCommand::Authenticate { ticket, .. }) = c.authenticate("a", "c".into()) else { panic!("authenticate") };
    let auth = McpAuth { url: url.into(), callback_expected: true };
    assert!(c.apply(ControlsUpdate::Auth { ticket, session_id: "s1".into(), result: Ok(auth) }).is_empty());
    c
}

#[test]
fn only_a_public_https_address_can_be_opened_and_its_host_is_known() {
    for bad in ["http://127.0.0.1:1/cb", "javascript:alert(1)", "https://localhost/x", "https://u@example.com/"] {
        assert!(signing_in(bad).sign_in().unwrap().link.as_ref().is_some_and(Result::is_err), "{bad}");
    }
    let c = signing_in("https://аpple.com/authorize?state=SECRET");
    let link = c.sign_in().unwrap().link.as_ref().unwrap().as_ref().unwrap();
    assert!(link.host.starts_with("xn--"), "a look-alike host shows its real form: {}", link.host);
    assert!(!format!("{c:?}").contains("SECRET"));
}

#[test]
fn the_sign_in_ends_on_a_taken_callback_a_cancel_a_connected_server_or_a_forget() {
    let mut c = signing_in("https://example.com/a");
    assert!(c.submit_callback(CallbackUrl::new(String::new()), "c".into()).is_none(), "empty is not sent");
    let Some(ControlsCommand::SubmitCallback { ticket, name, .. }) =
        c.submit_callback(CallbackUrl::new("http://localhost/cb?code=SECRET".into()), "c".into())
    else {
        panic!("submit")
    };
    assert_eq!(name, "a");
    assert!(!format!("{c:?}").contains("SECRET"));
    c.apply(ControlsUpdate::Written { ticket, session_id: "s1".into(), result: Ok(()) });
    assert!(c.sign_in().is_none());

    let mut c = signing_in("https://example.com/a");
    c.cancel_sign_in();
    assert!(c.sign_in().is_none());

    let mut c = signing_in("https://example.com/a");
    let (_, m) = tickets(&c.refresh_mcp());
    servers(&mut c, m.unwrap(), &[("a", "connected")]);
    assert!(c.sign_in().is_none());

    let mut c = signing_in("https://example.com/a");
    c.forget();
    assert!(c.sign_in().is_none() && !c.mcp().shown());
}

#[test]
fn no_address_from_the_server_is_not_a_refusal() {
    let c = signing_in("");
    assert!(c.sign_in().unwrap().link.is_none());
}

#[test]
fn a_server_still_connecting_is_read_again_when_a_turn_ends() {
    let mut c = loaded(&[("a", "pending")]);
    c.observe("s1", Some(&info("running", "m")));
    assert!(tickets(&c.ensure()).1.is_none(), "no polling");
    c.observe("s1", Some(&info("ready", "m")));
    let (_, m) = tickets(&c.ensure());
    servers(&mut c, m.unwrap(), &[("a", "connected")]);
    c.observe("s1", Some(&info("running", "m")));
    c.observe("s1", Some(&info("ready", "m")));
    assert!(tickets(&c.ensure()).1.is_none(), "settled");
}

#[test]
fn leaving_a_browser_only_sign_in_reads_the_servers_again() {
    let mut c = signing_in("https://example.com/a");
    assert!(c.leave_sign_in().is_empty(), "the pasted address is still to come");
    let mut c = loaded(&[("a", "needs-auth")]);
    let Some(ControlsCommand::Authenticate { ticket, .. }) = c.authenticate("a", "c".into()) else { panic!("authenticate") };
    let auth = McpAuth { url: "https://example.com/a".into(), callback_expected: false };
    c.apply(ControlsUpdate::Auth { ticket, session_id: "s1".into(), result: Ok(auth) });
    let (_, m) = tickets(&c.leave_sign_in());
    servers(&mut c, m.unwrap(), &[("a", "connected")]);
    assert!(c.sign_in().is_none());
}

#[test]
fn a_locked_vault_hides_without_an_error() {
    let mut c = live();
    let (u, _) = tickets(&c.ensure());
    usage(&mut c, u.unwrap(), Err("vendor.vault_locked"));
    assert!(!c.usage().shown());
}

#[test]
fn quota_heavy_is_the_first_word_only() {
    let commands = ["swarm", "teamwork"];
    assert!(quota_heavy("  /swarm fix it", &commands));
    assert!(quota_heavy("/teamwork", &commands));
    for no in ["/swarms", "do /swarm", "swarm", "/", ""] {
        assert!(!quota_heavy(no, &commands), "{no}");
    }
    assert!(!quota_heavy("/swarm", &[] as &[&str]));
}
