//! The words of the form's choices, and the environment labels.

use fugue_store::{database_warning_text, DbAuth, DbSaveMode, DbScope, DbSslMode, DbWarningCode, DbWithheld};

pub const SIGN_INS: [(DbAuth, &str); 2] = [(DbAuth::UserPassword, "User and Password"), (DbAuth::NoAuth, "No Sign-In")];
pub const SAVE_MODES: [(DbSaveMode, &str); 3] =
    [(DbSaveMode::Forever, "Forever"), (DbSaveMode::UntilRestart, "Until Restart"), (DbSaveMode::Never, "Never")];
pub const SCOPES: [(DbScope, &str); 2] = [(DbScope::Global, "Global"), (DbScope::Workspace, "Workspace")];
pub const SSL_MODES: [(DbSslMode, &str); 4] = [
    (DbSslMode::Disable, "Disable"),
    (DbSslMode::Require, "Require"),
    (DbSslMode::VerifyCa, "Verify CA"),
    (DbSslMode::VerifyFull, "Verify Full"),
];

/// What each SSL mode does.
pub fn ssl_help(mode: DbSslMode) -> &'static str {
    match mode {
        DbSslMode::Disable => "No encryption. Only for a server on this machine.",
        DbSslMode::VerifyCa => "Encrypts and checks the certificate chain against the CA file, or the system's roots.",
        DbSslMode::VerifyFull => "Also checks the server's name. Through a tunnel it checks the database's real host, not 127.0.0.1.",
        _ => "Encrypts the connection without checking who the server is.",
    }
}

pub fn save_mode_help(mode: DbSaveMode) -> &'static str {
    match mode {
        DbSaveMode::UntilRestart => "Kept in memory until the host restarts or the vault locks.",
        DbSaveMode::Never => "Never kept. Fugue asks each time you connect.",
        _ => "Kept encrypted in the vault.",
    }
}

/// What a warning of the schema list says on this form, which can add a name that is not listed.
pub fn schema_warning(code: DbWarningCode) -> &'static str {
    match code {
        DbWarningCode::Truncated => "There are too many schemas to list them all. Add one that is not listed by name or pattern below.",
        other => database_warning_text(other),
    }
}

/// What the start screen says while only names are known: a lock only when there is one.
pub fn withheld_list(why: DbWithheld) -> &'static str {
    match why {
        DbWithheld::Locked => "The vault is locked, so only names are shown. Unlock it to see the details and to make changes.",
        DbWithheld::Loading => "Loading the details of the connections\u{2026}",
        DbWithheld::Missing => "Only the names were read, so nothing can be opened or changed yet.",
    }
}

/// The same for the form of one of them.
pub fn withheld_form(why: DbWithheld) -> &'static str {
    match why {
        DbWithheld::Locked => "The vault is locked, so this connection cannot be tested or saved.",
        DbWithheld::Loading => "The details are loading, so this connection cannot be tested or saved yet.",
        DbWithheld::Missing => "The details were not read, so this connection cannot be tested or saved. Go back to retry.",
    }
}

/// The labels with a meaning of their own. Any other one is a custom label, which the host treats as `prod`.
pub const ENV_PRESETS: [&str; 4] = ["dev", "uat", "stg", "prod"];

/// A label as the host stores it.
pub fn normal_label(label: &str) -> String {
    label.trim().to_lowercase()
}

/// Whether the label is one of the user's own, which the environment field shows in its own input.
pub fn is_custom_label(label: &str) -> bool {
    !label.is_empty() && !ENV_PRESETS.contains(&label)
}

/// How a label's chip is tinted. The word is always in the chip: the tint only helps to find it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelTone {
    Success,
    Info,
    Warning,
    Danger,
    Custom,
}

pub fn label_tone(label: &str) -> LabelTone {
    match normal_label(label).as_str() {
        "dev" => LabelTone::Success,
        "uat" => LabelTone::Info,
        "stg" => LabelTone::Warning,
        "prod" => LabelTone::Danger,
        _ => LabelTone::Custom,
    }
}

/// Whether the label is treated as production.
pub fn is_prod_like(label: &str) -> bool {
    matches!(label_tone(label), LabelTone::Danger | LabelTone::Custom)
}

#[cfg(test)]
#[path = "words_tests.rs"]
mod tests;
