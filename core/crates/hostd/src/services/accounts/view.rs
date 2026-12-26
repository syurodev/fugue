//! One account as the API and the `quota` topic show it, field for field as the Go host writes it.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_platform::clock::rfc3339_utc;
use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::accounts::v1 as pb;
use fugue_vendor_contract::{Account, AccountState, QUOTA_GATE_THRESHOLD};
use serde::{Serialize, Serializer};

use super::vendor_of;

/// Go writes a whole number without a fraction.
fn number<S: Serializer>(value: &f64, out: S) -> Result<S::Ok, S::Error> {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        out.serialize_i64(*value as i64)
    } else {
        out.serialize_f64(*value)
    }
}

/// To the second, as Go's `time.RFC3339`; empty for none.
fn stamp(time: Option<SystemTime>) -> String {
    let seconds = |time: SystemTime| time.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    time.map_or_else(String::new, |time| rfc3339_utc(UNIX_EPOCH + Duration::from_secs(seconds(time))))
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Serialize)]
struct WindowView<'a> {
    name: &'a str,
    #[serde(serialize_with = "number")]
    utilization: f64,
    #[serde(skip_serializing_if = "String::is_empty")]
    resets_at: String,
    #[serde(skip_serializing_if = "str::is_empty")]
    status: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    group: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    label: &'a str,
}

#[derive(Serialize)]
pub(super) struct View<'a> {
    vendor: &'a str,
    state: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    paused_until: String,
    login: &'static str,
    quota_known: bool,
    #[serde(serialize_with = "number")]
    quota_gate: f64,
    windows: Vec<WindowView<'a>>,
    #[serde(skip_serializing_if = "String::is_empty")]
    updated_at: String,
    cli: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    checked_at: String,
    #[serde(skip_serializing_if = "is_false")]
    check_failed: bool,
    #[serde(skip_serializing_if = "str::is_empty")]
    check_outcome: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    extra_accounts_ignored: &'static str,
}

impl<'a> View<'a> {
    pub(super) fn of(account: &'a Account) -> Self {
        let windows = account
            .windows
            .iter()
            .map(|w| WindowView {
                name: &w.name,
                utilization: w.utilization,
                resets_at: stamp(w.resets_at),
                status: &w.status,
                group: &w.group,
                label: &w.label,
            })
            .collect();
        Self {
            vendor: &account.vendor,
            state: account.state.as_str(),
            paused_until: stamp(account.paused_until.filter(|_| account.state == AccountState::Paused)),
            login: account.login.as_str(),
            quota_known: account.quota_known,
            quota_gate: QUOTA_GATE_THRESHOLD,
            windows,
            updated_at: stamp(account.updated_at),
            cli: account.cli.as_str(),
            checked_at: stamp(account.checked_at),
            check_failed: account.check_failed,
            check_outcome: account.check_outcome.as_str(),
            extra_accounts_ignored: account.extra_accounts_ignored,
        }
    }
}

pub(super) fn wire(account: &Account) -> pb::Account {
    let view = View::of(account);
    let windows = view
        .windows
        .into_iter()
        .map(|w| pb::QuotaWindow {
            name: w.name.to_owned(),
            utilization: w.utilization,
            resets_at: w.resets_at,
            status: w.status.to_owned(),
            group: w.group.to_owned(),
            label: w.label.to_owned(),
            ..Default::default()
        })
        .collect();
    pb::Account {
        vendor: vendor_of(view.vendor).into(),
        state: view.state.to_owned(),
        paused_until: view.paused_until,
        login: view.login.to_owned(),
        quota_known: view.quota_known,
        windows,
        updated_at: view.updated_at,
        quota_gate: view.quota_gate,
        cli: view.cli.to_owned(),
        checked_at: view.checked_at,
        check_failed: view.check_failed,
        check_outcome: view.check_outcome.to_owned(),
        extra_accounts_ignored: view.extra_accounts_ignored.to_owned(),
        ..Default::default()
    }
}

/// The `quota` topic's snapshot.
pub(super) fn snapshot(accounts: &[Account]) -> Result<Vec<u8>, Error> {
    #[derive(Serialize)]
    struct Wire<'a> {
        accounts: Vec<View<'a>>,
    }
    go_json(&Wire { accounts: accounts.iter().map(View::of).collect() })
}

pub(super) fn go_json(value: &impl Serialize) -> Result<Vec<u8>, Error> {
    let json = serde_json::to_vec(value).map_err(|e| Error::wrap(Code::Internal, "marshal an account event", e))?;
    Ok(go_escape(json))
}

/// `json` with the characters Go's encoder escapes and serde's does not. Outside strings JSON is
/// ASCII punctuation, so every one of these is inside one.
pub(super) fn go_escape(json: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(json.len());
    let mut rest = json.as_slice();
    while let Some((&byte, after)) = rest.split_first() {
        let (escaped, taken): (&[u8], usize) = match rest {
            [b'<', ..] => (b"\\u003c", 1),
            [b'>', ..] => (b"\\u003e", 1),
            [b'&', ..] => (b"\\u0026", 1),
            [0xe2, 0x80, 0xa8, ..] => (b"\\u2028", 3),
            [0xe2, 0x80, 0xa9, ..] => (b"\\u2029", 3),
            _ => {
                out.push(byte);
                rest = after;
                continue;
            }
        };
        out.extend_from_slice(escaped);
        rest = &rest[taken..];
    }
    out
}

#[cfg(test)]
mod tests {
    use fugue_vendor_contract::Window;

    use super::*;

    #[test]
    fn an_account_is_written_as_the_go_host_writes_it() {
        let at = UNIX_EPOCH + Duration::from_millis(1_793_613_600_500);
        let account = Account {
            vendor: "claude".to_owned(),
            id: "default".to_owned(),
            state: AccountState::Paused,
            paused_until: Some(at),
            quota_known: true,
            windows: vec![Window { name: "5h<&>".to_owned(), utilization: 1.0, resets_at: Some(at), ..Default::default() }],
            updated_at: Some(at),
            ..Default::default()
        };
        assert_eq!(
            String::from_utf8(go_json(&View::of(&account)).unwrap()).unwrap(),
            concat!(
                r#"{"vendor":"claude","state":"paused","paused_until":"2026-11-02T10:00:00Z","login":"unknown","quota_known":true,"#,
                r#""quota_gate":0.85,"windows":[{"name":"5h\u003c\u0026\u003e","utilization":1,"resets_at":"2026-11-02T10:00:00Z"}],"#,
                r#""updated_at":"2026-11-02T10:00:00Z","cli":"unknown"}"#
            )
        );
        let none = Account { vendor: "claude".to_owned(), ..Default::default() };
        assert_eq!(
            String::from_utf8(go_json(&View::of(&none)).unwrap()).unwrap(),
            r#"{"vendor":"claude","state":"unknown","login":"unknown","quota_known":false,"quota_gate":0.85,"windows":[],"cli":"unknown"}"#
        );
    }

    #[test]
    fn line_separators_are_escaped_and_other_text_is_left() {
        let out = go_escape("\"a\u{2028}b\u{2029}é‰\"".as_bytes().to_vec());
        assert_eq!(String::from_utf8(out).unwrap(), "\"a\\u2028b\\u2029é‰\"");
    }
}
