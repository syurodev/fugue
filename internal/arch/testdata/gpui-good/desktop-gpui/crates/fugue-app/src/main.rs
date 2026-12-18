//! The app.
//!
//! Purpose: frame and windows.
//! Owner: the app crate.
//! Callers: none, it is the binary.

// A seed is a hex constant, not a colour: 0xdeadbeef and 0xF06E2026 must not be flagged.
const SEED: u64 = 0xF06E2026;
const MASK: u32 = 0xdeadbeef;

// TODO(FUG-389): name the issue that tracks it.
#[allow(dead_code)]
fn unused() {}

fn main() {}

#[cfg(test)]
mod tests {
    #[allow(clippy::unwrap_used, reason = "a failing unwrap is a failing test")]
    #[test]
    fn it_parses() {
        "1".parse::<u8>().unwrap();
    }

    // A failing unwrap here is a failing test.
    #[allow(clippy::unwrap_used)]
    #[test]
    fn it_also_parses() {
        "2".parse::<u8>().unwrap();
    }
}
