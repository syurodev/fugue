//! What a session is told of the memory when it starts: the pinned entries in full and one line
//! for each other entry, inside 10 KiB.

use crate::entry::{Author, Entry, Freshness, Kind, Validity};
use crate::error::Failure;
use crate::read::{rows, ListFilter};
use crate::sql::EntryRow;
use crate::store::{blocking, require, Memory};

/// The most bytes of text an overview carries.
pub const OVERVIEW_BUDGET_BYTES: usize = 10 * 1024;

const BLOCK_OVERHEAD: usize = 24;
const LINE_OVERHEAD: usize = 20;

/// A pinned entry, in full.
#[derive(Clone)]
pub struct OverviewBlock {
    /// The entry.
    pub id: String,
    /// Its label.
    pub label: String,
    /// Its summary.
    pub summary: String,
    /// Its text.
    pub body: String,
    /// Who wrote it.
    pub author: Author,
    /// Whether a person stands behind it.
    pub verified: bool,
    /// What its anchored files are now.
    pub freshness: Freshness,
    /// Its revision.
    pub revision: u64,
}

/// One other entry, as a line.
#[derive(Clone)]
pub struct OverviewLine {
    /// The entry.
    pub id: String,
    /// Its label.
    pub label: String,
    /// Its kind.
    pub kind: Kind,
    /// Its summary.
    pub summary: String,
    /// Who wrote it.
    pub author: Author,
    /// Whether a person stands behind it.
    pub verified: bool,
    /// What its anchored files are now.
    pub freshness: Freshness,
    /// Its revision.
    pub revision: u64,
}

/// The overview of one workspace.
#[derive(Clone, Default)]
pub struct Overview {
    /// The pinned entries that fit.
    pub blocks: Vec<OverviewBlock>,
    /// The other entries that fit.
    pub lines: Vec<OverviewLine>,
    /// How many entries did not fit.
    pub omitted: usize,
}

impl Memory {
    /// The overview of the valid entries, verified and recent first. Each half of the budget can
    /// use what the other leaves.
    pub async fn overview(&self, workspace_id: &str) -> Result<Overview, Failure> {
        require(&[workspace_id], "workspace_id is required")?;
        let filter = ListFilter { workspace_id: workspace_id.to_owned(), validity: Some(Validity::Valid), ..ListFilter::default() };
        let mut read = self.db(move |_, conn| rows(conn, &filter)).await?;
        // Masked before they are fitted: which fit must not tell how long a protected value is.
        let memory = self.clone();
        let packed = blocking(move || {
            read.iter_mut().for_each(|row| memory.mask_row(row));
            pack(read, OVERVIEW_BUDGET_BYTES)
        })
        .await?;
        let anchored = packed.pinned.iter().chain(&packed.others).any(|row| !row.anchors.is_empty());
        let mut files = self.open_if(anchored, workspace_id).await;
        // Only the entries that are shown have their files read, and then their anchors masked.
        let memory = self.clone();
        blocking(move || {
            let mut shown = |row| {
                let mut entry = files.entry(row);
                memory.mask_entry(&mut entry);
                entry
            };
            Overview {
                blocks: packed.pinned.into_iter().map(|row| block(shown(row))).collect(),
                lines: packed.others.into_iter().map(|row| line(shown(row))).collect(),
                omitted: packed.omitted,
            }
        })
        .await
    }
}

pub(crate) struct Packed {
    pub(crate) pinned: Vec<EntryRow>,
    pub(crate) others: Vec<EntryRow>,
    pub(crate) omitted: usize,
}

fn block(e: Entry) -> OverviewBlock {
    OverviewBlock {
        id: e.id,
        label: e.label,
        summary: e.summary,
        body: e.body,
        author: e.author,
        verified: e.verified,
        freshness: e.freshness,
        revision: e.revision,
    }
}

fn line(e: Entry) -> OverviewLine {
    OverviewLine {
        id: e.id,
        label: e.label,
        kind: e.kind,
        summary: e.summary,
        author: e.author,
        verified: e.verified,
        freshness: e.freshness,
        revision: e.revision,
    }
}

fn block_bytes(row: &EntryRow) -> usize {
    row.label.len() + row.summary.len() + row.body.len() + BLOCK_OVERHEAD
}

fn line_bytes(row: &EntryRow) -> usize {
    row.label.len() + row.summary.len() + LINE_OVERHEAD
}

/// How many of the first `rows` fit in `most` bytes, and their size.
fn prefix(rows: &[EntryRow], most: usize, size: fn(&EntryRow) -> usize) -> (usize, usize) {
    let (mut count, mut used) = (0, 0);
    for row in rows {
        let bytes = size(row);
        if used + bytes > most {
            break;
        }
        used += bytes;
        count += 1;
    }
    (count, used)
}

fn tail_bytes(omitted: usize) -> usize {
    if omitted == 0 {
        0
    } else {
        format!("{omitted} more entries, use memory_search").len()
    }
}

pub(crate) fn pack(rows: Vec<EntryRow>, budget: usize) -> Packed {
    let (mut pinned, mut others): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| row.kind == Kind::Pinned);
    for list in [&mut pinned, &mut others] {
        list.sort_by(|a, b| b.verified.cmp(&a.verified).then_with(|| b.updated_at.cmp(&a.updated_at)).then_with(|| a.id.cmp(&b.id)));
    }
    let half = budget / 2;
    let (mut blocks, mut block_used) = prefix(&pinned, half, block_bytes);
    let (mut lines, mut line_used) = prefix(&others, half, line_bytes);
    if blocks < pinned.len() && line_used < half {
        let (more, used) = prefix(&pinned[blocks..], half - line_used, block_bytes);
        blocks += more;
        block_used += used;
    }
    if lines < others.len() && block_used < half {
        let (more, used) = prefix(&others[lines..], half - block_used, line_bytes);
        lines += more;
        line_used += used;
    }
    // Room for the line that says how many were left out: the lines go first, then the blocks.
    while block_used + line_used + tail_bytes(pinned.len() - blocks + others.len() - lines) > budget {
        if lines > 0 {
            lines -= 1;
            line_used -= line_bytes(&others[lines]);
        } else if blocks > 0 {
            blocks -= 1;
            block_used -= block_bytes(&pinned[blocks]);
        } else {
            break;
        }
    }
    let omitted = pinned.len() - blocks + others.len() - lines;
    pinned.truncate(blocks);
    others.truncate(lines);
    Packed { pinned, others, omitted }
}
