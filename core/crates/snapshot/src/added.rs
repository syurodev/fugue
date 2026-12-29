//! The lines added between two trees, streamed from git into one bounded buffer that is wiped
//! afterwards. Removed and context lines are never produced.

use tokio::io::{AsyncRead, AsyncReadExt};
use zeroize::Zeroizing;

use crate::error::{self, Result};
use crate::git::{within, Lease};
use crate::repo::{Context, Repo};

/// The longest added line handed over; a longer one is cut and the scan says it is incomplete.
const MAX_LINE: usize = 1 << 20;

/// What a scan of added lines covered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AddedScan {
    /// The added content handed to the visitor.
    pub bytes: u64,
    /// The files git reported as binary; their content is never read.
    pub binary: u64,
    /// A cap cut the scan short.
    pub truncated: bool,
    /// A line over [`MAX_LINE`] was cut.
    pub long_line: bool,
    /// The byte budget ran out.
    pub over_budget: bool,
}

/// One added line. It borrows the scan's buffer, so it cannot be kept.
pub struct AddedLine<'a> {
    /// The file, as git names it.
    pub path: &'a [u8],
    /// The line number in the new file, from 1.
    pub number: u64,
    pub text: &'a [u8],
}

struct Lines<R> {
    reader: R,
    buf: Zeroizing<Vec<u8>>,
    start: usize,
    end: usize,
    skipping: bool,
}

impl<R: AsyncRead + Unpin> Lines<R> {
    fn new(reader: R, max: usize) -> Self {
        Self { reader, buf: Zeroizing::new(vec![0; max]), start: 0, end: 0, skipping: false }
    }

    /// The next line in the buffer, as a range and whether it was cut; `None` when more is needed.
    fn take(&mut self) -> Option<(std::ops::Range<usize>, bool)> {
        loop {
            let pending = &self.buf[self.start..self.end];
            match pending.iter().position(|b| *b == b'\n') {
                Some(at) if self.skipping => {
                    self.start += at + 1;
                    self.skipping = false;
                }
                Some(at) => {
                    let line = self.start..self.start + at;
                    self.start += at + 1;
                    return Some((line, false));
                }
                None if self.skipping => {
                    (self.start, self.end) = (0, 0);
                    return None;
                }
                None if self.start == 0 && self.end == self.buf.len() => {
                    self.skipping = true;
                    let line = 0..self.end;
                    self.end = 0;
                    return Some((line, true));
                }
                None => return None,
            }
        }
    }

    async fn next(&mut self) -> Result<Option<(std::ops::Range<usize>, bool)>> {
        loop {
            if let Some(line) = self.take() {
                return Ok(Some(line));
            }
            if self.start > 0 {
                self.buf.copy_within(self.start..self.end, 0);
                (self.start, self.end) = (0, self.end - self.start);
            }
            let read = self.reader.read(&mut self.buf[self.end..]).await.map_err(|err| error::io("read the added-line diff", &err))?;
            if read == 0 {
                // A last line with no newline.
                let rest = (!self.skipping && self.end > self.start).then_some((self.start..self.end, false));
                self.start = self.end;
                return Ok(rest);
            }
            self.end += read;
        }
    }
}

/// The file name of a `+++ ` header: git appends a tab after a name with a space and quotes a name
/// with control characters.
pub(crate) fn header_path(raw: &[u8]) -> Vec<u8> {
    let name = raw.strip_suffix(b"\t").unwrap_or(raw);
    name.strip_prefix(b"\"").and_then(|rest| rest.strip_suffix(b"\"")).and_then(unquote).unwrap_or_else(|| name.to_vec())
}

/// The bytes of a C-quoted name; `None` when it is not one.
fn unquote(quoted: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(quoted.len());
    let mut bytes = quoted.iter().copied();
    while let Some(b) = bytes.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        out.push(match bytes.next()? {
            b'a' => 7,
            b'b' => 8,
            b't' => b'\t',
            b'n' => b'\n',
            b'v' => 11,
            b'f' => 12,
            b'r' => b'\r',
            same @ (b'"' | b'\\') => same,
            first @ b'0'..=b'3' => {
                let (second, third) = (bytes.next()?, bytes.next()?);
                if !(b'0'..=b'7').contains(&second) || !(b'0'..=b'7').contains(&third) {
                    return None;
                }
                (first - b'0') << 6 | (second - b'0') << 3 | (third - b'0')
            }
            _ => return None,
        });
    }
    Some(out)
}

/// The new-file start line of `@@ -a,b +c,d @@`; 0 for a malformed header.
fn hunk_start(header: &[u8]) -> u64 {
    let Some(at) = header.windows(2).position(|pair| pair == b" +") else { return 0 };
    let digits = header[at + 2..].split(|b| !b.is_ascii_digit()).next().unwrap_or_default();
    std::str::from_utf8(digits).ok().and_then(|text| text.parse().ok()).unwrap_or(0)
}

/// Walks a `diff-tree -p -U0` stream. Header lines count only before the first hunk of a file:
/// inside a hunk every line carries a prefix, so content cannot pass for a header.
pub(crate) async fn parse<R: AsyncRead + Unpin>(
    reader: R,
    max_bytes: u64,
    scan: &mut AddedScan,
    visit: &mut (dyn FnMut(AddedLine<'_>) + Send),
) -> Result<()> {
    let mut lines = Lines::new(reader, MAX_LINE);
    let (mut path, mut number, mut in_hunk) = (Vec::new(), 0, false);
    while let Some((range, long)) = lines.next().await? {
        let line = &lines.buf[range];
        if line.starts_with(b"diff --git ") {
            (in_hunk, number) = (false, 0);
            path.clear();
        } else if !in_hunk {
            if let Some(name) = line.strip_prefix(b"+++ ") {
                path = header_path(name);
            } else if line.starts_with(b"Binary files ") {
                scan.binary += 1;
            } else if line.starts_with(b"@@ ") {
                (in_hunk, number) = (true, hunk_start(line));
            }
        } else if line.starts_with(b"@@ ") {
            number = hunk_start(line);
        } else if let Some(text) = line.strip_prefix(b"+") {
            scan.long_line |= long;
            let bytes = scan.bytes.saturating_add(text.len() as u64);
            if bytes > max_bytes {
                (scan.truncated, scan.over_budget) = (true, true);
                return Ok(());
            }
            scan.bytes = bytes;
            scan.truncated |= long;
            visit(AddedLine { path: &path, number, text });
            number += 1;
        }
    }
    Ok(())
}

impl Repo {
    /// Streams the lines added between two trees to `visit`, at most `max_bytes` of them. What was
    /// covered is left in `scan` also when the call fails or is dropped.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn added_lines(
        &self,
        context: &Context,
        lease: &Lease,
        from: &str,
        to: &str,
        max_bytes: u64,
        scan: &mut AddedScan,
        visit: &mut (dyn FnMut(AddedLine<'_>) + Send),
    ) -> Result<()> {
        if from.is_empty() || to.is_empty() {
            return Err(error::invalid("a tree hash is missing"));
        }
        if from == to {
            return Ok(());
        }
        let args = ["-r", "-p", "-U0", "--no-renames", "--no-ext-diff", "--no-textconv", "--no-color", "--no-prefix", from, to];
        let scanned = within(context.git.timeout, "git diff-tree", async {
            let mut git = context.git.spawn(self.target(lease), &[], "diff-tree", &args, false)?;
            parse(git.stdout()?, max_bytes, scan, visit).await?;
            // A scan that stopped early leaves git writing to nobody: dropping it kills it.
            if scan.truncated {
                return Ok(());
            }
            git.finish().await
        })
        .await;
        self.judge(scanned)
    }
}
