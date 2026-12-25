//! System frames shown as notices. The text is written here; the only vendor text shown is an
//! informational or notification banner, cleaned first. A frame of an unexpected shape stays an
//! unsupported notice.

use fugue_transcript::{Content, Metadata, NoticeContent, NoticeMetadata};
use fugue_vendor_contract::{sanitize_title_masked, Observation};

use super::{records, updates, Frame, Normalizer, INFO, WARNING};
use crate::limits::{prefix, MAX_PUBLISHED};
use crate::redact::mask;
use crate::wire::{Obj, Read};

const RETRY_TEXT: &str = "Claude is retrying the request";
const MAX_LINK_BYTES: usize = 2048;

/// `[A-Za-z0-9][A-Za-z0-9._:\[\]-]{0,79}`: a plain model identifier.
fn model_id(id: &str) -> bool {
    id.len() <= 80
        && id.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:[]-".contains(&b))
}

/// Two to six path segments of `[A-Za-z0-9_.-]`.
fn repository(repo: &str) -> bool {
    let segments = repo.split('/').count();
    (2..=6).contains(&segments)
        && repo.len() <= MAX_LINK_BYTES
        && repo.split('/').all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)))
}

/// The vendor URL only when it is a plain https address: an ASCII host with an optional port, no
/// user info, printable ASCII after it and complete percent escapes.
fn safe_link(raw: &str) -> String {
    let plain = |b: u8| b.is_ascii_graphic() && !b"\\<>\"{}|^`".contains(&b);
    let scheme = raw.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"));
    let Some(rest) = raw.get(8..).filter(|_| scheme && raw.len() <= MAX_LINK_BYTES) else {
        return String::new();
    };
    let (host, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let (name, port) = host.split_once(':').unwrap_or((host, ""));
    let host_ok = !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
        && port.bytes().all(|b| b.is_ascii_digit());
    let escapes_ok = path.split('%').skip(1).all(|after| after.len() >= 2 && after.bytes().take(2).all(|b| b.is_ascii_hexdigit()));
    if host_ok && escapes_ok && path.bytes().all(plain) {
        format!("https://{rest}")
    } else {
        String::new()
    }
}

fn verb(action: &str) -> (&'static str, &'static str) {
    match action {
        "created" => ("Opened", ""),
        "edited" => ("Edited", ""),
        "merged" => ("Merged", ""),
        "commented" => ("Commented on", ""),
        "closed" => ("Closed", ""),
        "reopened" => ("Reopened", ""),
        "ready" => ("Marked", " ready for review"),
        "draft" => ("Marked", " as draft"),
        "auto-merge-enabled" => ("Enabled auto-merge on", ""),
        "auto-merge-disabled" => ("Disabled auto-merge on", ""),
        "pushed" => ("Pushed to", ""),
        "checked-out" => ("Checked out", ""),
        "started" => ("Started", ""),
        _ => ("Published", ""),
    }
}

fn noun(provider: &str) -> &'static str {
    match provider {
        "github" | "github-enterprise" | "bitbucket" => "pull request",
        "gitlab" => "merge request",
        _ => "change",
    }
}

struct Change {
    provider: String,
    url: String,
    repo: String,
    number: String,
    action: String,
}

fn change(body: &Obj<'_>) -> Read<Change> {
    Ok(Change {
        provider: body.str("provider")?,
        url: body.str("url")?,
        repo: body.str("repo")?,
        number: body.str("identifier")?,
        action: body.str("action")?,
    })
}

impl Normalizer {
    /// A repeat of the same repository, number and action in one turn adds no second row.
    pub(super) fn code_change(&mut self, frame: &Frame<'_>) -> Observation {
        let change = match change(&frame.body) {
            Ok(c) if repository(&c.repo) && (1..=12).contains(&c.number.len()) && c.number.bytes().all(|b| b.is_ascii_digit()) => c,
            _ => return self.unsupported(&frame.env, "system/code_change_published"),
        };
        let turn = self.current_turn();
        if self.published_turn != turn {
            self.published.clear();
            self.published_turn = turn;
        }
        let (lead, tail) = verb(&change.action);
        let key = format!("{}\0{}\0{}", change.repo, change.number, prefix(&change.action, 64));
        if self.published.len() >= MAX_PUBLISHED || !self.published.insert(key) {
            return Observation::default();
        }
        let content = NoticeContent {
            text: format!("{lead} {} {} #{}{tail}", noun(&change.provider), change.repo, change.number),
            link: safe_link(&change.url),
            ..NoticeContent::default()
        };
        records(vec![self.notice(&frame.env, INFO, "code_change_published", content)])
    }

    pub(super) fn informational(&mut self, frame: &Frame<'_>) -> Observation {
        let body = &frame.body;
        let read = body.str("level").and_then(|level| Ok((level, body.str("content")?)));
        let Ok((level, content)) = read else { return self.unsupported(&frame.env, "system/informational") };
        let (level, fallback) = match level.as_str() {
            "warning" => (WARNING, "Claude reported a warning"),
            "suggestion" => (INFO, "Claude has a suggestion"),
            _ => (INFO, ""),
        };
        let mut text = crate::vendor_text::sanitize(self.redactor.as_ref(), &content);
        if text.is_empty() {
            fallback.clone_into(&mut text);
        }
        if text.is_empty() {
            return Observation::default();
        }
        self.system_notice(&frame.env, level, "vendor_informational", text)
    }

    pub(super) fn notification(&mut self, frame: &Frame<'_>) -> Observation {
        let Ok(text) = frame.body.str("text") else { return self.unsupported(&frame.env, "system/notification") };
        let text = crate::vendor_text::sanitize(self.redactor.as_ref(), &text);
        if text.is_empty() {
            return Observation::default();
        }
        self.system_notice(&frame.env, INFO, "vendor_notification", text)
    }

    /// Only the two model identifiers are carried, and only when they are plain ones.
    pub(super) fn refusal_fallback(&mut self, frame: &Frame<'_>) -> Observation {
        let body = &frame.body;
        let read = || -> Read<_> { Ok((body.str("original_model")?, body.str("fallback_model")?, body.str("scope")?)) };
        let Ok((from, to, scope)) = read() else { return self.unsupported(&frame.env, "system/model_refusal_fallback") };
        let mut text = if model_id(&from) && model_id(&to) {
            format!("{from} declined the request; retried on {to}")
        } else {
            "Claude declined the request and retried on a fallback model".to_owned()
        };
        if scope == "local" {
            text.push_str(" (this response only)");
        }
        self.system_notice(&frame.env, WARNING, "model_refusal_fallback", text)
    }

    /// Only a failed install, with no plugin name and no error text.
    pub(super) fn plugin_install(&mut self, frame: &Frame<'_>) -> Observation {
        match frame.body.str("status").ok().as_deref() {
            Some("failed") => self.system_notice(&frame.env, WARNING, "plugin_install_failed", "A Claude plugin failed to install"),
            Some(_) => Observation::default(),
            None => self.unsupported(&frame.env, "system/plugin_install"),
        }
    }

    pub(super) fn writes_lost(&mut self, frame: &Frame<'_>) -> Observation {
        let body = &frame.body;
        let read = body.str("error_code").and_then(|code| Ok((code, body.strings("lost")?.unwrap_or_default())));
        let Ok((code, lost)) = read else { return self.unsupported(&frame.env, "system/session_writes_lost") };
        let has = |what: &str| lost.iter().any(|l| l == what);
        let what = match (has("transcript"), has("global_config")) {
            (true, true) => "the session transcript and its settings",
            (true, false) => "the session transcript",
            (false, true) => "its settings",
            (false, false) => "session data",
        };
        let why = match code.to_uppercase().as_str() {
            "ENOSPC" => ": the disk is full",
            "EDQUOT" => ": the disk quota is used up",
            _ => "",
        };
        self.system_notice(&frame.env, WARNING, "session_writes_lost", format!("Claude could not save {what}{why}"))
    }

    /// One notice per session counts the retries; only the HTTP status number reaches it.
    pub(super) fn api_retry(&mut self, frame: &Frame<'_>) -> Observation {
        let body = &frame.body;
        let read = || -> Read<_> {
            body.str("error")?;
            body.opt_int("attempt")?;
            body.opt_int("max_retries")?;
            body.opt_int("error_status")
        };
        let Ok(status) = read() else { return self.unsupported(&frame.env, "system/api_retry") };
        self.activity.name = "retrying".to_owned();
        let mut text = RETRY_TEXT.to_owned();
        if let Some(status) = status.filter(|s| *s > 0) {
            text = format!("{text} (HTTP {status})");
        }
        if let Some((item, count)) = &mut self.retry {
            *count += 1;
            let text = format!("{text} \u{d7}{count}");
            return updates(vec![super::revise(item, |next| next.content = Some(super::notice_text(text)))]);
        }
        let content = NoticeContent { text, ..NoticeContent::default() };
        let item = self.notice(&frame.env, WARNING, "api_retry", content);
        if !item.turn_id.is_empty() {
            self.retry = Some((item.clone(), 1));
        }
        records(vec![item])
    }

    pub(super) fn title_changed(&mut self, frame: &Frame<'_>) -> Observation {
        let Ok(title) = frame.body.str("title") else { return self.unsupported(&frame.env, "system/session_title_changed") };
        let title = sanitize_title_masked(&title, |mut line| {
            mask(self.redactor.as_ref(), &mut line);
            line
        });
        Observation { title, ..Observation::default() }
    }

    /// A finished, failed sign-in is one warning until a frame without an error ends it. The
    /// progress lines and the error string hold addresses, codes and vendor text: never read into
    /// the transcript.
    pub(super) fn auth_status(&mut self, frame: &Frame<'_>) -> Observation {
        let body = &frame.body;
        let read = body.bool("isAuthenticating").and_then(|busy| Ok((busy, body.str("error")?)));
        let Ok((busy, error)) = read else { return self.unsupported(&frame.env, "auth_status") };
        if error.is_empty() || busy {
            if error.is_empty() {
                self.auth_failed = false;
            }
            return Observation::default();
        }
        if self.auth_failed {
            return Observation::default();
        }
        self.auth_failed = true;
        let metadata = NoticeMetadata { level: WARNING.to_owned(), code: "auth_status_failed".to_owned(), ..NoticeMetadata::default() };
        let raw_ref = self.raw_ref(&frame.env);
        let item = self.item(
            format!("notice-{raw_ref}"),
            self.current_turn(),
            raw_ref,
            Metadata::Notice(metadata),
            Content::Notice(NoticeContent {
                text: "Claude sign-in did not complete. Sign in again from Accounts.".to_owned(),
                ..NoticeContent::default()
            }),
        );
        Observation { records: vec![item], auth_failed: true, ..Observation::default() }
    }
}
