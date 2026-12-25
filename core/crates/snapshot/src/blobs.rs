//! Many files of one tree with two git processes: one for the sizes, one for the bytes of those
//! within the cap.

use std::collections::HashMap;

use zeroize::Zeroizing;

use crate::error::{self, Result};
use crate::git::Lease;
use crate::repo::{Context, Repo};

/// One file as a tree records it. `Missing` means the tree has no such file.
pub enum Blob {
    Missing,
    /// Over the cap; its bytes were not read.
    TooLarge,
    Content(Zeroizing<Vec<u8>>),
}

impl std::fmt::Debug for Blob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Missing => "Missing",
            Self::TooLarge => "TooLarge",
            Self::Content(_) => "Content",
        })
    }
}

fn unexpected() -> error::Error {
    error::internal("unexpected git cat-file output")
}

/// The size of each requested object; `None` for what is not a file in the tree.
fn sizes(checked: &[u8], count: usize) -> Result<Vec<Option<u64>>> {
    let lines: Vec<&[u8]> = checked.strip_suffix(b"\n").unwrap_or(checked).split(|b| *b == b'\n').collect();
    if lines.len() != count {
        return Err(unexpected());
    }
    lines
        .into_iter()
        .map(|line| {
            let mut fields = line.split(u8::is_ascii_whitespace);
            match (line.ends_with(b" missing"), fields.next(), fields.next(), fields.next(), fields.next()) {
                (false, Some(_), Some(b"blob"), Some(size), None) => {
                    std::str::from_utf8(size).ok().and_then(|size| size.parse().ok()).map(Some).ok_or_else(unexpected)
                }
                _ => Ok(None),
            }
        })
        .collect()
}

/// Reads `cat-file --batch`: a `<oid> <type> <size>` line, the content and a newline for each.
fn batch(raw: &[u8], count: usize) -> Result<Vec<Blob>> {
    let mut rest = raw;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let end = rest.iter().position(|b| *b == b'\n').ok_or_else(unexpected)?;
        let header = &rest[..end];
        rest = &rest[end + 1..];
        let fields: Vec<&[u8]> = header.split(u8::is_ascii_whitespace).collect();
        let [_, _, size] = fields[..] else {
            out.push(Blob::Missing);
            continue;
        };
        let size: usize = std::str::from_utf8(size).ok().and_then(|size| size.parse().ok()).ok_or_else(unexpected)?;
        let content = rest.get(..size).ok_or_else(unexpected)?;
        out.push(Blob::Content(Zeroizing::new(content.to_vec())));
        rest = rest.get(size + 1..).ok_or_else(unexpected)?;
    }
    Ok(out)
}

fn lines<'a>(specs: impl Iterator<Item = &'a Vec<u8>>) -> Vec<u8> {
    let mut out = Vec::new();
    for spec in specs {
        out.extend_from_slice(spec);
        out.push(b'\n');
    }
    out
}

impl Repo {
    /// The files `paths` of `tree`, each at most `max` bytes; every requested path has an answer. A
    /// path git cannot name on one line is missing.
    pub(crate) async fn blobs(
        &self,
        context: &Context,
        lease: &Lease,
        tree: &str,
        paths: &[Vec<u8>],
        max: u64,
    ) -> Result<HashMap<Vec<u8>, Blob>> {
        if tree.is_empty() {
            return Err(error::invalid("a tree hash is missing"));
        }
        let mut out = HashMap::with_capacity(paths.len());
        let mut named = Vec::with_capacity(paths.len());
        for path in paths {
            if path.is_empty() || path.starts_with(b"../") || path.iter().any(|b| matches!(b, b'\n' | b'\r' | 0)) {
                out.insert(path.clone(), Blob::Missing);
                continue;
            }
            let mut spec = format!("{tree}:").into_bytes();
            spec.extend_from_slice(path);
            named.push((path, spec));
        }
        if named.is_empty() {
            return Ok(out);
        }
        let input = lines(named.iter().map(|(_, spec)| spec));
        let checked = self.judge(context.git.run(self.target(lease), "cat-file", &["--batch-check"], Some(&input), 1 << 20).await)?;
        let mut read = Vec::new();
        let mut total = 0;
        for ((path, spec), size) in named.iter().zip(sizes(&checked, named.len())?) {
            match size {
                None => drop(out.insert((*path).clone(), Blob::Missing)),
                Some(size) if size > max => drop(out.insert((*path).clone(), Blob::TooLarge)),
                Some(size) => {
                    total += size + 128;
                    read.push((*path, spec));
                }
            }
        }
        if read.is_empty() {
            return Ok(out);
        }
        let input = lines(read.iter().map(|(_, spec)| *spec));
        let bound = usize::try_from(total).map_err(|_| error::too_large("the files are too large to read"))?;
        let raw = Zeroizing::new(self.judge(context.git.run(self.target(lease), "cat-file", &["--batch"], Some(&input), bound).await)?);
        for ((path, _), blob) in read.iter().zip(batch(&raw, read.len())?) {
            out.insert((*path).clone(), blob);
        }
        Ok(out)
    }
}
