//! Environment switches shared by the store and the app.

/// Reads a boolean switch: `1/true/yes/on` or `0/false/no/off`, case-insensitive. Unset gives `default`;
/// any other value warns once on stderr and also gives `default`.
pub fn env_flag(name: &str, default: bool) -> bool {
    env_switch(name).unwrap_or(default)
}

/// Like [`env_flag`] with no default: `None` when the variable is unset or (after one warning) not a boolean.
pub fn env_switch(name: &str) -> Option<bool> {
    let raw = std::env::var(name).ok()?;
    let parsed = parse_switch(&raw);
    if parsed.is_none() {
        eprintln!("{name}={raw:?} is not a boolean (use 1/true/yes/on or 0/false/no/off); ignored");
    }
    parsed
}

fn parse_switch(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// `FUGUE_DEMO_TURN=tail|sent|up`: play the scripted turn (FUG-643) for a reader who is there. Any other value warns.
pub fn demo_reader() -> Option<crate::demo_turn_script::DemoReader> {
    let raw = std::env::var("FUGUE_DEMO_TURN").ok()?;
    let parsed = crate::demo_turn_script::DemoReader::parse(&raw);
    if parsed.is_none() {
        eprintln!("FUGUE_DEMO_TURN={raw:?} is not tail, sent or up; ignored");
    }
    parsed
}

/// Whether `FUGUE_PERF` asks for timing output.
pub fn perf_enabled() -> bool {
    env_flag("FUGUE_PERF", false)
}

/// The session whose transcript holds 10,000 items and streams in the ES-E01 full-load state.
pub const LOAD_STREAMING_SESSION: &str = "load-s1";
/// The session whose transcript ends in the large diff in the ES-E01 full-load state.
pub const LOAD_DIFF_SESSION: &str = "load-s2";
/// Items of every other session in the full-load state (they do not stream).
pub const LOAD_QUIET_HISTORY: usize = 1_000;
/// Lines of the large diff.
pub const LOAD_DIFF_LINES: usize = 2_000;

/// Whether `FUGUE_LOAD=full` asks for the ES-E01 full-load state. Demo only: the app never reads it with a host.
pub fn full_load() -> bool {
    std::env::var("FUGUE_LOAD").is_ok_and(|raw| raw.trim().eq_ignore_ascii_case("full"))
}

#[cfg(test)]
mod tests {
    use super::parse_switch;

    #[test]
    fn a_switch_reads_its_spellings_and_nothing_else() {
        for on in ["1", "true", "YES", " on "] {
            assert_eq!(parse_switch(on), Some(true), "{on:?}");
        }
        for off in ["0", "False", "no", "off"] {
            assert_eq!(parse_switch(off), Some(false), "{off:?}");
        }
        for other in ["", "2", "reduce"] {
            assert_eq!(parse_switch(other), None, "{other:?}");
        }
    }
}
