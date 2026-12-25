//! The subset of gitignore used by the file tree and Quick open: comments, `!`, a trailing `/`,
//! anchoring, `*`, `?`, classes, `**` and escapes. `files.exclude` wins over a negation, and
//! `.git` is always ignored.

use std::os::fd::AsFd;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use regex::{Regex, RegexBuilder};

use crate::fsys;

const FILE_MAX: usize = 256 << 10;
const RULES_MAX: usize = 4000;
const PATTERN_MAX: usize = 256;
const WILDCARDS_MAX: usize = 16;
/// The work one walk spends on the rules of `.gitignore` files: pattern bytes times path bytes,
/// and [`COMPILE_WEIGHT`] for each byte compiled. The files come from the repository, so without a
/// bound they could hold a listing for minutes. About two seconds of matching.
const BUDGET: usize = 1 << 28;
const COMPILE_WEIGHT: usize = 64;

#[derive(Clone)]
struct Rule {
    re: Regex,
    /// Text every match ends with, checked before the expression runs.
    tail: String,
    cost: usize,
    negate: bool,
    dir_only: bool,
}

/// The rules of one file and the directory below the root they are anchored to.
#[derive(Clone, Default)]
struct Layer {
    base: String,
    rules: Vec<Rule>,
}

impl Layer {
    /// The last rule that matches; rules the budget no longer covers do not.
    fn verdict(&self, path: &str, is_dir: bool, budget: &AtomicUsize) -> Option<bool> {
        let below = match self.base.as_str() {
            "" => path,
            base => path.strip_prefix(base)?.strip_prefix('/')?,
        };
        let matches = |rule: &&Rule| {
            (is_dir || !rule.dir_only)
                && below.ends_with(&rule.tail)
                && spend(budget, rule.cost.saturating_mul(below.len()))
                && rule.re.is_match(below)
        };
        self.rules.iter().rev().find(matches).map(|rule| !rule.negate)
    }
}

/// The layers that apply below one directory, shallow to deep.
#[derive(Clone)]
pub(crate) struct Stack {
    exclude: Arc<Layer>,
    layers: Vec<Arc<Layer>>,
    /// Shared by every clone, so that a whole walk has one budget.
    budget: Arc<AtomicUsize>,
}

fn spend(budget: &AtomicUsize, cost: usize) -> bool {
    budget.try_update(Ordering::Relaxed, Ordering::Relaxed, |left| left.checked_sub(cost)).is_ok()
}

impl Stack {
    pub(crate) fn new(exclude: &[String]) -> Self {
        Self::with_budget(exclude, BUDGET)
    }

    pub(crate) fn with_budget(exclude: &[String], budget: usize) -> Self {
        // `files.exclude` is the user's own: no entry of it is left out or counted.
        let exclude =
            Layer { base: String::new(), rules: exclude.iter().flat_map(|e| e.split('\n')).filter_map(|e| parse_line(e, None)).collect() };
        Self { exclude: Arc::new(exclude), layers: Vec::new(), budget: Arc::new(AtomicUsize::new(budget)) }
    }

    /// The stack with the `.gitignore` of the open directory `dir`, found at `base`.
    pub(crate) fn with_dir(&self, dir: std::os::fd::BorrowedFd<'_>, base: &str) -> Self {
        let mut out = self.clone();
        let text =
            fsys::open_regular_at(dir, ".gitignore".as_ref()).ok().and_then(|(mut file, _)| fsys::read_up_to(&mut file, FILE_MAX).ok());
        if let Some(text) = text {
            let layer = parse(base, &String::from_utf8_lossy(&text), &out.budget);
            if !layer.rules.is_empty() {
                out.layers.push(Arc::new(layer));
            }
        }
        out
    }

    /// The stack for the entries of the directory `names` below `root`, and whether that
    /// directory is itself in an ignored one.
    pub(crate) fn at(root: &Path, exclude: &[String], names: &[String]) -> (Self, bool) {
        let stack = Self::new(exclude);
        let Ok(mut chain) = fsys::open_canonical_dir(root) else {
            return (stack, false);
        };
        let Some(mut dir) = chain.pop() else {
            return (stack, false);
        };
        let mut stack = stack.with_dir(dir.as_fd(), "");
        let mut prefix = String::new();
        for name in names {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(name);
            if stack.ignored(&prefix, true) {
                return (stack, true);
            }
            let Ok(next) = fsys::open_dir_at(dir.as_fd(), name.as_ref()) else {
                break;
            };
            dir = next;
            stack = stack.with_dir(dir.as_fd(), &prefix);
        }
        (stack, false)
    }

    /// Whether `path`, relative to the root, is ignored. The directories above it are not asked.
    pub(crate) fn ignored(&self, path: &str, is_dir: bool) -> bool {
        if path.split('/').any(|part| part == ".git") || self.exclude.verdict(path, is_dir, &AtomicUsize::new(usize::MAX)) == Some(true) {
            return true;
        }
        self.layers.iter().rev().find_map(|layer| layer.verdict(path, is_dir, &self.budget)).unwrap_or(false)
    }
}

fn parse(base: &str, text: &str, budget: &AtomicUsize) -> Layer {
    let rules = text.split('\n').filter_map(|line| parse_line(line, Some(budget))).take(RULES_MAX).collect();
    Layer { base: base.to_owned(), rules }
}

/// `budget` bounds the lines of a `.gitignore`, which the repository writes.
fn parse_line(line: &str, budget: Option<&AtomicUsize>) -> Option<Rule> {
    let mut line = line.trim_end_matches('\r');
    while line.ends_with(' ') && !line.ends_with("\\ ") {
        line = &line[..line.len() - 1];
    }
    if line.is_empty() || line.starts_with('#') || (budget.is_some() && line.len() > PATTERN_MAX) {
        return None;
    }
    let negate = line.starts_with('!');
    let line = if negate { &line[1..] } else { line };
    let dir_only = line.ends_with('/');
    let line = if dir_only { line.trim_end_matches('/') } else { line };
    let anchored = line.contains('/');
    let line = line.strip_prefix('/').unwrap_or(line);
    let wildcards = line.bytes().filter(|b| matches!(b, b'*' | b'?' | b'[')).count();
    let refused = |budget| wildcards > WILDCARDS_MAX || !spend(budget, line.len() * COMPILE_WEIGHT);
    if line.is_empty() || budget.is_some_and(refused) {
        return None;
    }
    // `**/` can match nothing, so a slash at the start of the last literal run is not required.
    let tail = line.rsplit(['*', '?', '[', ']', '\\']).next().unwrap_or_default().trim_start_matches('/').to_owned();
    let cost = line.len();
    let re = RegexBuilder::new(&to_regex(line, anchored)).size_limit(if budget.is_some() { 1 << 16 } else { 1 << 24 }).build().ok()?;
    Some(Rule { re, tail, cost, negate, dir_only })
}

fn to_regex(pattern: &str, anchored: bool) -> String {
    let p: Vec<char> = pattern.chars().collect();
    let mut out = String::from(if anchored { "^" } else { "^(?:.*/)?" });
    let mut i = 0;
    while i < p.len() {
        match p[i] {
            '*' if p.get(i + 1) == Some(&'*') => {
                let at_start = i == 0 || p[i - 1] == '/';
                let end = i + 2;
                if at_start && p.get(end) == Some(&'/') {
                    out.push_str("(?:.*/)?");
                    i = end + 1;
                } else {
                    out.push_str(if at_start && end == p.len() { ".+" } else { "[^/]*" });
                    i = end;
                }
                continue;
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '[' => match class_end(&p, i) {
                Some(end) => {
                    class(&mut out, &p[i + 1..end]);
                    i = end + 1;
                    continue;
                }
                None => out.push_str("\\["),
            },
            '\\' => match p.get(i + 1) {
                Some(next) => {
                    out.push_str(&regex::escape(&next.to_string()));
                    i += 2;
                    continue;
                }
                None => out.push_str("\\\\"),
            },
            c => out.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    out.push('$');
    out
}

fn class_end(p: &[char], open: usize) -> Option<usize> {
    let mut j = open + 1;
    if matches!(p.get(j), Some('!' | '^')) {
        j += 1;
    }
    if p.get(j) == Some(&']') {
        j += 1;
    }
    while j < p.len() {
        match p[j] {
            '\\' => j += 1,
            ']' => return Some(j),
            _ => {}
        }
        j += 1;
    }
    None
}

/// A class as Go reads it: the set operators of this regex engine are plain characters.
fn class(out: &mut String, body: &[char]) {
    out.push('[');
    let mut previous = ' ';
    let mut escaped = false;
    for (i, &c) in body.iter().enumerate() {
        if i == 0 && c == '!' {
            out.push('^');
            continue;
        }
        // A leading `-` is a character, and may start a range.
        let leading = c == '-' && out.ends_with(['[', '^']);
        if !escaped && (leading || matches!(c, '[' | '&' | '~') || (c == '-' && previous == '-')) {
            out.push('\\');
        }
        escaped = !escaped && c == '\\';
        out.push(c);
        previous = if leading { ' ' } else { c };
    }
    out.push(']');
}

#[cfg(test)]
mod budget_tests {
    use super::*;

    fn rules(text: &str, budget: usize) -> Stack {
        let mut stack = Stack::with_budget(&["kept".to_owned()], budget);
        let layer = parse("", text, &stack.budget);
        stack.layers.push(Arc::new(layer));
        stack
    }

    #[test]
    fn a_walk_stops_matching_when_its_budget_is_spent() {
        // Three units a byte of path, and the compilation.
        let budget = 3 * COMPILE_WEIGHT + 2 * 3 * 5;
        let stack = rules("a?c", budget);
        let walk = stack.clone();
        assert!(stack.ignored("d/abc", false) && walk.ignored("d/abc", false));
        assert!(!stack.ignored("d/abc", false), "the budget is shared and spent");
        assert!(stack.ignored("kept", false), "files.exclude is not counted");
    }

    #[test]
    fn a_pattern_that_costs_too_much_is_left_out() {
        let long = "a".repeat(PATTERN_MAX + 1);
        let wild = "*a".repeat(WILDCARDS_MAX + 1);
        let stack = rules(&format!("{long}\n{wild}\n"), BUDGET);
        assert!(!stack.ignored(&long, false));
        assert!(!stack.ignored(&wild.replace('*', ""), false));
    }

    #[test]
    fn the_literal_tail_never_hides_a_match() {
        let stack = rules("**/a\nsub/**/b\n*.log\nx[0-9]\n", BUDGET);
        for path in ["a", "d/a", "sub/b", "sub/d/b", "d/e.log", "x1"] {
            assert!(stack.ignored(path, false), "{path}");
        }
    }

    #[test]
    fn an_exclude_entry_of_the_user_is_never_left_out() {
        let long = format!("{}/hidden", "a".repeat(PATTERN_MAX));
        let wild = "*a".repeat(WILDCARDS_MAX + 1);
        let stack = Stack::new(&[long.clone(), wild.clone()]);
        assert!(stack.ignored(&long, false));
        assert!(stack.ignored(&wild.replace('*', "x"), false));
    }
}
