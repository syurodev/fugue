//! The child: it takes its limits, reads one request, writes one frame and ends. It opens no window, no socket and no
//! log, starts no process, and its panics go nowhere (the parent gives it no error output).

use std::io::{self, Read, Write};
use std::process::ExitCode;

use rustix::process::{setrlimit, Resource, Rlimit};

use super::render::{render, Fonts};
use super::wire::{read_request, write_answer};

/// Data of the process, anonymous mappings with it. Linux enforces it; macOS does not, and the parent watches there.
const MEMORY_BYTES: u64 = 256 * 1024 * 1024;
const CPU_SECONDS: u64 = 3;
const OPEN_FILES: u64 = 32;

fn limit(resource: Resource, value: u64) -> bool {
    setrlimit(resource, Rlimit { current: Some(value), maximum: Some(value) }).is_ok()
}

fn limits() -> bool {
    let kept =
        limit(Resource::Core, 0) && limit(Resource::Cpu, CPU_SECONDS) && limit(Resource::Fsize, 0) && limit(Resource::Nofile, OPEN_FILES);
    // macOS refuses a data limit below what the program has mapped already, and would not enforce one.
    kept && (limit(Resource::Data, MEMORY_BYTES) || !cfg!(target_os = "linux"))
}

/// The whole life of the child. `fonts` are the app's own, from memory.
pub fn run(fonts: &'static [&'static [u8]]) -> ExitCode {
    if !limits() {
        return ExitCode::FAILURE;
    }
    let Ok(request) = read_request(&mut io::stdin().lock()) else { return ExitCode::FAILURE };
    // The app holds the input open for as long as it lives and wants the answer.
    std::thread::spawn(|| {
        let _ = io::stdin().read(&mut [0; 1]);
        std::process::exit(1);
    });
    // No process and no further thread from here on.
    limit(Resource::Nproc, 0);
    let answer = render(&request, Fonts(fonts));
    let mut output = io::stdout().lock();
    match write_answer(&mut output, &answer).and_then(|()| output.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
