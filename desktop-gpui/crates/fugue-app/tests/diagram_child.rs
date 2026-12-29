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

/// The descriptors above the standard three that a process has: number, target, and whether it is a socket or a file.
#[cfg(target_os = "linux")]
fn descriptors(process: &str) -> Vec<(u32, String, bool)> {
    let folder = format!("/proc/{process}/fd");
    let Ok(entries) = std::fs::read_dir(&folder) else { return Vec::new() };
    let held = entries.filter_map(|entry| {
        let path = entry.ok()?.path();
        let number: u32 = path.file_name()?.to_str()?.parse().ok()?;
        let target = std::fs::read_link(&path).ok()?.to_string_lossy().into_owned();
        let file = std::fs::metadata(&path).is_ok_and(|held| held.is_file());
        (number > 2).then(|| (number, target.clone(), file || target.starts_with("socket:")))
    });
    held.collect()
}

#[cfg(target_os = "linux")]
fn drawing_children() -> Vec<String> {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else { return Vec::new() };
    let lists = tasks.filter_map(|task| std::fs::read_to_string(task.ok()?.path().join("children")).ok());
    let all: Vec<String> = lists.flat_map(|list| list.split_whitespace().map(str::to_owned).collect::<Vec<_>>()).collect();
    let drawing =
        |id: &String| std::fs::read_to_string(format!("/proc/{id}/cmdline")).is_ok_and(|line| line.contains(DIAGRAM_CHILD_ARGUMENT));
    all.into_iter().filter(drawing).collect()
}

/// No socket and no file of the app's reaches the child. What the test runner hands down itself is left out.
#[cfg(target_os = "linux")]
#[test]
fn the_child_is_handed_no_socket_and_no_file() {
    let handed: Vec<String> = descriptors("self").into_iter().map(|(_, target, _)| target).collect();
    let file = std::fs::File::open(PROGRAM).unwrap();
    let sockets = std::os::unix::net::UnixStream::pair().unwrap();
    let drawing = std::thread::spawn(|| draw(&slow()));
    // Looked at once the loader is done with its own files, while the layout still runs.
    let started = Instant::now();
    let mut seen: Vec<(String, Instant)> = Vec::new();
    let mut looked = false;
    while !looked && started.elapsed() < Duration::from_secs(5) {
        for id in drawing_children() {
            let first = seen.iter().find(|(known, _)| *known == id).map(|(_, first)| *first);
            let Some(first) = first else {
                seen.push((id, Instant::now()));
                continue;
            };
            if first.elapsed() < Duration::from_millis(300) {
                continue;
            }
            let held = descriptors(&id);
            let bad: Vec<_> = held.iter().filter(|(_, target, bad)| *bad && !handed.contains(target)).collect();
            assert!(bad.is_empty(), "the child holds {bad:?}");
            looked = true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(looked, "no child was there to look at");
    let _ = drawing.join();
    drop((file, sockets));
}
