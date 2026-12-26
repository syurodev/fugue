//! Where the user's own credentials lie. A session whose directory holds them records none of
//! them. A home directory gets more from the engine: no dot entry at its top is recorded at all.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Under the home directory, for a session in a directory that holds one of them.
const UNDER_HOME: &[&str] = &[
    ".aws",
    ".azure",
    ".bash_history",
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".claude.json",
    ".claude-work/.credentials.json",
    ".claude/.credentials.json",
    ".claude/history.jsonl",
    ".claude/projects",
    ".codex/auth.json",
    ".codex/config.toml",
    ".codex/history.jsonl",
    ".codex/sessions",
    ".docker/config.json",
    ".gemini/oauth_creds.json",
    ".git-credentials",
    ".gnupg",
    ".gradle/gradle.properties",
    ".kube/config",
    ".local/share/keyrings",
    ".m2/settings.xml",
    ".mozilla",
    ".netrc",
    ".npmrc",
    ".password-store",
    ".pgpass",
    ".pypirc",
    ".ssh",
    ".terraform.d/credentials.tfrc.json",
    ".thunderbird",
    ".var/app",
    ".vault-token",
    ".zsh_history",
    "snap/chromium",
    "snap/firefox",
    // macOS: the keychains and the browsers' profiles.
    "Library/Keychains",
    "Library/Cookies",
    "Library/Safari",
    "Library/Containers/com.apple.Safari",
    "Library/Application Support/Arc",
    "Library/Application Support/BraveSoftware",
    "Library/Application Support/Chromium",
    "Library/Application Support/Firefox",
    "Library/Application Support/Google/Chrome",
    "Library/Application Support/Microsoft Edge",
    "Library/Application Support/Vivaldi",
    "Library/Application Support/com.operasoftware.Opera",
];

/// Under the configuration directory: `~/.config`, and the one `XDG_CONFIG_HOME` names.
const UNDER_CONFIG: &[&str] = &[
    "BraveSoftware",
    "chromium",
    "containers/auth.json",
    "gcloud",
    "gh/hosts.yml",
    "git/credentials",
    "github-copilot",
    "google-chrome",
    "microsoft-edge",
    "op",
    "opera",
    "rclone",
    "sops/age",
    "vivaldi",
];

/// The variables that move a program's credentials, with what lies in the named directory.
const MOVED: &[(&str, &[&str])] = &[
    ("CLAUDE_CONFIG_DIR", &[".credentials.json", ".claude.json", "history.jsonl", "projects"]),
    ("CODEX_HOME", &["auth.json", "config.toml", "history.jsonl", "sessions"]),
    ("CLOUDSDK_CONFIG", &["credentials.db", "access_tokens.db", "legacy_credentials", "application_default_credentials.json"]),
    ("GH_CONFIG_DIR", &["hosts.yml"]),
    ("GNUPGHOME", &["private-keys-v1.d", "secring.gpg"]),
];

fn absolute(vars: &[(OsString, OsString)], name: &str) -> Option<PathBuf> {
    let value = vars.iter().find(|(key, _)| key == name).map(|(_, value)| PathBuf::from(value));
    value.filter(|path| path.is_absolute())
}

/// The places no turn records.
pub(super) fn places(home: Option<&Path>, vars: &[(OsString, OsString)]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(home) = home {
        out.extend(UNDER_HOME.iter().map(|place| home.join(place)));
        out.extend(UNDER_CONFIG.iter().map(|place| home.join(".config").join(place)));
    }
    if let Some(config) = absolute(vars, "XDG_CONFIG_HOME") {
        out.extend(UNDER_CONFIG.iter().map(|place| config.join(place)));
    }
    for (name, within) in MOVED {
        let Some(dir) = absolute(vars, name) else { continue };
        // One that is the home directory or holds it would take every session with it: only the
        // files that are known to hold credentials are then kept out.
        if home.is_some_and(|home| home.starts_with(&dir)) {
            out.extend(within.iter().map(|place| dir.join(place)));
        } else {
            out.push(dir);
        }
    }
    out
}
