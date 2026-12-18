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
