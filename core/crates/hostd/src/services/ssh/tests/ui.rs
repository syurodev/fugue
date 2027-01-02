//! The screen an agent may open and fill: the rules of a save, and what is seen from a workspace.

use fugue_uiactions::{At, Draft, Invalid, Load, Registry, Target, TargetError, Value};

use super::super::ui::ui_module;
use super::*;

fn at(workspace: &str) -> At<'_> {
    At { screen: "ssh.config", workspace }
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

fn fields(fields: &[(&str, Value)]) -> Draft {
    fields.iter().map(|(name, value)| (name.to_string(), value.clone())).collect()
}

/// The field the check of the screen refuses, `None` for a draft it takes.
async fn refused(fixture: &Fixture, draft: &[(&str, Value)], saved: &Draft) -> Option<&'static str> {
    match ui_module(&fixture.ssh).check(at(WORKSPACE), &fields(draft), saved).await {
        Ok(()) => None,
        Err(Invalid::Field(name)) => Some(name),
        Err(other) => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn the_screen_registers_and_offers_only_what_a_save_knows() {
    let f = Fixture::new().await;
    let registry = Registry::default();
    registry.register(ui_module(&f.ssh)).unwrap();
    let screen = &registry.modules()[0].screens[0];
    assert!(screen.needs_vault && screen.user_only == ["passphrase", "password"]);
    for field in &screen.fields {
        let fugue_uiactions::Kind::Enum(values) = &field.kind else { continue };
        for value in values.iter() {
            let json = serde_json::Value::String(value.to_string());
            match field.name {
                "auth" => assert!(serde_json::from_value::<Auth>(json).is_ok(), "{value}"),
                "save_mode" => assert!(!matches!(serde_json::from_value::<SaveMode>(json), Ok(SaveMode::Forever) | Err(_)), "{value}"),
                _ => assert_eq!((field.name, *value), ("scope", "Workspace")),
            }
        }
    }
    let decides: Vec<&str> =
        screen.fields.iter().filter(|field| field.role == fugue_uiactions::Role::Endpoint).map(|field| field.name).collect();
    assert_eq!(decides, ["host", "port", "user", "auth", "key_path", "proxy_jump"]);
}

#[tokio::test]
async fn a_target_is_a_configuration_the_workspace_sees() {
    let f = Fixture::new().await;
    let config = f.save(in_workspace("mine", WORKSPACE)).await.unwrap();
    let module = ui_module(&f.ssh);
    let target = Target::default().with("id", &config.id);
    let found = module.resolve(at(WORKSPACE), &target).await.unwrap();
    assert_eq!((found.target, found.load), (target.clone(), Load::Auto));
    let shown: Vec<_> = ["name", "host", "user", "auth", "scope"].map(|name| found.saved[name].clone()).into();
    assert_eq!(shown, ["mine", "host.test", "deploy", "PASSWORD", "Workspace"].map(text));
    assert_eq!(found.saved["port"], Value::Int(22));
    for (workspace, target) in [("another", target), (WORKSPACE, Target::default().with("id", "none"))] {
        assert!(matches!(module.resolve(at(workspace), &target).await, Err(TargetError::NotVisible)), "{workspace}");
    }
}

#[tokio::test]
async fn uia_e05_a_draft_is_judged_by_the_rules_of_a_save() {
    let f = Fixture::new().await;
    let none = Draft::new();
    for (name, value) in [("name", " padded "), ("host", "-oProxy"), ("user", "two words"), ("key_path", "relative/key")] {
        assert_eq!(refused(&f, &[(name, text(value))], &none).await, Some(name), "{value}");
    }
    let good = [("name", text("web")), ("host", text("::1")), ("user", text("deploy")), ("key_path", text("~/.ssh/id"))];
    assert_eq!(refused(&f, &good, &none).await, None);
    // A key path belongs to key file authentication, sent now or saved.
    let key = ("key_path", text("~/.ssh/id"));
    assert_eq!(refused(&f, &[key.clone(), ("auth", text("AGENT"))], &none).await, Some("key_path"));
    assert_eq!(refused(&f, std::slice::from_ref(&key), &fields(&[("auth", text("PASSWORD"))])).await, Some("key_path"));
    assert_eq!(refused(&f, &[key.clone(), ("auth", text("KEY_FILE"))], &fields(&[("auth", text("AGENT"))])).await, None);
}

#[tokio::test]
async fn a_jump_is_one_visible_configuration_without_a_jump_of_its_own() {
    let f = Fixture::new().await;
    let jump = f.save(draft("jump")).await.unwrap();
    let mut through = draft("through");
    through.proxy_jump_id = jump.id;
    f.save(through).await.unwrap();
    f.save(in_workspace("hidden", "another")).await.unwrap();
    f.save(draft("twice")).await.unwrap();
    f.save(in_workspace("twice", WORKSPACE)).await.unwrap();
    let none = Draft::new();
    assert_eq!(refused(&f, &[("proxy_jump", text("jump"))], &none).await, None);
    for name in ["missing", "hidden", "through", "twice"] {
        assert_eq!(refused(&f, &[("proxy_jump", text(name))], &none).await, Some("proxy_jump"), "{name}");
    }
    // A name is compared in the form a sent value has; two that look the same are ambiguous.
    f.save(draft("cafe\u{301}")).await.unwrap();
    let composed = [("proxy_jump", text("caf\u{e9}"))];
    assert_eq!(refused(&f, &composed, &none).await, None);
    f.save(draft("caf\u{e9}")).await.unwrap();
    assert_eq!(refused(&f, &composed, &none).await, Some("proxy_jump"));
    f.vault.lock();
    let locked = ui_module(&f.ssh).check(at(WORKSPACE), &fields(&[("proxy_jump", text("jump"))]), &none).await;
    assert!(matches!(locked, Err(Invalid::Failed(_))));
}
