//! Environment switches shared by the store and the app.

/// Reads a boolean switch: `1/true/yes/on` or `0/false/no/off`, case-insensitive. Unset gives `default`;
/// any other value warns once on stderr and also gives `default`.
pub fn env_flag(name: &str, default: bool) -> bool {
    let Ok(raw) = std::env::var(name) else { return default };
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => true,
        "0" | "false" | "no" | "off" => false,
        _ => {
            eprintln!("{name}={raw:?} is not a boolean (use 1/true/yes/on or 0/false/no/off); using the default {default}");
            default
        }
    }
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
