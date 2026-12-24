//! Keeps panic values off stderr. Rust's default hook prints the value before any `catch_unwind`
//! sees it, and the value may hold a secret.

use std::io::Write;
use std::panic;
use std::thread;

/// Sets the process-wide panic hook, which prints the thread, the tokio task and the source
/// location only. Every binary of the core calls it first in `main`; nothing else may set a hook
/// (`clippy.toml`).
// The one place the hook is set.
#[allow(clippy::disallowed_methods)]
pub fn install() {
    panic::set_hook(Box::new(|info| {
        let thread = thread::current();
        let thread = thread.name().unwrap_or("unnamed");
        let task = tokio::task::try_id().map(|id| format!(" task {id}")).unwrap_or_default();
        let location = info.location().map(ToString::to_string).unwrap_or_default();
        // A closed stderr leaves nothing to report to.
        let _ = writeln!(std::io::stderr(), "thread {thread}{task} panicked at {location}");
    }));
}
