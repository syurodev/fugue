//! Parsers of the `/proc` and cgroup files.

/// The fields of one `/proc/<pid>/stat` line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stat {
    pub pid: i32,
    pub ppid: i32,
    pub pgid: i32,
    pub start_time: u64,
    /// Running, as opposed to a zombie or a process being removed.
    pub live: bool,
    pub kernel_thread: bool,
}

const PF_KTHREAD: u64 = 0x0020_0000;

/// Parses a stat line. The command name (field 2, in parentheses) may hold anything, so the rest
/// starts after the last `)`. `None` is a malformed line.
pub(crate) fn parse_stat(line: &str) -> Option<Stat> {
    let open = line.find('(')?;
    let close = line.rfind(')')?;
    if open == 0 || close <= open || close + 2 >= line.len() {
        return None;
    }
    let pid: i32 = line[..open].trim().parse().ok().filter(|pid| *pid > 0)?;
    // rest[0] is the state (field 3), so field n is rest[n - 3].
    let rest: Vec<&str> = line[close + 1..].split_ascii_whitespace().take(20).collect();
    if rest.len() < 20 {
        return None;
    }
    let number = |index: usize| rest[index].parse::<i32>().ok().filter(|value| *value >= 0);
    let kernel_thread = rest[6].parse::<u64>().is_ok_and(|flags| flags & PF_KTHREAD != 0);
    // Decided first: a process being removed has no thread left and prints `-1` for its group,
    // which must read as an exit and not as a line that cannot be read.
    let live = rest[17] != "0" && is_live(rest[0], rest[17]);
    let (ppid, pgid) = match (number(1), number(2)) {
        (Some(ppid), Some(pgid)) => (ppid, pgid),
        _ if !live => (0, 0),
        _ => return None,
    };
    let start_time = rest[19].parse().ok().filter(|start| *start > 0)?;
    Some(Stat { pid, ppid, pgid, start_time, live, kernel_thread })
}

/// The state is that of the main thread only: a process whose main thread alone has exited reads
/// `Z` while its other threads run and fork.
fn is_live(state: &str, threads: &str) -> bool {
    match state {
        "Z" => threads.parse::<u64>().is_ok_and(|threads| threads > 1),
        "X" | "x" => false,
        other => other.len() == 1,
    }
}

pub(crate) fn linux_token(boot_id: &str, start_time: u64) -> String {
    format!("{boot_id}:{start_time}")
}

/// Whether a macOS token, `<seconds>.<microseconds>`, names a start before `init`, the start of
/// pid 1: a process of an earlier boot.
#[cfg(any(test, target_os = "macos"))]
pub(crate) fn started_before(token: &str, init: (i64, i64)) -> bool {
    let parsed = token.split_once('.').and_then(|(secs, micros)| Some((secs.parse().ok()?, micros.parse().ok()?)));
    parsed.is_some_and(|started: (i64, i64)| started.0 > 0 && started < init)
}

/// The boot id of a token [`linux_token`] made. Any other spelling is refused: it would match no
/// live process, which would read as gone while the leader runs.
pub(crate) fn token_boot_id(token: &str) -> Option<&str> {
    let (boot_id, start) = token.split_once(':')?;
    if boot_id.is_empty() || boot_id.contains([' ', '\t', '\r', '\n']) {
        return None;
    }
    let number: u64 = start.parse().ok()?;
    (number != 0 && number.to_string() == start).then_some(boot_id)
}

/// The path of the v2 line of a `/proc/<pid>/cgroup` if it ends in `unit`.
pub(crate) fn cgroup_path_of_unit<'a>(content: &'a str, unit: &str) -> Option<&'a str> {
    if unit.is_empty() || unit.contains('/') || unit.contains("..") {
        return None;
    }
    content.lines().filter_map(|line| line.trim().strip_prefix("0::/")).find_map(|rel| {
        let rel = rel.strip_suffix('/').unwrap_or(rel);
        let ends = rel == unit || rel.strip_suffix(unit).is_some_and(|parent| parent.ends_with('/'));
        ends.then_some(rel)
    })
}

/// Whether `cgroup.events` says `populated 0`.
pub(crate) fn events_unpopulated(content: &str) -> bool {
    content.lines().any(|line| line.split_ascii_whitespace().eq(["populated", "0"]))
}

/// The members a `cgroup.procs` lists. `None` if any line is not a pid.
pub(crate) fn parse_procs(content: &str) -> Option<Vec<i32>> {
    content.lines().map(str::trim).filter(|line| !line.is_empty()).map(|line| line.parse::<i32>().ok().filter(|pid| *pid > 0)).collect()
}

/// The cgroup of the user's systemd manager (`.../user@<uid>.service`) as `/proc/self/cgroup`
/// places it, or at its usual place when the host runs outside it.
pub(crate) fn user_manager_path(content: &str, uid: u32) -> Option<String> {
    let service = format!("user@{uid}.service");
    let slice = format!("user-{uid}.slice");
    let mut has_v2 = false;
    for rel in content.lines().filter_map(|line| line.trim().strip_prefix("0::/")) {
        has_v2 = true;
        if let Some(found) = match_segments(rel, &service, &slice) {
            return Some(found);
        }
    }
    has_v2.then(|| format!("user.slice/{slice}/{service}"))
}

fn match_segments(rel: &str, service: &str, slice: &str) -> Option<String> {
    let parts: Vec<&str> = rel.trim_matches('/').split('/').collect();
    if parts.iter().any(|part| matches!(*part, "" | "." | "..")) {
        return None;
    }
    if let Some(at) = parts.iter().position(|part| *part == service) {
        return Some(parts[..=at].join("/"));
    }
    let at = parts.iter().position(|part| *part == slice)?;
    Some(format!("{}/{service}", parts[..=at].join("/")))
}
