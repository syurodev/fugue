//! Where a connection goes: its encryption by the place, and the SSH configuration of a tunnel.

use fugue_database::{SslChoice, SslMode};
use fugue_uiactions::{At, Code, Target, Value};

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn uia_e17_a_connection_to_another_place_is_not_left_unencrypted() {
    let f = fixture().await;
    let jump = f.save_ssh("bastion", "").await;
    let local = item(&f.save(connection("local", "127.0.0.1", SslMode::Disable, "")).await.id);
    let weak = item(&f.save(connection("weak", "db.internal", SslMode::Disable, "")).await.id);
    let strong = item(&f.save(connection("strong", "db.internal", SslMode::VerifyFull, "")).await.id);
    let mut through = connection("through", "localhost", SslMode::Disable, "");
    through.settings.ssh_config_id = jump;
    let through = item(&f.save(through).await.id);
    let (off, tunnel) = (("ssl_mode", text("disable")), ("ssh_config", text("bastion")));
    let host = |name: &str| ("host", text(name));
    let refused: &[(&Target, &[(&str, Value)])] = &[
        // Only the host, and only the tunnel, of a saved connection without SSL.
        (&local, &[host("db.internal")]),
        (&local, std::slice::from_ref(&tunnel)),
        // The saved host, and the saved tunnel.
        (&weak, std::slice::from_ref(&off)),
        (&weak, std::slice::from_ref(&tunnel)),
        (&strong, std::slice::from_ref(&off)),
        (&through, &[host("127.0.0.1")]),
        (&through, std::slice::from_ref(&off)),
    ];
    for (target, draft) in refused {
        let got = f.refused("w1", (*target).clone(), draft).await;
        assert_eq!(got, Some((Code::InvalidValue, "ssl_mode".to_owned())), "{target:?} {draft:?}");
    }
    let taken: &[(&Target, &[(&str, Value)])] = &[
        (&local, std::slice::from_ref(&off)),
        (&local, &[host("::1")]),
        (&weak, &[host("localhost")]),
        (&weak, &[("ssl_mode", text("require"))]),
        (&strong, &[("ssl_mode", text("require"))]),
        // A draft that says nothing of the place leaves the user's choice alone.
        (&weak, &[("comment", text("a")), ("port", Value::Int(5433))]),
    ];
    for (target, draft) in taken {
        assert_eq!(f.refused("w1", (*target).clone(), draft).await, None, "{target:?} {draft:?}");
    }
    // A new form: no host at all is another machine, and three spellings alone are this one.
    assert_eq!(f.new_form(std::slice::from_ref(&off)).await.as_deref(), Some("ssl_mode"));
    for name in ["127.0.0.1", "::1", "localhost"] {
        assert_eq!(f.new_form(&[off.clone(), host(name)]).await, None, "{name}");
        let tunnelled = f.new_form(&[off.clone(), host(name), tunnel.clone()]).await;
        assert_eq!(tunnelled.as_deref(), Some("ssl_mode"), "{name}");
    }
    for name in ["db.internal", "127.0.0.2", "LOCALHOST", "localhost.test", "::ffff:127.0.0.1"] {
        assert_eq!(f.new_form(&[off.clone(), host(name)]).await.as_deref(), Some("ssl_mode"), "{name}");
    }
    assert_eq!(f.new_form(&[host("db.internal"), tunnel.clone()]).await, None);
    // With no mode named the save's default is judged, and that one is off for every loopback host.
    for draft in [vec![host("127.0.0.1"), tunnel.clone()], vec![host("127.0.0.2")], vec![host("LOCALHOST")]] {
        assert_eq!(f.new_form(&draft).await.as_deref(), Some("ssl_mode"), "{draft:?}");
    }
    assert_eq!(f.new_form(&[host("127.0.0.1")]).await, None);
    assert_eq!(f.new_form(&[host("127.0.0.1"), tunnel, ("ssl_mode", text("require"))]).await, None);
    f.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_is_not_named_while_ssl_is_off() {
    let f = fixture().await;
    let (ca, cert, key) = (("ca_path", text("/ca.pem")), ("cert_path", text("/c.pem")), ("key_path", text("/k.pem")));
    let (local, off, on) = (("host", text("localhost")), ("ssl_mode", text("disable")), ("ssl_mode", text("require")));
    // The mode in the draft, and the default a save takes for the host.
    for (draft, field) in [
        (vec![local.clone(), ca.clone()], "ca_path"),
        (vec![local.clone(), cert.clone(), key.clone()], "cert_path"),
        (vec![local.clone(), off.clone(), key], "key_path"),
        (vec![local.clone(), off.clone(), cert], "cert_path"),
    ] {
        assert_eq!(f.new_form(&draft).await.as_deref(), Some(field), "{draft:?}");
    }
    assert_eq!(f.new_form(std::slice::from_ref(&ca)).await, None);
    // The saved mode.
    let saved = item(&f.save(connection("local", "127.0.0.1", SslMode::Disable, "")).await.id);
    let refusal = f.refused("w1", saved.clone(), std::slice::from_ref(&ca)).await;
    assert_eq!(refusal, Some((Code::InvalidValue, "ca_path".to_owned())));
    assert_eq!(f.refused("w1", saved, &[ca, on]).await, None);
    // What is refused is what a save would drop.
    let mut draft = connection("dropped", "localhost", SslMode::Disable, "");
    (draft.ssl_mode, draft.settings.ssl_ca_path) = (SslChoice::Default, "/ca.pem".to_owned());
    assert_eq!(f.save(draft).await.settings.ssl_ca_path, "");
    f.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tunnel_whose_configuration_is_gone_is_still_a_tunnel() {
    let f = fixture().await;
    let jump = f.save_ssh("bastion", "").await;
    let mut draft = connection("web", "localhost", SslMode::Disable, "");
    draft.settings.ssh_config_id = jump.clone();
    let saved = item(&f.save(draft).await.id);
    f.host.core.ssh.delete(jump.clone(), String::new(), true).await.unwrap();
    let at = At { screen: SCREEN, workspace: "w1" };
    let found = f.module.resolve(at, &saved).await.unwrap_or_else(|error| panic!("{error:?}"));
    assert_eq!(found.saved["ssh_config"], text(&jump));
    for draft in [("host", text("localhost")), ("ssl_mode", text("disable"))] {
        let refusal = f.refused("w1", saved.clone(), std::slice::from_ref(&draft)).await;
        assert_eq!(refusal, Some((Code::InvalidValue, "ssl_mode".to_owned())), "{draft:?}");
    }
    f.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tunnel_is_one_visible_ssh_configuration_of_a_fitting_scope() {
    let f = fixture().await;
    f.save_ssh("bastion", "").await;
    let mine = f.save_ssh("mine", "w1").await;
    f.save_ssh("hidden", "w2").await;
    f.save_ssh("twice", "").await;
    f.save_ssh("twice", "w1").await;
    let invalid = Some((Code::InvalidValue, "ssh_config".to_owned()));
    for name in ["bastion", "mine"] {
        assert_eq!(f.refused("w1", Target::default(), &[("ssh_config", text(name))]).await, None, "{name}");
    }
    for name in ["missing", "hidden", "twice"] {
        assert_eq!(f.refused("w1", Target::default(), &[("ssh_config", text(name))]).await, invalid, "{name}");
    }
    // A name is compared in the form a sent value has; two that look the same are ambiguous.
    let composed = ("ssh_config", text("caf\u{e9}"));
    f.save_ssh("cafe\u{301}", "").await;
    assert_eq!(f.refused("w1", Target::default(), std::slice::from_ref(&composed)).await, None);
    f.save_ssh("caf\u{e9}", "").await;
    assert_eq!(f.refused("w1", Target::default(), std::slice::from_ref(&composed)).await, invalid);
    // A global connection takes a global configuration only, as its save does.
    let global = item(&f.save(connection("global", "db.internal", SslMode::Require, "")).await.id);
    let own = item(&f.save(connection("own", "db.internal", SslMode::Require, "w1")).await.id);
    assert_eq!(f.refused("w1", global.clone(), &[("ssh_config", text("mine"))]).await, invalid);
    assert_eq!(f.refused("w1", global, &[("ssh_config", text("bastion"))]).await, None);
    assert_eq!(f.refused("w1", own, &[("ssh_config", text("mine"))]).await, None);
    let mut draft = connection("wrong", "db.internal", SslMode::Require, "");
    draft.settings.ssh_config_id = mine;
    assert!(f.try_save(draft).await.is_err());
    f.host.stop().await;
}
