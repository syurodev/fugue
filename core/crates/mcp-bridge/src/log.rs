//! Stderr log lines of the bridge. Stdout is the MCP channel, and stderr belongs to the vendor CLI, so a
//! line carries only a fixed message and a code name: never a token, a path or a payload.

use std::io::Write;

pub fn error(message: &'static str, code: &'static str) {
    write_line("ERROR", message, code);
}

pub fn warn(message: &'static str, code: &'static str) {
    write_line("WARN", message, code);
}

fn write_line(level: &'static str, message: &'static str, code: &'static str) {
    // A closed stderr is nothing the bridge can report or act on.
    let _ = writeln!(std::io::stderr(), r#"{{"level":"{level}","msg":"{message}","code":"{code}"}}"#);
}
