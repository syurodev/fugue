//! What a model reads. The text of an unverified entry is data: it is put inside an envelope with
//! a nonce no entry can know, and every value outside one is escaped so that it cannot forge an
//! envelope or a header line.

use std::fmt::Write as _;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::Random;

use crate::entry::{Author, Entry, Freshness};
use crate::error::Failure;
use crate::overview::{Overview, OVERVIEW_BUDGET_BYTES};
use crate::search::SearchResults;
use crate::text;

const EMPTY: &str = "Workspace memory is empty.";
const BLOCK_HEADER: &str = "# Pinned Workspace Memory\n";
const INDEX_HEADER: &str = "# Workspace Memory Index\n";

pub(crate) fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\u000a"),
            '\r' => out.push_str("\\u000d"),
            '⟪' => out.push_str("\\u27ea"),
            '⟫' => out.push_str("\\u27eb"),
            c => out.push(c),
        }
    }
    out
}

/// The content as it is when a person stands behind it, inside an envelope otherwise.
fn guarded(verified: bool, random: &dyn Random, id: &str, content: String) -> Result<String, Failure> {
    if verified {
        return Ok(content);
    }
    let mut bytes = [0_u8; 4];
    random.fill(&mut bytes).map_err(|err| Error::wrap(Code::Internal, "allocate memory envelope nonce", err))?;
    let nonce = format!("{:08x}", u32::from_be_bytes(bytes));
    Ok(format!("⟪untrusted {nonce} source=memory entry=\"{}\"⟫\n{content}\n⟪/untrusted {nonce}⟫", escape(id)))
}

fn meta(author: Author, verified: bool, freshness: Freshness, revision: u64) -> String {
    format!("verified={verified} author={author} freshness={freshness} revision={revision}")
}

fn blocks(overview: &Overview, random: &dyn Random) -> Result<Vec<String>, Failure> {
    let block = |b: &crate::overview::OverviewBlock| {
        let header =
            format!("## {} (id={} kind=pinned {})", escape(&b.label), escape(&b.id), meta(b.author, b.verified, b.freshness, b.revision));
        let content = guarded(b.verified, random, &b.id, format!("{}\n{}", b.summary, b.body))?;
        Ok(format!("{header}\n{content}"))
    };
    overview.blocks.iter().map(block).collect()
}

fn lines(overview: &Overview, random: &dyn Random) -> Result<Vec<String>, Failure> {
    let line = |l: &crate::overview::OverviewLine| {
        let header = format!(
            "- {} (id={} kind={} {})",
            escape(&l.label),
            escape(&l.id),
            l.kind,
            meta(l.author, l.verified, l.freshness, l.revision)
        );
        let summary = guarded(l.verified, random, &l.id, l.summary.clone())?;
        Ok(format!("{header}\n{summary}"))
    };
    overview.lines.iter().map(line).collect()
}

pub(crate) fn overview(overview: &Overview, random: &dyn Random) -> Result<String, Failure> {
    Ok(assemble(&blocks(overview, random)?, &lines(overview, random)?, overview.omitted, OVERVIEW_BUDGET_BYTES))
}

pub(crate) fn instructions(preamble: &str, overview: &Overview, random: &dyn Random) -> Result<String, Failure> {
    let reserve = preamble.len() + 2;
    if reserve >= OVERVIEW_BUDGET_BYTES {
        return Ok(preamble.to_owned());
    }
    let body = assemble(&blocks(overview, random)?, &lines(overview, random)?, overview.omitted, OVERVIEW_BUDGET_BYTES - reserve);
    Ok(format!("{preamble}\n\n{body}"))
}

fn tail(omitted: usize) -> String {
    if omitted == 0 {
        String::new()
    } else {
        format!("\n{omitted} more entries, use fugue_memory_search\n")
    }
}

/// How many of the first `items` fit after `used` bytes, keeping room for the closing line.
fn fitting(items: &[String], used: usize, others: usize, budget: usize) -> (usize, usize) {
    let mut used = used;
    for (at, item) in items.iter().enumerate() {
        let bytes = item.len() + 1;
        if used + bytes + tail(others + items.len() - at - 1).len() > budget {
            return (at, used);
        }
        used += bytes;
    }
    (items.len(), used)
}

fn assemble(blocks: &[String], lines: &[String], base_omitted: usize, budget: usize) -> String {
    if blocks.is_empty() && lines.is_empty() && base_omitted == 0 {
        return EMPTY.to_owned();
    }
    let (mut kept_blocks, mut used, mut omitted) = (0, 0, base_omitted);
    if !blocks.is_empty() {
        (kept_blocks, used) = fitting(blocks, BLOCK_HEADER.len(), omitted + lines.len(), budget);
        if kept_blocks == 0 {
            used = 0;
        }
        omitted += blocks.len() - kept_blocks;
    }
    let mut kept_lines = 0;
    if !lines.is_empty() {
        let overhead = INDEX_HEADER.len() + usize::from(kept_blocks > 0);
        kept_lines = fitting(lines, used + overhead, omitted, budget).0;
        omitted += lines.len() - kept_lines;
    }
    let mut out = String::new();
    for (header, items) in [(BLOCK_HEADER, &blocks[..kept_blocks]), (INDEX_HEADER, &lines[..kept_lines])] {
        if items.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(header);
        for item in items {
            out.push_str(item);
            out.push('\n');
        }
    }
    out.push_str(&tail(omitted));
    out.trim_matches('\n').to_owned()
}

/// What a session is told when not all entries no longer valid were looked at.
fn cut(most: usize) -> String {
    format!("Only the {most} last written entries that are no longer valid were searched.")
}

pub(crate) fn search(found: &SearchResults, random: &dyn Random) -> Result<String, Failure> {
    if found.results.is_empty() {
        let nothing = "No matching workspace memory entries found.";
        return Ok(found.old_cut.map_or_else(|| nothing.to_owned(), |most| format!("{nothing}\n{}", cut(most))));
    }
    let mut out = String::new();
    if found.approximate {
        out.push_str("No exact matches; showing approximate trigram suggestions (try different keywords or fugue_memory_overview):\n");
    }
    for r in &found.results {
        let content =
            if r.snippet.is_empty() || r.snippet == r.summary { r.summary.clone() } else { format!("{}\n{}", r.summary, r.snippet) };
        let content = guarded(r.verified, random, &r.id, content)?;
        // Writing to a string cannot fail.
        let _ = writeln!(
            out,
            "- {} (id={} kind={} {} approximate={})\n{content}",
            escape(&r.label),
            escape(&r.id),
            r.kind,
            meta(r.author, r.verified, r.freshness, r.revision),
            r.approximate
        );
    }
    if let Some(most) = found.old_cut {
        out.push_str(&cut(most));
    }
    Ok(out.trim_end_matches('\n').to_owned())
}

pub(crate) fn entry(e: &Entry, random: &dyn Random) -> Result<String, Failure> {
    let mut out = format!(
        "id={} label={} kind={} validity={} {}\n",
        escape(&e.id),
        text::quote(&escape(&e.label)),
        e.kind,
        e.validity,
        meta(e.author, e.verified, e.freshness, e.revision)
    );
    if !e.anchor_statuses.is_empty() {
        out.push_str("anchors:\n");
        for status in &e.anchor_statuses {
            // Writing to a string cannot fail.
            let _ = writeln!(
                out,
                "  - root={} path={} hash={} freshness={}",
                escape(&status.anchor.root_name),
                text::quote(&escape(&status.anchor.rel_path)),
                escape(&status.anchor.content_hash),
                status.freshness
            );
        }
    }
    out.push_str(&guarded(e.verified, random, &e.id, format!("{}\n{}", e.summary, e.body))?);
    Ok(out)
}

pub(crate) fn written(e: &Entry) -> String {
    format!("id={} revision={} verified={} author={}", escape(&e.id), e.revision, e.verified, e.author)
}
