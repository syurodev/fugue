//! The end-of-turn secret scan: the added lines go through the shared detector and only rule names,
//! paths, line numbers and masked values are kept.

use std::collections::HashSet;

use fugue_secrets::{Detector, Kind};
use fugue_transcript::{NoticeContent, NoticeMetadata, NOTICE_POSSIBLE_SECRET};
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

/// A name with its control and direction characters escaped, so that it stays one line and reads
/// as it is.
fn shown(path: &str) -> String {
    let hidden = |c: char| c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if hidden(c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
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
            scan_incomplete: incomplete,
        };
        Some((metadata, NoticeContent { text, ..NoticeContent::default() }))
    }
}
