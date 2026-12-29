//! The end-of-turn secret scan: the added lines go through the shared detector and only rule names,
//! paths, line numbers and masked values are kept.

use std::collections::HashSet;
use std::sync::LazyLock;

use fugue_secrets::{Detector, Kind};
use fugue_transcript::{NoticeContent, NoticeMetadata, NOTICE_POSSIBLE_SECRET};
use regex::Regex;
use zeroize::Zeroizing;

use crate::added::{AddedLine, AddedScan};
use crate::text::go_lossy;

/// The most hits one notice lists; its count covers every hit.
pub const MAX_LISTED_FINDINGS: usize = 200;
/// The characters of a value a masked hit shows, and the shortest value it shows any of.
const MASK_HEAD: usize = 4;
const MASK_TAIL: usize = 2;
const MIN_MASKED: usize = 12;

struct Hit {
    kind: &'static str,
    path: String,
    line: u64,
    mask: String,
}

#[derive(Default)]
pub(crate) struct Collector {
    detector: Detector,
    listed: Vec<Hit>,
    total: usize,
    files: HashSet<String>,
}

/// Control and format characters and the line and paragraph separators: they are not seen, or
/// change how what follows reads.
static HIDDEN: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]").ok());

/// A name with the characters of [`HIDDEN`] escaped, so that it stays one line and reads as it is.
fn shown(path: &str) -> String {
    let escaped = |found: &regex::Captures<'_>| found[0].chars().flat_map(char::escape_default).collect::<String>();
    // Without the pattern, which its tests rule out, everything outside plain text is escaped.
    HIDDEN.as_ref().map_or_else(|| path.escape_default().to_string(), |hidden| hidden.replace_all(path, escaped).into_owned())
}

/// At most the first four and last two characters of a value of twelve or more, and nothing of a
/// shorter one or of a private key.
pub(crate) fn mask_value(kind: Kind, value: &str) -> String {
    let count = value.chars().count();
    if kind == Kind::PrivateKey || count < MIN_MASKED {
        return String::new();
    }
    let head: String = value.chars().take(MASK_HEAD).collect();
    let tail: String = value.chars().skip(count - MASK_TAIL).collect();
    format!("{head}\u{2026}{tail}")
}

impl Collector {
    /// Matches one added line of `path`.
    pub(crate) fn visit(&mut self, path: &str, line: &AddedLine<'_>) {
        // The copy holds content of the user's files; it is wiped with the line.
        let text = Zeroizing::new(go_lossy(line.text));
        for found in self.detector.find(&text) {
            self.total += 1;
            self.files.insert(path.to_owned());
            if self.listed.len() < MAX_LISTED_FINDINGS {
                let value = text.get(found.start..found.end).unwrap_or_default();
                self.listed.push(Hit {
                    kind: found.kind.as_str(),
                    path: path.to_owned(),
                    line: line.number,
                    mask: mask_value(found.kind, value),
                });
            }
        }
    }

    /// The notice of the hits, or none when there is nothing to report.
    pub(crate) fn notice(self, scan: AddedScan, incomplete: bool) -> Option<(NoticeMetadata, NoticeContent)> {
        if self.total == 0 {
            return None;
        }
        let incomplete = incomplete || scan.truncated;
        let files = self.files.len();
        let mut text = format!("Possible secrets in lines added this turn: {} in {files} files. Values are masked.\n", self.total);
        for hit in &self.listed {
            text.push_str(&format!("- {} {}:{}", hit.kind, shown(&hit.path), hit.line));
            if !hit.mask.is_empty() {
                text.push(' ');
                text.push_str(&hit.mask);
            }
            text.push('\n');
        }
        if self.total > self.listed.len() {
            text.push_str(&format!("{} more not listed.\n", self.total - self.listed.len()));
        }
        if scan.binary > 0 {
            text.push_str(&format!("{} binary files were not scanned.\n", scan.binary));
        }
        if incomplete {
            text.push_str("scan_incomplete: the scan stopped before covering every added line.\n");
        }
        let number = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
        let metadata = NoticeMetadata {
            level: "warning".to_owned(),
            code: NOTICE_POSSIBLE_SECRET.to_owned(),
            findings: number(self.total),
            files: number(files),
            // What was not read was not covered either.
            scan_incomplete: incomplete || scan.binary > 0,
            run: String::new(),
        };
        Some((metadata, NoticeContent { text, ..NoticeContent::default() }))
    }
}
