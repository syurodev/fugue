//! Jira keys and browse addresses in untrusted text: prompts, branch names, pull request titles
//! and what an agent wrote.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use fugue_urlpolicy::url_parts;
use regex::Regex;

use crate::keys::is_jira_key;

/// The most matches one text gives. The rest of a text that names more is not read.
pub const MAX_DETECTED_KEYS: usize = 1024;

static BROWSE_URL: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"https://([A-Za-z0-9.-]+)/browse/([A-Z][A-Z0-9_]{1,9}-[1-9][0-9]{0,6})").ok());
static BARE_KEY: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"[A-Z][A-Z0-9_]{1,9}-[1-9][0-9]{0,6}").ok());

/// Whether a key stood alone or in a browse address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchKind {
    /// A bare key.
    Key,
    /// A browse address of a configured site.
    Url,
}

/// One key found in text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyMatch {
    /// The key.
    pub key: String,
    /// Its project.
    pub project: String,
    /// The site of a browse address; empty for a bare key.
    pub site: String,
    /// How it was written.
    pub kind: MatchKind,
}

/// The Jira projects a bare key may name.
#[derive(Debug, Clone, Default)]
pub struct KnownProjects(BTreeSet<String>);

impl KnownProjects {
    /// The set of `projects`, without empty names.
    pub fn new<'a>(projects: impl IntoIterator<Item = &'a str>) -> Self {
        let mut known = Self::default();
        for project in projects {
            known.add(project);
        }
        known
    }

    /// Adds a project.
    pub fn add(&mut self, project: &str) {
        if !project.is_empty() {
            self.0.insert(project.to_owned());
        }
    }

    /// Whether a project is known.
    pub fn has(&self, project: &str) -> bool {
        self.0.contains(project)
    }
}

/// The project of a validated key.
pub fn project_from_key(key: &str) -> &str {
    key.split_once('-').map_or("", |(project, _)| project)
}

/// The lower case of one character, as Go's `unicode.ToLower` maps it.
pub(crate) fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// A host name alone: no scheme, port, path, query or user.
pub(crate) fn is_bare_host(host: &str) -> bool {
    if host.is_empty() || host.starts_with('.') || host.ends_with('.') || host.contains([' ', '\t', '\r', '\n', '/', '?', '#', '@', ':']) {
        return false;
    }
    url_parts(&format!("https://{host}")).is_some_and(|parts| parts.host == host.as_bytes() && parts.hostname == host.as_bytes())
}

/// The site and key of `https://<site>/browse/<KEY>`.
pub fn parse_browse_url(raw: &str) -> Option<(String, String)> {
    let parts = url_parts(raw.trim())?;
    if parts.scheme != "https" || !parts.port.is_empty() {
        return None;
    }
    let site: String = std::str::from_utf8(&parts.hostname).ok()?.chars().map(lower).collect();
    if !is_bare_host(&site) {
        return None;
    }
    let path = std::str::from_utf8(&parts.path).ok()?.trim_matches('/');
    let key = path.strip_prefix("browse/")?;
    is_jira_key(key).then(|| (site, key.to_owned()))
}

/// Not part of a longer word.
fn stands_alone(text: &str, start: usize, end: usize) -> bool {
    let bytes = text.as_bytes();
    let joins = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_';
    let before = start.checked_sub(1).and_then(|at| bytes.get(at));
    !before.is_some_and(joins) && !bytes.get(end).is_some_and(joins)
}

/// The keys of `text`: first the browse addresses of `sites`, whose projects become known, then
/// the bare keys of known projects outside those addresses.
pub fn detect_keys(text: &str, known: &mut KnownProjects, sites: &[String]) -> Vec<KeyMatch> {
    let (Some(browse), Some(bare)) = (BROWSE_URL.as_ref(), BARE_KEY.as_ref()) else { return Vec::new() };
    let sites: BTreeSet<String> = sites.iter().filter(|site| !site.is_empty()).map(|site| site.chars().map(lower).collect()).collect();
    let mut found = Vec::new();
    // In the order of the text, and none overlaps another.
    let mut addresses: Vec<(usize, usize)> = Vec::new();
    for captures in browse.captures_iter(text) {
        let (Some(whole), Some(site), Some(key)) = (captures.get(0), captures.get(1), captures.get(2)) else { continue };
        let site: String = site.as_str().chars().map(lower).collect();
        if !sites.contains(&site) || !stands_alone(text, whole.start(), whole.end()) {
            continue;
        }
        let project = project_from_key(key.as_str());
        known.add(project);
        addresses.push((whole.start(), whole.end()));
        if found.len() < MAX_DETECTED_KEYS {
            found.push(KeyMatch { key: key.as_str().to_owned(), project: project.to_owned(), site, kind: MatchKind::Url });
        }
    }
    for key in bare.find_iter(text) {
        if found.len() >= MAX_DETECTED_KEYS {
            break;
        }
        let next = addresses.partition_point(|&(_, end)| end <= key.start());
        let inside = addresses.get(next).is_some_and(|&(start, _)| start < key.end());
        let project = project_from_key(key.as_str());
        if inside || !stands_alone(text, key.start(), key.end()) || !known.has(project) {
            continue;
        }
        let (key, project) = (key.as_str().to_owned(), project.to_owned());
        found.push(KeyMatch { key, project, site: String::new(), kind: MatchKind::Key });
    }
    found
}
