//! Purpose: Fixture crate for arch tests.
//! Owner: Fugue core maintainers.
//! Callers: Fixture tests only.

pub fn ok() {}

fn main() {
    fugue_platform::panics::install();
    ok();
}
