//! What becomes of the secrets of a draft: which ones the settings take, whether the host still uses the ones it
//! stored, and why a typed one is gone. The secrets themselves stay in their input fields; this is only what is
//! known about them, and what is said under those fields.

use fugue_store::{DbAuth, DbConnection, DbSaveMode, DbSslMode};

use crate::draft::{rank, Draft};
use crate::engines::engine;

/// The two secrets a connection can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretKind {
    Password,
    KeyPassword,
}

/// Why a typed secret is not in its field any more, though nobody removed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost {
    /// Sent with a save that failed.
    SaveFailed,
    /// The vault locked.
    Locked,
    /// The slot was closed or given to another module.
    Closed,
    /// A save was meant to keep the password of a pasted URL and the host did not have it any more.
    UrlNotKept,
    /// A URL that was read, or a newer record, moved the form to another server.
    Moved,
}

impl Lost {
    /// The error of the field: what happened and what to do.
    pub fn words(self, kind: SecretKind) -> &'static str {
        match (self, kind) {
            (Self::SaveFailed, SecretKind::Password) => "The save failed, so the password was not kept. Enter it again.",
            (Self::SaveFailed, SecretKind::KeyPassword) => "The save failed, so the key password was not kept. Enter it again.",
            (Self::Locked, SecretKind::Password) => "The vault locked and the password was cleared. Enter it again.",
            (Self::Locked, SecretKind::KeyPassword) => "The vault locked and the key password was cleared. Enter it again.",
            (Self::Closed, SecretKind::Password) => "The password was cleared when the slot was closed. Enter it again.",
            (Self::Closed, SecretKind::KeyPassword) => "The key password was cleared when the slot was closed. Enter it again.",
            (Self::Moved, SecretKind::Password) => {
                "The server or user changed, so the typed password was cleared. Check them before you type it again."
            }
            (Self::Moved, SecretKind::KeyPassword) => {
                "The server or user changed, so the typed key password was cleared. Check them before you type it again."
            }
            (Self::UrlNotKept, _) => "Saved without a password: the one from the URL was not kept. Enter it, then save.",
        }
    }
}

/// The error and the help under a secret's field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SecretWords {
    pub error: Option<&'static str>,
    pub help: Option<&'static str>,
    /// The error tells of something that happened once, so it can be dismissed.
    pub dismiss: bool,
}

const MOVED: &str = "The stored password is not used after a change of server, user, tunnel or SSL. Type it.";
const KEPT_ELSEWHERE: &str = "Changing where it is kept drops the stored password. Type it again to keep it.";
const KEY_MOVED: &str = "The stored key password is not used after a change of server, user, tunnel or SSL. Type it.";
const KEY_KEPT_ELSEWHERE: &str = "Changing where it is kept drops the stored key password. Type it again to keep it.";
const URL_LOST: &str = "The password of a URL is not used through an SSH tunnel, or after a change of type, server, user or SSL. Type it.";
const MOVED_URL_LOST: &str = "The server or user changed, so the typed password was cleared, and the URL's own is not used here. Type it.";
const NEVER_REMOVES: &str = "The stored password is removed when you save.";
const NEVER_REMOVES_KEY: &str = "The stored key password is removed when you save.";

/// Whether a password asked for `then` may still be sent, with `now` the record as it is: the same server, user
/// and way there, by the rule a stored secret follows.
pub(crate) fn still_the_server(then: &DbConnection, now: &DbConnection) -> bool {
    Draft::of(now).same_endpoint(&Draft::of(then))
}

impl Draft {
    /// The connection takes a client key password: an engine with client certificates, a sign-in, an SSL mode that
    /// reads the key, and a key to open. The host refuses one otherwise.
    pub(crate) fn takes_key_password(&self) -> bool {
        let reads_key = engine(self.engine).client_cert && self.ssl_mode != DbSslMode::Disable;
        reads_key && self.sign_in != DbAuth::NoAuth && !self.key_path.is_empty()
    }

    /// The certificate files the host keeps: none with SSL off.
    pub(crate) fn kept_paths(&self) -> (&str, &str, &str) {
        if self.ssl_mode == DbSslMode::Disable {
            return ("", "", "");
        }
        (&self.ca_path, &self.cert_path, &self.key_path)
    }

    /// Whether the server, the user and what protects the way there are those the secrets were stored for. The
    /// host's rule: the same engine, host, port, user, sign-in, tunnel and certificate files, and SSL that checks
    /// no less.
    fn same_endpoint(&self, saved: &Draft) -> bool {
        let at = |d: &Draft| {
            let (ca, cert, key) = d.kept_paths();
            let server = (d.engine, d.host.trim().to_owned(), d.port.trim().to_owned(), d.user.trim().to_owned());
            (server, d.sign_in, d.ssh_config_id.clone(), (ca.to_owned(), cert.to_owned(), key.to_owned()))
        };
        at(self) == at(saved) && rank(self.ssl_mode) >= rank(saved.ssl_mode)
    }

    /// A typed secret belongs to the server it was typed for. When something other than the user's own typing
    /// moves the draft to another one (a URL that was read, a newer record taken over), the typed secrets go and
    /// their fields say why. The form empties the input of a secret that is not typed any more.
    /// With no host before, no server was named yet, so what was typed stays.
    ///
    /// Fields filled by an agent are not the user's own hand either: those edits must go through here too (FUG-515).
    pub(crate) fn moved_by(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.clone();
        change(self);
        if before.host.trim().is_empty() || self.same_endpoint(&before) {
            return;
        }
        if before.password_typed {
            // The held password of a URL takes its place, and then the field says that.
            (self.password_typed, self.password_lost) = (false, self.held.is_none().then_some(Lost::Moved));
        }
        if before.key_password_typed {
            (self.key_password_typed, self.key_password_lost) = (false, Some(Lost::Moved));
        }
    }

    /// Whether a save that brings no secret keeps those the host holds for `saved`: same endpoint, and kept in the
    /// same place. The host drops them when "where it is kept" changes.
    pub(crate) fn keeps_stored(&self, saved: &Draft) -> bool {
        self.save_mode == saved.save_mode && self.same_endpoint(saved)
    }

    /// What is said of a stored secret the shown settings do not keep.
    fn dropped(&self, saved: &Draft, never: &'static str, elsewhere: &'static str, moved: &'static str) -> SecretWords {
        if self.save_mode == DbSaveMode::Never && saved.save_mode != DbSaveMode::Never {
            return SecretWords { help: Some(never), ..Default::default() };
        }
        let error = if self.save_mode != saved.save_mode { elsewhere } else { moved };
        SecretWords { error: Some(error), ..Default::default() }
    }

    pub(crate) fn password_words(&self, saved: &Draft) -> SecretWords {
        if let Some(lost) = self.password_lost.filter(|_| !self.password_typed) {
            let both = lost == Lost::Moved && self.held_lost;
            let error = if both { MOVED_URL_LOST } else { lost.words(SecretKind::Password) };
            return SecretWords { error: Some(error), dismiss: true, ..Default::default() };
        }
        let help = |text| SecretWords { help: Some(text), ..Default::default() };
        if self.held.is_some() && !self.password_typed {
            return help("The password of the URL will be used.");
        }
        let stored = self.has_password && !self.clear_password && !self.password_typed;
        if stored && !self.keeps_stored(saved) {
            return self.dropped(saved, NEVER_REMOVES, KEPT_ELSEWHERE, MOVED);
        }
        if self.held_lost && !self.password_typed {
            return SecretWords { error: Some(URL_LOST), dismiss: true, ..Default::default() };
        }
        if stored {
            return help("Leave empty to keep the stored password.");
        }
        // A copy comes without one, and so does a save the host could not keep one for.
        if self.saved() && !self.has_password && !self.password_typed {
            return help("No password is stored for this connection.");
        }
        SecretWords::default()
    }

    pub(crate) fn key_password_words(&self, saved: &Draft) -> SecretWords {
        if let Some(lost) = self.key_password_lost.filter(|_| !self.key_password_typed) {
            return SecretWords { error: Some(lost.words(SecretKind::KeyPassword)), dismiss: true, ..Default::default() };
        }
        let stored = self.has_key_password && !self.clear_key_password && !self.key_password_typed;
        if !stored {
            return SecretWords { help: Some("Only for a key that is encrypted."), ..Default::default() };
        }
        if !self.keeps_stored(saved) {
            return self.dropped(saved, NEVER_REMOVES_KEY, KEY_KEPT_ELSEWHERE, KEY_MOVED);
        }
        SecretWords { help: Some("Leave empty to keep the stored password."), ..Default::default() }
    }
}

#[cfg(test)]
#[path = "secret_state_tests.rs"]
mod tests;
