//! Purpose: Fixture binary that installs the panic hook too late.
//! Owner: Fugue core maintainers.
//! Callers: Fixture tests only.

fn main() {
    start();
    fugue_platform::panics::install();
}

fn start() {}
