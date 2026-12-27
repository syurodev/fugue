//! `ImportCandidates` (`import.go`, ssh.mdx §6): the hosts of `~/.ssh/config`. It reads that file
//! and the files it includes, only inside `~/.ssh`, within fixed limits. It saves nothing, writes
//! nothing and runs nothing. An answer carries line numbers and reason codes, never file content.

mod confined;
mod glob;
mod parse;

use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use fugue_platform::errcode::{Code, Error};

use self::confined::{Kind, Root};
use self::glob::{has_meta, Failed, Glob};
use self::parse::{Block, Env};
use crate::services::workspace::go_clean;

const MAX_FILE_BYTES: u64 = 256 * 1024;
/// The most files read in one import, the main file included.
const MAX_FILES: u32 = 8;
const MAX_DEPTH: u32 = 3;
const MAX_PATTERN_PARTS: usize = 8;
/// The most files all `Include` patterns of one import match.
const MAX_MATCHES: usize = 64;
/// The most hosts, and the most issues, of one answer.
const MAX_ENTRIES: usize = 4096;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub(crate) alias: String,
    pub(crate) host: String,
    pub(crate) port: u32,
    pub(crate) user: String,
    pub(crate) key_path: String,
    /// The first hop as written, for the client to match against other candidates.
    pub(crate) proxy_jump: String,
}

/// A part of the input that was skipped. `file` is 0 for the main file and counts the included
/// ones in reading order.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Issue {
    pub(crate) file: u32,
    pub(crate) line: u32,
    pub(crate) reason: &'static str,
}

#[derive(Debug, Default)]
pub(crate) struct Imported {
    pub(crate) candidates: Vec<Candidate>,
    pub(crate) issues: Vec<Issue>,
    /// A host was left out, which is said once.
    full: bool,
}

impl Imported {
    /// The limits of the files do not bound the answer: each alias of a line repeats the fields
    /// of its block.
    fn add(&mut self, candidate: Candidate, file: u32, line: u32) {
        if self.candidates.len() < MAX_ENTRIES {
            self.candidates.push(candidate);
        } else if !std::mem::replace(&mut self.full, true) {
            self.issues.push(Issue { file, line, reason: "too_many_hosts" });
        }
    }

    fn report(&mut self, file: u32, line: u32, reason: &'static str) {
        if self.issues.len() < MAX_ENTRIES {
            self.issues.push(Issue { file, line, reason });
        }
    }
}

struct Importer {
    env: Env,
    root: Root,
    /// The spellings of `~/.ssh` an absolute pattern may use.
    dirs: Vec<String>,
    out: Imported,
    /// The file that is being parsed.
    file: u32,
    files: u32,
    matches: usize,
    glob_ops: usize,
    glob_scanned: usize,
    /// The files that include the one that is being parsed, and that one.
    open: Vec<Identity>,
}

fn refused(line: u32, reason: &str) -> Error {
    Error::new(Code::SSHImportInvalid, format!("line {line}: {reason}"))
}

/// Device and inode.
type Identity = (u64, u64);

/// A file that was read, and which one it is.
type Contents = (Vec<u8>, Identity);

/// Refuses what is not a regular file or is over the size limit, and reads the rest.
fn read_opened(file: File) -> Result<Contents, &'static str> {
    let (size, identity) = regular(&file)?;
    Ok((read_capped(file, size)?, identity))
}

fn regular(file: &File) -> Result<(u64, Identity), &'static str> {
    let meta = file.metadata().ok().filter(|meta| meta.is_file()).ok_or("not_regular_file")?;
    if meta.len() > MAX_FILE_BYTES {
        return Err("file_too_large");
    }
    Ok((meta.len(), (meta.dev(), meta.ino())))
}

fn read_capped(file: File, size: u64) -> Result<Vec<u8>, &'static str> {
    let mut data = Vec::with_capacity(usize::try_from(size).unwrap_or_default());
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut data).map_err(|_| "unreadable")?;
    if data.len() as u64 > MAX_FILE_BYTES {
        return Err("file_too_large");
    }
    Ok(data)
}

/// The main file. It is opened inside `~/.ssh`. Only when that fails because it links out, as a
/// dotfiles manager does, is it resolved and opened inside the home directory. `None` when there
/// is none. Included files never get this freedom.
fn read_main(root: &Root, home: &str, ssh_dir: &str) -> Result<Option<Contents>, &'static str> {
    let error = match root.open_file(b"config") {
        Ok(file) => return read_opened(file).map(Some),
        Err(error) => error,
    };
    if error.kind() == io::ErrorKind::NotFound {
        return Ok(None);
    }
    let target = match Path::new(ssh_dir).join("config").canonicalize() {
        Ok(target) => target,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("unreadable"),
    };
    let real_home: PathBuf = Path::new(home).canonicalize().map_err(|_| "unreadable")?;
    let inside = target.strip_prefix(&real_home).map_err(|_| "config_outside_home")?;
    let inside = if inside.as_os_str().is_empty() { Path::new(".") } else { inside };
    let home = Root::open(&real_home).map_err(|_| "unreadable")?;
    let file = home.open_file(inside.as_os_str().as_encoded_bytes()).map_err(|_| "unreadable")?;
    read_opened(file).map(Some)
}

/// Go's `fs.ValidPath` of a cleaned relative path.
fn is_valid_path(path: &str) -> bool {
    path == "." || path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

/// Reads `<home>/.ssh/config`. A missing file is an empty result; a main file that is too large
/// or has an over-long line is refused.
pub(super) fn read(home: &Path, user: &str) -> Result<Imported, Error> {
    let Some(home) = home.to_str().filter(|home| !home.is_empty()) else {
        return Err(Error::new(Code::Unavailable, "the home directory is unknown"));
    };
    let ssh_dir = go_clean(&format!("{home}/.ssh"));
    let root = match Root::open(Path::new(&ssh_dir)) {
        Ok(root) => root,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Imported::default()),
        Err(_) => return Err(refused(0, "unreadable")),
    };
    let resolved = Path::new(&ssh_dir).canonicalize().ok().and_then(|dir| dir.to_str().map(str::to_owned));
    let mut dirs = vec![ssh_dir.clone()];
    dirs.extend(resolved.filter(|dir| *dir != ssh_dir));
    let Some((data, identity)) = read_main(&root, home, &ssh_dir).map_err(|reason| refused(0, reason))? else {
        return Ok(Imported::default());
    };
    let mut importer = Importer {
        env: Env { home: home.to_owned(), user: user.to_owned() },
        root,
        dirs,
        out: Imported::default(),
        file: 0,
        files: 1,
        matches: 0,
        glob_ops: 0,
        glob_scanned: 0,
        open: vec![identity],
    };
    importer.parse(&data, 0).map_err(|line| refused(line, "line_too_long"))?;
    Ok(importer.out)
}

impl Importer {
    fn report(&mut self, line: u32, reason: &'static str) {
        self.out.report(self.file, line, reason);
    }

    /// Parses one file. An error is the number of a line that is too long, and nothing of the
    /// file is taken then.
    fn parse(&mut self, data: &[u8], depth: u32) -> Result<(), u32> {
        // `None` before the first `Host`, after a `Match` and under a wildcard: those lines
        // apply to no candidate.
        let mut block: Option<Block> = None;
        for (at, raw) in parse::lines(data)?.into_iter().enumerate() {
            let Some((keyword, rest)) = parse::directive(raw) else { continue };
            let line = parse::number(at);
            match keyword.as_str() {
                "host" | "match" => {
                    self.finish(block.take());
                    if keyword == "host" {
                        block = Block::start(line, &rest);
                    } else {
                        self.report(line, "match_skipped");
                    }
                }
                // Said so that the owner knows the candidate may not connect as `ssh` would.
                "proxycommand" if !rest.eq_ignore_ascii_case("none") => self.report(line, "proxy_command_skipped"),
                "include" => self.include(line, depth, parse::tokens(&rest)),
                _ => {
                    if block.is_some() && keyword == "proxyjump" && rest.contains(',') {
                        self.report(line, "proxy_jump_hops_skipped");
                    }
                    if let Some(block) = &mut block {
                        block.set(&keyword, &rest);
                    }
                }
            }
        }
        self.finish(block);
        Ok(())
    }

    fn finish(&mut self, block: Option<Block>) {
        if let Some(block) = block {
            block.finish(&self.env, self.file, &mut self.out);
        }
    }

    /// An `Include` pattern as a path inside `~/.ssh`, or `None` when it points outside: such a
    /// pattern is never expanded.
    fn relative(&self, pattern: &str) -> Option<String> {
        let mut pattern = match pattern.strip_prefix("~/") {
            Some(rest) => go_clean(&format!("{}/{rest}", self.env.home)),
            None => pattern.to_owned(),
        };
        if pattern.starts_with('/') {
            let cleaned = go_clean(&pattern);
            let inside = self.dirs.iter().find_map(|dir| {
                if cleaned == *dir {
                    return Some(".");
                }
                let rest = cleaned.strip_prefix(dir.as_str())?.strip_prefix('/')?;
                (!rest.starts_with("..")).then_some(rest)
            });
            pattern = inside?.to_owned();
        }
        let pattern = go_clean(&pattern);
        is_valid_path(&pattern).then_some(pattern)
    }

    fn include(&mut self, line: u32, depth: u32, patterns: Vec<String>) {
        for pattern in patterns {
            if self.glob_ops > glob::MAX_OPS || self.glob_scanned > glob::MAX_SCANNED {
                self.report(line, "include_match_limit");
                return;
            }
            let Some(pattern) = self.relative(&pattern) else {
                self.report(line, "include_outside_ssh_dir");
                continue;
            };
            if pattern.split('/').count() > MAX_PATTERN_PARTS {
                self.report(line, "include_pattern_too_deep");
                continue;
            }
            self.expand(line, depth, &pattern);
        }
    }

    fn expand(&mut self, line: u32, depth: u32, pattern: &str) {
        let mut glob = Glob { root: &self.root, ops: &mut self.glob_ops, scanned: &mut self.glob_scanned };
        let found = match glob.expand(pattern.as_bytes()) {
            Ok(found) => found,
            Err(Failed::Budget) => return self.report(line, "include_match_limit"),
            Err(Failed::Matches) => {
                self.matches = MAX_MATCHES;
                return self.report(line, "include_match_limit");
            }
            Err(Failed::Pattern) => return self.report(line, "unreadable"),
        };
        if found.is_empty() && self.links_out(pattern) {
            return self.report(line, "include_not_found_or_outside");
        }
        if self.matches + found.len() > MAX_MATCHES {
            self.matches = MAX_MATCHES;
            return self.report(line, "include_match_limit");
        }
        self.matches += found.len();
        let mut found = found;
        found.sort_unstable();
        for path in found {
            self.include_one(line, depth, &path);
        }
    }

    /// Parses one matched file. The loop check comes before the file count, so that a loop does
    /// not use it up.
    fn include_one(&mut self, line: u32, depth: u32, path: &[u8]) {
        if depth + 1 > MAX_DEPTH {
            return self.report(line, "include_too_deep");
        }
        let Ok(file) = self.root.open_file(path) else {
            let outside = std::str::from_utf8(path).is_ok_and(|path| self.links_out(path));
            return self.report(line, if outside { "include_outside_ssh_dir" } else { "unreadable" });
        };
        let (size, identity) = match regular(&file) {
            Ok(found) => found,
            Err(reason) => return self.report(line, reason),
        };
        if self.open.contains(&identity) {
            return self.report(line, "include_loop");
        }
        if self.files >= MAX_FILES {
            return self.report(line, "include_file_limit");
        }
        self.files += 1;
        let data = match read_capped(file, size) {
            Ok(data) => data,
            Err(reason) => return self.report(line, reason),
        };
        self.open.push(identity);
        let including = std::mem::replace(&mut self.file, self.files - 1);
        if let Err(long) = self.parse(&data, depth + 1) {
            self.report(long, "line_too_long");
        }
        self.file = including;
        self.open.pop();
    }

    /// The literal head of a pattern goes through a link that leaves `~/.ssh`, which is why it
    /// matched nothing.
    fn links_out(&self, pattern: &str) -> bool {
        let mut head = String::new();
        for part in pattern.split('/') {
            if has_meta(part.as_bytes()) {
                return false;
            }
            if !head.is_empty() {
                head.push('/');
            }
            head.push_str(part);
            match self.root.lstat(head.as_bytes()) {
                Ok(Kind::Link) if self.root.stat(head.as_bytes()).is_err() => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
        false
    }
}
