//! Where a connection goes: its encryption by the place, and the SSH configuration of a tunnel.

use fugue_database::SslMode;
use fugue_uiactions::{Code, Target, Value};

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
    assert_eq!(f.new_form(&[host("db.internal"), tunnel]).await, None);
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
