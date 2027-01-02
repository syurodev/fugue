//! The screen an agent may open and fill: what the layer and the rules of a save let through, and
//! what is seen from a workspace.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use fugue_database::{
    Auth, Connection, Draft as Save, Engine, SaveInput, SaveMode, ScopeKind, Secrets, Settings, SslChoice, SslMode, MAX_COMMENT_CHARS,
};
use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::ssh::v1 as sshpb;
use fugue_uiactions::{At, Code, Draft, Invalid, Kind, Load, Refusal, Registry, Role, Status, Target, TargetError, UiModule, Value};
use fugue_vendorstore::Session;

use super::ui_module;
use crate::services::served::{Host, Setup, PASSWORD};

/// Where a connection goes: its encryption and its tunnel.
mod place;

const SCREEN: &str = "database.connection";

struct Fixture {
    host: Host,
    module: Arc<dyn UiModule>,
    sessions: AtomicU64,
}

async fn fixture() -> Fixture {
    let host = Host::start(Setup { keyring: true, ..Setup::default() }).await;
    let app = host.app().await;
    host.unlock(&app).await;
    let module = ui_module(&host.core.database, &host.core.ssh);
    Fixture { host, module, sessions: AtomicU64::new(0) }
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

fn fields(fields: &[(&str, Value)]) -> Draft {
    fields.iter().map(|(name, value)| (name.to_string(), value.clone())).collect()
}

fn item(id: &str) -> Target {
    Target::default().with("id", id)
}

/// A connection as the app saves one: global without a workspace.
fn connection(name: &str, host: &str, ssl: SslMode, workspace: &str) -> Save {
    let scope = if workspace.is_empty() { ScopeKind::Global } else { ScopeKind::Workspace };
    let text = str::to_owned;
    Save {
        settings: Settings { name: text(name), host: text(host), user: text("app"), env_label: text("dev"), ..Settings::default() },
        engine: Some(Engine::Postgres),
        auth: Some(Auth::UserPassword),
        save_mode: Some(SaveMode::Never),
        ssl_mode: SslChoice::Mode(ssl),
        scope_kind: Some(scope),
        workspace_id: text(workspace),
        ..Save::default()
    }
}

impl Fixture {
    async fn save(&self, draft: Save) -> Connection {
        self.try_save(draft).await.unwrap()
    }

    async fn try_save(&self, draft: Save) -> Result<Connection, fugue_platform::errcode::Error> {
        self.host.core.database.save(SaveInput { draft, ..SaveInput::default() }).await
    }

    /// An SSH configuration of the agent kind: global without a workspace.
    async fn save_ssh(&self, name: &str, workspace: &str) -> String {
        let scope = match workspace {
            "" => sshpb::SshScopeKind::SSH_SCOPE_KIND_GLOBAL,
            _ => sshpb::SshScopeKind::SSH_SCOPE_KIND_WORKSPACE,
        };
        let config = sshpb::SshConfig {
            name: name.to_owned(),
            host: "bastion.test".to_owned(),
            port: 22,
            user: "deploy".to_owned(),
            auth: sshpb::SshAuth::SSH_AUTH_AGENT.into(),
            save_mode: sshpb::SshSaveMode::SSH_SAVE_MODE_NEVER.into(),
            scope_kind: scope.into(),
            workspace_id: workspace.to_owned(),
            ..Default::default()
        };
        let app = self.host.app().await;
        let saved = app.save_ssh(sshpb::SaveRequest { config: config.into(), ..Default::default() }).await.unwrap();
        saved.config.into_option().unwrap().id
    }

    /// A session of its own for each request: no rate limit is met.
    async fn session(&self, workspace: &str) -> String {
        let id = format!("session-{:04}", self.sessions.fetch_add(1, Ordering::Relaxed));
        let session = Session {
            id: id.clone(),
            vendor: "claude".to_owned(),
            account_id: "default".to_owned(),
            role: "assistant".to_owned(),
            state: "ready".to_owned(),
            workspace_id: workspace.to_owned(),
            ..Session::default()
        };
        self.host.core.transcripts.records().create_session(session).await.unwrap();
        id
    }

    async fn prefill(&self, workspace: &str, target: Target, draft: &[(&str, Value)]) -> Result<Status, Refusal> {
        let session = self.session(workspace).await;
        self.host.core.ui.get().unwrap().service.prefill(&session, SCREEN, target, fields(draft)).await
    }

    /// The refusal of a prefill, `None` when every check passed: no window watches.
    async fn refused(&self, workspace: &str, target: Target, draft: &[(&str, Value)]) -> Option<(Code, String)> {
        match self.prefill(workspace, target, draft).await {
            Ok(status) => {
                assert_eq!(status, Status::NoWindow);
                None
            }
            Err(Refusal::Rule { code, field, .. }) => Some((code, field)),
            Err(other) => panic!("{other:?}"),
        }
    }

    /// The field refused as invalid on a new form of a workspace of its own.
    async fn new_form(&self, draft: &[(&str, Value)]) -> Option<String> {
        let workspace = format!("new-{}", self.sessions.load(Ordering::Relaxed));
        let refusal = self.refused(&workspace, Target::default(), draft).await;
        refusal.map(|(code, field)| {
            assert_eq!(code, Code::InvalidValue, "{field}");
            field
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_screen_registers_and_offers_only_what_a_save_knows() {
    let f = fixture().await;
    let registry = Registry::default();
    registry.register(Arc::clone(&f.module)).unwrap();
    let screens = &registry.modules()[0].screens;
    assert_eq!(screens.iter().map(|screen| screen.id).collect::<Vec<_>>(), [SCREEN]);
    let screen = &screens[0];
    assert!(screen.needs_vault);
    assert_eq!(screen.user_only, ["env_label", "color", "password", "key_password", "warn_before_prod_writes", "sensitive_columns"]);
    let with = |role: Role| screen.fields.iter().filter(|field| field.role == role).map(|field| field.name).collect::<Vec<_>>();
    assert_eq!(with(Role::Endpoint), ["engine", "host", "port", "database", "user", "ssh_config", "ssl_mode"]);
    assert_eq!(with(Role::TrustAnchor), ["ca_path", "cert_path", "key_path"]);
    assert_eq!(with(Role::None), ["name", "comment"]);
    for field in &screen.fields {
        let Kind::Enum(values) = &field.kind else { continue };
        for value in values.iter() {
            let json = serde_json::Value::String(value.to_string());
            match field.name {
                "engine" => assert!(serde_json::from_value::<Engine>(json).is_ok(), "{value}"),
                "ssl_mode" => assert!(serde_json::from_value::<SslMode>(json).is_ok(), "{value}"),
                other => panic!("{other}"),
            }
        }
    }
    f.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_is_a_connection_the_workspace_sees() {
    let f = fixture().await;
    let jump = f.save_ssh("bastion", "").await;
    let mut draft = connection("mine", "db.internal", SslMode::VerifyCa, "w1");
    draft.settings.database = "shop".to_owned();
    draft.settings.ssh_config_id = jump;
    draft.settings.ssl_ca_path = "/etc/ca.pem".to_owned();
    draft.save_mode = Some(SaveMode::Forever);
    let secrets = Secrets { password: Secret::new(b"zq7-stored-pw-4471".to_vec()), ..Secrets::default() };
    let mine = f.host.core.database.save(SaveInput { draft, secrets, ..SaveInput::default() }).await.unwrap();
    let theirs = f.save(connection("theirs", "db.internal", SslMode::Require, "w2")).await;
    let at = At { screen: SCREEN, workspace: "w1" };
    let found = f.module.resolve(at, &item(&mine.id)).await.unwrap_or_else(|error| panic!("{error:?}"));
    assert_eq!((found.target, found.load), (item(&mine.id), Load::Auto));
    let want = [
        ("ca_path", text("/etc/ca.pem")),
        ("cert_path", text("")),
        ("comment", text("")),
        ("database", text("shop")),
        ("engine", text("postgres")),
        ("host", text("db.internal")),
        ("key_path", text("")),
        ("name", text("mine")),
        ("port", Value::Int(5432)),
        ("scope", text("workspace")),
        ("ssh_config", text("bastion")),
        ("ssl_mode", text("verify-ca")),
        ("user", text("app")),
    ];
    assert_eq!(found.saved, fields(&want));
    for target in [item(&theirs.id), item("none")] {
        assert!(matches!(f.module.resolve(at, &target).await, Err(TargetError::NotVisible)));
        let refusal = f.refused("w1", target, &[("comment", text("a"))]).await;
        assert_eq!(refusal, Some((Code::TargetNotVisible, String::new())));
    }
    assert_eq!(f.refused("w1", item(&mine.id), &[("comment", text("a"))]).await, None);
    f.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_field_and_what_only_the_user_fills_are_refused() {
    let f = fixture().await;
    let refused = [
        (Code::UnknownField, ["url", "auth", "save_mode", "scope", "schema_filter", "ssh_config_id"].as_slice()),
        (Code::UserOnlyField, &["env_label", "color", "warn_before_prod_writes", "sensitive_columns"]),
        (Code::SecretField, &["password", "key_password"]),
    ];
    for (code, names) in refused {
        for name in names {
            // The name of an unknown field is the agent's own text and is not repeated.
            let field = if code == Code::UnknownField { "" } else { name };
            let refusal = f.refused("w1", Target::default(), &[(name, text("x"))]).await;
            assert_eq!(refusal, Some((code, field.to_owned())), "{name}");
        }
    }
    f.host.stop().await;
}

/// The same value in the draft of a save, for the fields a save judges.
fn with(mut draft: Save, name: &str, value: &str) -> Save {
    let settings = &mut draft.settings;
    let place = match name {
        "name" => &mut settings.name,
        "host" => &mut settings.host,
        "database" => &mut settings.database,
        "user" => &mut settings.user,
        "ca_path" => &mut settings.ssl_ca_path,
        "cert_path" => &mut settings.ssl_cert_path,
        "key_path" => &mut settings.ssl_key_path,
        "comment" => &mut settings.comment,
        other => panic!("{other}"),
    };
    *place = value.to_owned();
    draft
}

#[tokio::test(flavor = "multi_thread")]
async fn every_field_refuses_its_bad_value_and_a_save_refuses_it_too() {
    let f = fixture().await;
    let (long_name, long_comment) = ("n".repeat(101), "c".repeat(MAX_COMMENT_CHARS + 1));
    let both_judge = [
        ("name", ""),
        ("name", " padded "),
        ("name", long_name.as_str()),
        ("host", ""),
        ("host", "-oProxy"),
        ("host", "two words"),
        ("host", "a:b"),
        ("user", ""),
        ("ca_path", "relative/ca"),
        ("cert_path", "relative/cert"),
        ("key_path", "relative/key"),
        ("comment", long_comment.as_str()),
    ];
    for (name, value) in both_judge {
        assert_eq!(f.new_form(&[(name, text(value))]).await.as_deref(), Some(name), "{name} {value:?}");
        let mut draft = connection("web", "db.internal", SslMode::Require, "");
        // A client certificate and key go together, so that the bad one is what is judged.
        (draft.settings.ssl_cert_path, draft.settings.ssl_key_path) = ("/c".to_owned(), "/k".to_owned());
        assert!(f.try_save(with(draft, name, value)).await.is_err(), "a save took {name} {value:?}");
    }
    // Refused by the rules of the layer before the module is asked.
    let by_kind = [
        ("engine", text("oracle")),
        ("host", text("münchen.test")),
        ("port", Value::Int(0)),
        ("port", Value::Int(65536)),
        ("port", text("5432x")),
        ("database", text("a\nb")),
        ("user", text("a\u{202e}b")),
        ("ssh_config", text("")),
        ("ssl_mode", text("prefer")),
        ("ssl_mode", text("")),
        ("ca_path", text("")),
        ("comment", text("two\nlines")),
    ];
    for (name, value) in by_kind {
        assert_eq!(f.new_form(&[(name, value)]).await.as_deref(), Some(name), "{name}");
    }
    let (host, ident, path) = ("h".repeat(254), "d".repeat(129), format!("/{}", "p".repeat(4096)));
    for (name, value) in [("host", &host), ("database", &ident), ("user", &ident), ("key_path", &path)] {
        let refusal = f.refused("w-long", Target::default(), &[(name, text(value))]).await;
        assert_eq!(refusal, Some((Code::TooLarge, name.to_owned())), "{name}");
    }
    // What is at the edge passes, and the save takes it.
    let (name, comment) = ("é".repeat(100), "é".repeat(MAX_COMMENT_CHARS));
    let edge = [("name", text(&name)), ("comment", text(&comment)), ("port", Value::Int(65535)), ("database", text(""))];
    assert_eq!(f.new_form(&edge).await, None);
    let local = [("port", Value::Int(1)), ("host", text("::1")), ("ssl_mode", text("require")), ("ca_path", text("~/ca.pem"))];
    assert_eq!(f.new_form(&local).await, None);
    let mut draft = connection(&name, "db.internal", SslMode::Require, "");
    (draft.settings.comment, draft.port) = (comment, 65535);
    f.save(draft).await;
    f.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_certificate_and_its_key_go_together() {
    let f = fixture().await;
    let (cert, key) = (("cert_path", text("/c.pem")), ("key_path", text("/k.pem")));
    assert_eq!(f.new_form(std::slice::from_ref(&cert)).await.as_deref(), Some("key_path"));
    assert_eq!(f.new_form(std::slice::from_ref(&key)).await.as_deref(), Some("cert_path"));
    assert_eq!(f.new_form(&[cert.clone(), key]).await, None);
    let mut draft = connection("web", "db.internal", SslMode::Require, "");
    (draft.settings.ssl_cert_path, draft.settings.ssl_key_path) = ("/old.pem".to_owned(), "/old.key".to_owned());
    let saved = f.save(draft).await;
    // The other half is the saved one.
    assert_eq!(f.refused("w1", item(&saved.id), &[cert]).await, None);
    f.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_vault_shows_and_fills_nothing() {
    let f = fixture().await;
    let saved = item(&f.save(connection("web", "db.internal", SslMode::Require, "")).await.id);
    let session = f.session("w1").await;
    let service = &f.host.core.ui.get().unwrap().service;
    f.host.core.vault.lock();
    let opened = service.open(&session, SCREEN, saved.clone(), None).await;
    assert!(matches!(opened, Err(Refusal::Rule { code: Code::VaultLocked, .. })), "{opened:?}");
    let filled = f.refused("w1", Target::default(), &[("comment", text("a"))]).await;
    assert_eq!(filled.map(|(code, _)| code), Some(Code::VaultLocked));
    // The module reads nothing either, should the vault lock after the layer looked.
    let at = At { screen: SCREEN, workspace: "w1" };
    assert!(matches!(f.module.resolve(at, &saved).await, Err(TargetError::Failed(_))));
    let checked = f.module.check(at, &fields(&[("ssh_config", text("bastion"))]), &Draft::new()).await;
    assert!(matches!(checked, Err(Invalid::Failed(_))));
    f.host.core.vault.unlock(Secret::new(PASSWORD.into())).await.unwrap();
    assert_eq!(service.open(&session, SCREEN, saved, None).await.unwrap(), Status::NoWindow);
    f.host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_audit_holds_names_and_no_value() {
    let f = fixture().await;
    let sent = [("name", text("payroll")), ("host", text("db.payroll.test")), ("user", text("payroll_rw"))];
    assert_eq!(f.refused("w1", Target::default(), &sent).await, None);
    assert!(f.refused("w1", Target::default(), &[("comment", text("payroll\nsecond"))]).await.is_some());
    assert!(f.refused("w1", Target::default(), &[("payroll_field", text("payroll"))]).await.is_some());
    let log = f.host.log();
    for line in [
        "workspace=w1 screen=database.connection verb=prefill fields=name,host,user result=no_window",
        "screen=database.connection verb=prefill fields=comment result=invalid_value",
        "screen=database.connection verb=prefill fields= result=unknown_field",
    ] {
        assert!(log.contains(line), "{line}: {log}");
    }
    assert!(!log.contains("payroll"), "{log}");
    f.host.stop().await;
}
