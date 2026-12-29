//! The child that draws diagrams (FUG-701), as the program itself runs it.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use fugue_native::{write_diagram_request, DiagramFailure, DiagramPalette, DiagramRenderer, DiagramRequest, DIAGRAM_CHILD_ARGUMENT};

const PROGRAM: &str = env!("CARGO_BIN_EXE_fugue-desktop-gpui");

fn request(source: &str) -> DiagramRequest {
    let palette = DiagramPalette {
        dark: true,
        background: [20; 3],
        text: [230; 3],
        muted: [160; 3],
        node: [40; 3],
        border: [120; 3],
        line: [160; 3],
        note: [60; 3],
    };
    DiagramRequest { source: source.to_owned(), width: 800, height: 1280, scale: 2.0, palette }
}

fn draw(source: &str) -> Result<(u32, u32), DiagramFailure> {
    DiagramRenderer::of(PathBuf::from(PROGRAM)).draw(&request(source)).map(|p| (p.width, p.height))
}

#[test]
fn the_program_draws_a_diagram_and_opens_no_window_for_it() {
    let (width, height) = draw("flowchart LR\n  A[Start] --> B[End]\n").unwrap();
    assert!(width > 0 && width <= 800 && height > 0);
    assert_eq!(draw("notADiagram\n"), Err(DiagramFailure::UnknownType));
}

#[test]
fn deep_nesting_is_an_ordinary_answer() {
    let mut source = "flowchart TD\n".to_owned();
    (0..3000).for_each(|n| source.push_str(&format!("subgraph s{n}\n")));
    source.push_str(&"end\n".repeat(3000));
    // Drawn or not: the app goes on.
    let answer = draw(&source);
    use DiagramFailure::{Stopped, TooLarge, TooMuchMemory, TooSlow};
    assert!(matches!(answer, Ok(_) | Err(Stopped | TooLarge | TooMuchMemory | TooSlow)), "{answer:?}");
}

fn child() -> Child {
    let mut command = Command::new(PROGRAM);
    command.arg(DIAGRAM_CHILD_ARGUMENT).env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let Ok(child) = command.spawn() else { panic!("the program did not start") };
    child
}

fn ends_within(child: &mut Child, limit: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < limit {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = child.kill();
    false
}

/// Every node joined to every other: within the cap, and long to lay out.
fn slow() -> String {
    let mut source = "flowchart TD\n".to_owned();
    (0..70).for_each(|a| (a + 1..70).for_each(|b| source.push_str(&format!("n{a}-->n{b}\n"))));
    source
}

#[test]
fn a_child_whose_input_closes_ends() {
    let mut child = child();
    let mut input = child.stdin.take().unwrap();
    write_diagram_request(&mut input, &request(&slow())).unwrap();
    input.flush().unwrap();
    drop(input);
    assert!(ends_within(&mut child, Duration::from_secs(1)), "the child outlived the app's end");
    // The watcher's exit, not an answer and not a limit.
    assert_eq!(child.wait().unwrap().code(), Some(1));
}

#[cfg(target_os = "linux")]
#[test]
fn the_child_holds_its_limits_before_it_reads_the_source() {
    let mut child = child();
    let path = format!("/proc/{}/limits", child.id());
    let started = Instant::now();
    let limits = loop {
        let limits = std::fs::read_to_string(&path).unwrap();
        if limits.contains("268435456") || started.elapsed() > Duration::from_secs(5) {
            break limits;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let held = |name: &str, value: &str| {
        let line = limits.lines().find(|line| line.starts_with(name)).unwrap();
        assert_eq!(line[name.len()..].split_whitespace().next(), Some(value), "{line}");
    };
    held("Max data size", "268435456");
    held("Max cpu time", "3");
    held("Max file size", "0");
    held("Max core file size", "0");
    held("Max open files", "32");
    let _ = child.kill();
    let _ = child.wait();
}
