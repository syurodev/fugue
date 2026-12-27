//! Go's `path.Match` and `fs.Glob` over a [`Root`], with the work of every glob of one import
//! counted against one budget: symlinks inside `~/.ssh` can loop.

use super::confined::Root;

/// The most directory operations all `Include` globs of one import cause together.
pub(super) const MAX_OPS: usize = 16 * 1024;
/// The most entries of one directory that are looked at.
const MAX_ENTRIES: usize = 16 * 1024;
/// The most paths one level of a pattern matches: links inside `~/.ssh` can multiply them. It is
/// the budget, since each path of a level costs the next one an operation.
const MAX_FOUND: usize = MAX_OPS;
/// The most directory entries all `Include` globs of one import look at together: links inside
/// `~/.ssh` can list one directory again for every entry of it.
pub(super) const MAX_SCANNED: usize = 256 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Failed {
    /// The pattern does not parse.
    Pattern,
    /// The budget is spent.
    Budget,
    /// A level of the pattern matches too much.
    Matches,
}

/// Go's `utf8.DecodeRune`: an invalid byte is U+FFFD of width 1.
fn rune(text: &[u8]) -> (char, usize) {
    let head = &text[..text.len().min(4)];
    let valid = match std::str::from_utf8(head) {
        Ok(valid) => valid,
        Err(error) => std::str::from_utf8(&head[..error.valid_up_to()]).unwrap_or_default(),
    };
    valid.chars().next().map_or(('\u{fffd}', 1), |c| (c, c.len_utf8()))
}

/// The leading `*`s and the text up to the next one.
fn scan_chunk(mut pattern: &[u8]) -> (bool, &[u8], &[u8]) {
    let mut star = false;
    while let [b'*', rest @ ..] = pattern {
        (pattern, star) = (rest, true);
    }
    let (mut in_range, mut i) = (false, 0);
    while i < pattern.len() {
        match pattern[i] {
            b'\\' if i + 1 < pattern.len() => i += 1,
            b'[' => in_range = true,
            b']' => in_range = false,
            b'*' if !in_range => return (star, &pattern[..i], &pattern[i..]),
            _ => {}
        }
        i += 1;
    }
    (star, pattern, b"")
}

/// One bound of a character class.
fn class_char(chunk: &[u8]) -> Result<(char, &[u8]), Failed> {
    let chunk = match chunk {
        [] | [b'-' | b']', ..] => return Err(Failed::Pattern),
        [b'\\'] => return Err(Failed::Pattern),
        [b'\\', rest @ ..] => rest,
        _ => chunk,
    };
    let (c, width) = rune(chunk);
    let rest = &chunk[width..];
    if (c == '\u{fffd}' && width == 1) || rest.is_empty() {
        return Err(Failed::Pattern);
    }
    Ok((c, rest))
}

/// What is left of `text` after `chunk`, which holds no `*`. It goes on after a mismatch, so
/// that a bad pattern is always reported.
fn match_chunk<'t>(mut chunk: &[u8], mut text: &'t [u8]) -> Result<Option<&'t [u8]>, Failed> {
    let mut failed = false;
    while let Some(&first) = chunk.first() {
        failed |= text.is_empty();
        match first {
            b'[' => {
                let mut c = '\0';
                if !failed {
                    let (decoded, width) = rune(text);
                    (c, text) = (decoded, &text[width..]);
                }
                chunk = &chunk[1..];
                let negated = chunk.first() == Some(&b'^');
                if negated {
                    chunk = &chunk[1..];
                }
                let (mut matched, mut ranges) = (false, 0);
                loop {
                    if ranges > 0 && chunk.first() == Some(&b']') {
                        chunk = &chunk[1..];
                        break;
                    }
                    let (low, rest) = class_char(chunk)?;
                    (chunk, ranges) = (rest, ranges + 1);
                    let mut high = low;
                    if chunk.first() == Some(&b'-') {
                        (high, chunk) = class_char(&chunk[1..])?;
                    }
                    matched |= low <= c && c <= high;
                }
                failed |= matched == negated;
            }
            b'?' => {
                if !failed {
                    failed = text[0] == b'/';
                    text = &text[rune(text).1..];
                }
                chunk = &chunk[1..];
            }
            _ => {
                if first == b'\\' {
                    chunk = &chunk[1..];
                    if chunk.is_empty() {
                        return Err(Failed::Pattern);
                    }
                }
                if !failed {
                    failed = chunk[0] != text[0];
                    text = &text[1..];
                }
                chunk = &chunk[1..];
            }
        }
    }
    Ok((!failed).then_some(text))
}

/// Go's `path.Match`.
pub(super) fn matches(mut pattern: &[u8], mut name: &[u8]) -> Result<bool, Failed> {
    'pattern: while !pattern.is_empty() {
        let (star, chunk, rest) = scan_chunk(pattern);
        pattern = rest;
        if star && chunk.is_empty() {
            return Ok(!name.contains(&b'/'));
        }
        if let Some(left) = match_chunk(chunk, name)? {
            if left.is_empty() || !pattern.is_empty() {
                name = left;
                continue;
            }
        }
        if star {
            let mut i = 0;
            while i < name.len() && name[i] != b'/' {
                if let Some(left) = match_chunk(chunk, &name[i + 1..])? {
                    if !(pattern.is_empty() && !left.is_empty()) {
                        name = left;
                        continue 'pattern;
                    }
                }
                i += 1;
            }
        }
        while !pattern.is_empty() {
            let (_, chunk, rest) = scan_chunk(pattern);
            pattern = rest;
            match_chunk(chunk, b"")?;
        }
        return Ok(false);
    }
    Ok(name.is_empty())
}

pub(super) fn has_meta(pattern: &[u8]) -> bool {
    pattern.iter().any(|b| matches!(b, b'*' | b'?' | b'[' | b'\\'))
}

/// The globs of one import.
pub(super) struct Glob<'a> {
    pub(super) root: &'a Root,
    pub(super) ops: &'a mut usize,
    /// The directory entries looked at.
    pub(super) scanned: &'a mut usize,
}

impl Glob<'_> {
    fn count(&mut self) -> Result<(), Failed> {
        *self.ops += 1;
        if *self.ops > MAX_OPS {
            return Err(Failed::Budget);
        }
        Ok(())
    }

    /// Go's `fs.Glob`: what cannot be read matches nothing.
    pub(super) fn expand(&mut self, pattern: &[u8]) -> Result<Vec<Vec<u8>>, Failed> {
        matches(pattern, b"")?;
        if !has_meta(pattern) {
            self.count()?;
            let there = std::str::from_utf8(pattern).is_ok() && self.root.stat(pattern).is_ok();
            return Ok(if there { vec![pattern.to_vec()] } else { Vec::new() });
        }
        let (dir, file) = match pattern.iter().rposition(|b| *b == b'/') {
            Some(at) => (&pattern[..at], &pattern[at + 1..]),
            None => (&b"."[..], pattern),
        };
        let mut found = Vec::new();
        if !has_meta(dir) {
            self.one(dir, file, &mut found)?;
            return Ok(found);
        }
        for dir in self.expand(dir)? {
            self.one(&dir, file, &mut found)?;
        }
        Ok(found)
    }

    fn one(&mut self, dir: &[u8], pattern: &[u8], found: &mut Vec<Vec<u8>>) -> Result<(), Failed> {
        self.count()?;
        // As Go's file system over a root, which names no path that is not UTF-8.
        if std::str::from_utf8(dir).is_err() {
            return Ok(());
        }
        let Ok(names) = self.root.names(dir, MAX_ENTRIES) else { return Ok(()) };
        // More than is looked at counts as a spent budget, so that it is said. It was read all the
        // same.
        *self.scanned += names.as_ref().map_or(MAX_ENTRIES, Vec::len);
        if *self.scanned > MAX_SCANNED {
            return Err(Failed::Budget);
        }
        for name in names.ok_or(Failed::Budget)? {
            if matches(pattern, &name)? {
                if found.len() == MAX_FOUND {
                    return Err(Failed::Matches);
                }
                found.push(if dir == b"." { name } else { [dir, b"/", &name].concat() });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_glob_stops_at_its_budget() {
        let dir = std::env::temp_dir().join(format!("fugue-ssh-glob-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a", "b", "c", "d"] {
            std::os::unix::fs::symlink(".", dir.join(name)).unwrap();
        }
        let root = Root::open(&dir).unwrap();
        let mut ops = 0;
        let found = Glob { root: &root, ops: &mut ops, scanned: &mut 0 }.expand(b"*/*/*/*/*/*/*/none");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((found.map(|f| f.len()), ops), (Err(Failed::Budget), MAX_OPS + 1));
    }

    #[test]
    fn a_glob_holds_a_bounded_number_of_matches() {
        let dir = std::env::temp_dir().join(format!("fugue-ssh-found-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Each of them leads back, so two levels match their square.
        let links = 128;
        assert_eq!(links * links, MAX_FOUND);
        for n in 0..links {
            std::os::unix::fs::symlink(".", dir.join(format!("l{n}"))).unwrap();
        }
        let root = Root::open(&dir).unwrap();
        let expand = |pattern: &[u8]| Glob { root: &root, ops: &mut 0, scanned: &mut 0 }.expand(pattern).map(|found| found.len());
        let within = expand(b"*/*");
        std::os::unix::fs::symlink(".", dir.join("one-more")).unwrap();
        // The last level of a pattern, and a level before it that would match nothing in the end.
        let beyond = (expand(b"*/*"), expand(b"*/*/none"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((within, beyond), (Ok(MAX_FOUND), (Err(Failed::Matches), Err(Failed::Matches))));
    }

    #[test]
    fn a_glob_looks_at_a_bounded_number_of_entries() {
        let dir = std::env::temp_dir().join(format!("fugue-ssh-scanned-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let links = 1000;
        for n in 0..links {
            std::os::unix::fs::symlink(".", dir.join(format!("l{n}"))).unwrap();
        }
        let root = Root::open(&dir).unwrap();
        // Nothing matches, so neither the matches nor the listings end it first.
        let (mut ops, mut scanned) = (0, 0);
        let found = Glob { root: &root, ops: &mut ops, scanned: &mut scanned }.expand(b"*/none*");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found.map(|f| f.len()), Err(Failed::Budget));
        // The listing that went over the bound is the last one.
        assert!(scanned <= MAX_SCANNED + links && ops < MAX_OPS, "{scanned} entries in {ops} listings");
    }

    /// The answers of Go's `path.Match` for the same pairs.
    #[test]
    fn a_pattern_matches_what_go_matches() {
        let cases: &[(&str, &str, Result<bool, Failed>)] = &[
            ("abc", "abc", Ok(true)),
            ("*", "abc", Ok(true)),
            ("*c", "abc", Ok(true)),
            ("a*", "a", Ok(true)),
            ("a*", "abc", Ok(true)),
            ("a*", "ab/c", Ok(false)),
            ("a*/b", "abc/b", Ok(true)),
            ("a*/b", "a/c/b", Ok(false)),
            ("a*b*c*d*e*/f", "axbxcxdxe/f", Ok(true)),
            ("a*b*c*d*e*/f", "axbxcxdxexxx/f", Ok(true)),
            ("a*b*c*d*e*/f", "axbxcxdxe/xxx/f", Ok(false)),
            ("a*b?c*x", "abxbbxdbxebxczzx", Ok(true)),
            ("a*b?c*x", "abxbbxdbxebxczzy", Ok(false)),
            ("ab[c]", "abc", Ok(true)),
            ("ab[b-d]", "abc", Ok(true)),
            ("ab[e-g]", "abc", Ok(false)),
            ("ab[^c]", "abc", Ok(false)),
            ("ab[^e-g]", "abc", Ok(true)),
            ("a\\*b", "a*b", Ok(true)),
            ("a\\*b", "ab", Ok(false)),
            ("a?b", "a☺b", Ok(true)),
            ("a[^a]b", "a☺b", Ok(true)),
            ("a???b", "a☺b", Ok(false)),
            ("a?b", "a/b", Ok(false)),
            ("a*b", "a/b", Ok(false)),
            ("[\\]a]", "]", Ok(true)),
            ("[\\-]", "-", Ok(true)),
            ("[x\\-]", "x", Ok(true)),
            ("[x\\-]", "z", Ok(false)),
            ("[\\-x]", "a", Ok(false)),
            ("[]a]", "]", Err(Failed::Pattern)),
            ("[-]", "-", Err(Failed::Pattern)),
            ("[x-]", "x", Err(Failed::Pattern)),
            ("[-x]", "x", Err(Failed::Pattern)),
            ("\\", "a", Err(Failed::Pattern)),
            ("[a-b-c]", "a", Err(Failed::Pattern)),
            ("[", "a", Err(Failed::Pattern)),
            ("[^", "a", Err(Failed::Pattern)),
            ("[^bc", "a", Err(Failed::Pattern)),
            ("a[", "a", Err(Failed::Pattern)),
            ("a[", "x", Err(Failed::Pattern)),
            ("*x", "xxx", Ok(true)),
        ];
        for (pattern, name, want) in cases {
            assert_eq!(matches(pattern.as_bytes(), name.as_bytes()), *want, "{pattern} {name}");
        }
    }
}
