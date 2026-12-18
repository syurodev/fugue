//! Vendor accounts over the Host API (FUG-390): the plain values the UI receives, their mapping from the
//! protobuf messages and from the JSON of the `quota` and `login` topics, and the typed calls of
//! `AccountService`. Ported from `desktop/src/renderer/data/accountsMappers.ts` and `accountsActions.ts`.
//! The wording of an error is the store's job: this file reduces a failure to a code.

use serde::Deserialize;
use zeroize::{Zeroize, Zeroizing};

use super::client::HostClient;
use super::error::LinkError;
use super::methods::{CANCEL_LOGIN_RPC, CHECK_ACCOUNTS_RPC, LIST_ACCOUNTS_RPC, START_LOGIN_RPC, SUBMIT_LOGIN_CODE_RPC};
use super::pb::accounts as pb;
use super::pb::host::subscribe_response::Kind;
use super::pb::host::SubscribeResponse;
use super::pb::vendors::Vendor;

const EVENT_QUOTA_ACCOUNT_CHANGED: &str = "quota.account_changed";
const EVENT_LOGIN_PROGRESS: &str = "login.progress";

/// One quota window a vendor reports. `utilization` is a fraction in [0, 1].
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct QuotaWindow {
    pub name: String,
    pub utilization: f64,
    pub resets_at: String,
    pub status: String,
    pub group: String,
    pub label: String,
}

/// A vendor's default account as the host last observed it. It never carries an identity or a credential.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Account {
    pub vendor: String,
    pub state: String,
    pub paused_until: String,
    pub login: String,
    pub quota_known: bool,
    pub quota_gate: f64,
    pub windows: Vec<QuotaWindow>,
    pub updated_at: String,
    pub cli: String,
    pub checked_at: String,
    pub check_failed: bool,
    pub check_outcome: String,
    pub extra_accounts_ignored: String,
}

/// One login progress snapshot or event. `prompt` is relayed from the vendor CLI: untrusted plain text.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LoginProgress {
    pub vendor: String,
    pub login_id: String,
    pub state: String,
    pub prompt: String,
}

/// Why an accounts call failed, reduced to a code: the host's public code, else the Connect status code,
/// `unavailable` for a lost connection, empty for anything else. The host's message is never kept.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RpcFailure {
    pub code: String,
}

impl From<LinkError> for RpcFailure {
    fn from(error: LinkError) -> Self {
        let code = match error {
            LinkError::Unavailable => "unavailable".to_owned(),
            LinkError::Refused(host) => host.public_code().map_or_else(|| host.code.clone(), str::to_owned),
            LinkError::RequestTooLarge(_) => "invalid_argument".to_owned(),
            _ => String::new(),
        };
        Self { code }
    }
}

/// A pasted login code. It has no `Debug` text, no `Clone`, and is overwritten when dropped, so it cannot
/// reach a log or outlive the call that sends it.
pub struct LoginCode(Zeroizing<String>);

impl LoginCode {
    /// Takes the typed text and trims it in place, so no untrimmed copy is left behind.
    pub fn new(code: String) -> Self {
        let mut code = Zeroizing::new(code);
        let end = code.trim_end().len();
        code.truncate(end);
        let start = code.len() - code.trim_start().len();
        code.drain(..start);
        Self(code)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The host's rule (`validateLoginCode`): 1 to 1024 printable ASCII characters. Says nothing of the text.
    pub fn is_valid(&self) -> bool {
        (1..=LOGIN_CODE_MAX_BYTES).contains(&self.0.len()) && self.0.bytes().all(|b| (0x20..=0x7e).contains(&b))
    }
}

const LOGIN_CODE_MAX_BYTES: usize = 1024;

/// Overwrites the code of a request when it is dropped, also when the task that holds it is dropped midway.
struct WipeOnDrop(pb::SubmitLoginCodeRequest);

impl Drop for WipeOnDrop {
    fn drop(&mut self) {
        self.0.code.zeroize();
    }
}

impl std::fmt::Debug for pb::SubmitLoginCodeRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubmitLoginCodeRequest")
            .field("command_id", &self.command_id)
            .field("login_id", &self.login_id)
            .field("code", &"redacted")
            .finish()
    }
}

impl std::fmt::Debug for LoginCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LoginCode(redacted)")
    }
}

/// The vendor ids the host's JSON uses and the Electron client's strings: `claude`, `codex`, `agy`.
fn vendor_name(vendor: i32) -> &'static str {
    match Vendor::try_from(vendor) {
        Ok(Vendor::Claude) => "claude",
        Ok(Vendor::Codex) => "codex",
        Ok(Vendor::Agy) => "agy",
        _ => "",
    }
}

fn vendor_of(name: &str) -> Vendor {
    match name {
        "claude" => Vendor::Claude,
        "codex" => Vendor::Codex,
        "agy" => Vendor::Agy,
        _ => Vendor::Unspecified,
    }
}

impl From<pb::Account> for Account {
    fn from(a: pb::Account) -> Self {
        Self {
            vendor: vendor_name(a.vendor).to_owned(),
            state: a.state,
            paused_until: a.paused_until,
            login: a.login,
            quota_known: a.quota_known,
            quota_gate: a.quota_gate,
            windows: a
                .windows
                .into_iter()
                .map(|w| QuotaWindow {
                    name: w.name,
                    utilization: w.utilization,
                    resets_at: w.resets_at,
                    status: w.status,
                    group: w.group,
                    label: w.label,
                })
                .collect(),
            updated_at: a.updated_at,
            cli: a.cli,
            checked_at: a.checked_at,
            check_failed: a.check_failed,
            check_outcome: a.check_outcome,
            extra_accounts_ignored: a.extra_accounts_ignored,
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct QuotaSnapshot {
    accounts: Vec<Account>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct LoginSnapshot {
    logins: Vec<LoginProgress>,
}

/// A change to the accounts, from a topic or from an answer to a call.
#[derive(Debug)]
pub enum AccountsUpdate {
    /// The full list, from the `quota` snapshot or `ListAccounts` (empty incarnation).
    Snapshot {
        incarnation: String,
        accounts: Vec<Account>,
    },
    Changed(Account),
    LoginSnapshot {
        incarnation: String,
        logins: Vec<LoginProgress>,
    },
    Progress(LoginProgress),
    Listed(Result<Vec<Account>, RpcFailure>),
    Checked {
        vendors: Vec<String>,
        result: Result<Vec<Account>, RpcFailure>,
    },
    LoginStarted {
        vendor: String,
        result: Result<String, RpcFailure>,
    },
    LoginCancelled {
        vendor: String,
        result: Result<(), RpcFailure>,
    },
    CodeSubmitted {
        vendor: String,
        login_id: String,
        result: Result<(), RpcFailure>,
    },
}

/// A `quota` topic message as an update; `None` for what the client does not read or cannot decode.
pub fn quota_change(message: SubscribeResponse) -> Option<AccountsUpdate> {
    match message.kind? {
        Kind::Snapshot(s) => {
            let snapshot: QuotaSnapshot = serde_json::from_slice(&s.state).ok()?;
            Some(AccountsUpdate::Snapshot { incarnation: s.incarnation_id, accounts: snapshot.accounts })
        }
        Kind::Event(e) if e.r#type == EVENT_QUOTA_ACCOUNT_CHANGED => serde_json::from_slice(&e.payload).ok().map(AccountsUpdate::Changed),
        Kind::Event(_) | Kind::End(_) => None,
    }
}

/// A `login` topic message as an update.
pub fn login_change(message: SubscribeResponse) -> Option<AccountsUpdate> {
    match message.kind? {
        Kind::Snapshot(s) => {
            let snapshot: LoginSnapshot = serde_json::from_slice(&s.state).ok()?;
            Some(AccountsUpdate::LoginSnapshot { incarnation: s.incarnation_id, logins: snapshot.logins })
        }
        Kind::Event(e) if e.r#type == EVENT_LOGIN_PROGRESS => serde_json::from_slice(&e.payload).ok().map(AccountsUpdate::Progress),
        Kind::Event(_) | Kind::End(_) => None,
    }
}

impl HostClient {
    /// The accounts as the host last observed them. It never runs a vendor CLI.
    pub async fn list_accounts(&self) -> Result<Vec<Account>, LinkError> {
        let response = self.unary(&LIST_ACCOUNTS_RPC, &pb::ListAccountsRequest {}).await?;
        Ok(response.accounts.into_iter().map(Account::from).collect())
    }

    /// Runs the vendors' CLI probes; no vendor means every vendor. Answers with the accounts after the checks.
    pub async fn check_accounts(&self, vendors: &[String]) -> Result<Vec<Account>, LinkError> {
        let request = pb::CheckAccountsRequest { vendors: vendors.iter().map(|v| vendor_of(v) as i32).collect() };
        let response = self.unary(&CHECK_ACCOUNTS_RPC, &request).await?;
        Ok(response.accounts.into_iter().map(Account::from).collect())
    }

    /// Starts the vendor CLI's own login; the progress follows on the `login` topic. Answers with the login id.
    pub async fn start_login(&self, vendor: &str) -> Result<String, LinkError> {
        let response = self.unary(&START_LOGIN_RPC, &pb::StartLoginRequest { vendor: vendor_of(vendor) as i32 }).await?;
        Ok(response.login_id)
    }

    pub async fn cancel_login(&self, vendor: &str) -> Result<(), LinkError> {
        self.unary(&CANCEL_LOGIN_RPC, &pb::CancelLoginRequest { vendor: vendor_of(vendor) as i32 }).await.map(drop)
    }

    /// Relays a pasted code to the running login. The code lives in the request only for this call.
    /// Moves the code into the request (no copy of it is left in the `LoginCode`) and overwrites the
    /// request's code when the call ends or is dropped.
    pub async fn submit_login_code(&self, command_id: &str, login_id: &str, mut code: LoginCode) -> Result<(), LinkError> {
        let request = WipeOnDrop(pb::SubmitLoginCodeRequest {
            command_id: command_id.to_owned(),
            login_id: login_id.to_owned(),
            code: std::mem::take(&mut *code.0),
        });
        drop(code);
        self.unary(&SUBMIT_LOGIN_CODE_RPC, &request.0).await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pb::host::{HostEvent, SnapshotEvent};

    fn event(kind: &str, payload: &str) -> SubscribeResponse {
        SubscribeResponse { kind: Some(Kind::Event(HostEvent { sequence: 1, r#type: kind.into(), payload: payload.as_bytes().to_vec() })) }
    }

    #[test]
    fn a_quota_snapshot_reads_snake_case_json_and_keeps_the_incarnation() {
        let state = r#"{"accounts":[{"vendor":"claude","state":"ok","quota_known":true,"quota_gate":0.9,
            "windows":[{"name":"five_hour","utilization":0.5,"resets_at":"2026-12-18T10:00:00Z","status":"allowed"}]}]}"#;
        let message = SubscribeResponse {
            kind: Some(Kind::Snapshot(SnapshotEvent { incarnation_id: "inc".into(), sequence: 4, state: state.as_bytes().to_vec() })),
        };
        let Some(AccountsUpdate::Snapshot { incarnation, accounts }) = quota_change(message) else { panic!("not a snapshot") };
        assert_eq!(incarnation, "inc");
        assert_eq!(accounts[0].windows[0].name, "five_hour");
        assert!((accounts[0].quota_gate - 0.9).abs() < 1e-9);
        assert_eq!(accounts[0].cli, "");
    }

    #[test]
    fn events_read_by_type_and_a_bad_payload_is_ignored() {
        assert!(
            matches!(quota_change(event("quota.account_changed", r#"{"vendor":"codex"}"#)), Some(AccountsUpdate::Changed(a)) if a.vendor == "codex")
        );
        assert!(quota_change(event("quota.account_changed", "not json")).is_none());
        assert!(quota_change(event("other", "{}")).is_none());
        let progress = login_change(event("login.progress", r#"{"vendor":"claude","login_id":"l1","state":"waiting","prompt":"p"}"#));
        assert!(matches!(progress, Some(AccountsUpdate::Progress(p)) if p.login_id == "l1" && p.state == "waiting"));
    }

    #[test]
    fn a_failure_is_the_public_code_then_the_connect_code() {
        use crate::pb::host::ErrorDetail;
        use crate::HostError;
        let public = LinkError::Refused(Box::new(HostError {
            code: "failed_precondition".into(),
            detail: Some(ErrorDetail { code: "login.unsupported".into(), ..Default::default() }),
        }));
        assert_eq!(RpcFailure::from(public).code, "login.unsupported");
        let plain = LinkError::Refused(Box::new(HostError { code: "not_found".into(), detail: None }));
        assert_eq!(RpcFailure::from(plain).code, "not_found");
        assert_eq!(RpcFailure::from(LinkError::Unavailable).code, "unavailable");
    }

    #[test]
    fn a_login_code_never_prints() {
        let code = LoginCode::new("secret-code".into());
        assert!(!format!("{code:?}").contains("secret"));
        let request = pb::SubmitLoginCodeRequest { command_id: "c".into(), login_id: "l".into(), code: "secret-code".into() };
        assert!(!format!("{request:?}").contains("secret"));
    }

    #[test]
    fn a_code_is_trimmed_in_place_and_checked_like_the_host_does() {
        assert!(LoginCode::new("  abc 123 \n".into()).is_valid());
        assert!(LoginCode::new("   ".into()).is_empty());
        assert!(!LoginCode::new("".into()).is_valid());
        assert!(!LoginCode::new("a\u{e9}".into()).is_valid());
        assert!(LoginCode::new("a".repeat(1024)).is_valid());
        assert!(!LoginCode::new("a".repeat(1025)).is_valid());
    }

    #[test]
    fn a_request_over_its_cap_is_an_invalid_argument() {
        assert_eq!(RpcFailure::from(LinkError::RequestTooLarge("x".into())).code, "invalid_argument");
    }
}
