use std::io::Cursor;
use std::time::{Duration, Instant};

use super::parent::Renderer;
use super::render::{factor, lacks_a_glyph, render, straight_bgra, tree, Fonts};
use super::wire::*;
use crate::child_process::resident_kb;

fn palette(dark: bool) -> Palette {
    Palette {
        dark,
        background: [30; 3],
        text: [220; 3],
        muted: [150; 3],
        node: [50; 3],
        border: [90; 3],
        line: [200; 3],
        note: [70; 3],
        tag: [51; 3],
        series: [[90; 3]; 10],
    }
}

fn request(source: &str) -> Request {
    Request { source: source.into(), width: 600, height: 4096, scale: 2.0, least: 0.0, palette: palette(true) }
}

#[test]
fn a_request_and_an_answer_come_through_as_they_went() {
    let mut bytes = Vec::new();
    assert!(write_request(&mut bytes, &request("graph TD; A-->B")).is_ok());
    assert_eq!(read_request(&mut Cursor::new(bytes)).ok(), Some(request("graph TD; A-->B")));
    for answer in [
        Ok(Picture { width: 2, height: 1, own_width: 1.5, own_height: 0.5, pixels: vec![7; 8] }),
        Err(Failure::Syntax { line: 2, kind: 4 }),
        Err(Failure::UnknownType),
        Err(Failure::TooLarge),
    ] {
        let mut bytes = Vec::new();
        assert!(write_answer(&mut bytes, &answer).is_ok());
        assert_eq!(read_answer(&mut Cursor::new(bytes)), answer);
    }
}

#[test]
fn a_size_over_the_bounds_is_refused_before_anything_is_read_for_it() {
    for (width, height) in [(MAX_SIDE + 1, 1), (1, MAX_SIDE + 1), (8192, 4096), (u32::MAX, u32::MAX), (0, 5)] {
        let mut bytes = b"FDA1\0".to_vec();
        bytes.extend(width.to_le_bytes());
        bytes.extend(height.to_le_bytes());
        assert_eq!(read_answer(&mut Cursor::new(bytes)), Err(Failure::TooLarge), "{width}x{height}");
    }
    assert_eq!(read_answer(&mut Cursor::new(b"FDA2\0".to_vec())), Err(Failure::Upgraded));
    assert_eq!(read_answer(&mut Cursor::new(b"panic".to_vec())), Err(Failure::Stopped));
    let mut bytes = Vec::new();
    assert!(write_request(&mut bytes, &request(&"x".repeat(MAX_SOURCE_BYTES + 1))).is_ok());
    assert!(read_request(&mut Cursor::new(bytes)).is_err());
}

#[test]
fn a_size_of_its_own_that_no_drawing_has_is_refused() {
    let most = 4.0 * MAX_SIDE as f32;
    for (own, kept) in [(most, true), (most + 1.0, false), (f32::MAX, false), (f32::INFINITY, false), (0.0, false), (f32::NAN, false)] {
        for (own_width, own_height) in [(own, 1.0), (1.0, own)] {
            let mut bytes = Vec::new();
            assert!(write_answer(&mut bytes, &Ok(Picture { width: 1, height: 1, own_width, own_height, pixels: vec![0; 4] })).is_ok());
            assert_eq!(read_answer(&mut Cursor::new(bytes)).is_ok(), kept, "{own_width}x{own_height}");
        }
    }
}

#[test]
fn a_picture_is_within_what_was_asked_no_larger_than_its_size_and_readable() {
    let asked = |width, height| Request { width, height, ..request("") };
    assert_eq!(factor(1000.0, 100.0, &asked(500, 4096)), Some(0.5));
    assert_eq!(factor(100.0, 100.0, &asked(500, 500)), Some(2.0));
    assert_eq!(factor(100.0, 1000.0, &asked(500, 500)), Some(0.5));
    // Narrow room makes it small, and it is still drawn; the bounds alone making it unreadable does not.
    assert_eq!(factor(4000.0, 100.0, &asked(400, 400)), Some(0.1));
    assert_eq!(factor(106.0, 519_960.0, &asked(1024, 1280)), None);
    // With a least factor the width shrinks no further, the height and the bounds still do.
    let kept = |width, height| Request { least: 0.7, ..asked(width, height) };
    assert_eq!(factor(4000.0, 100.0, &kept(400, 400)), Some(1.4));
    assert_eq!(factor(100.0, 1000.0, &kept(500, 500)), Some(0.5));
    assert!(factor(20_000.0, 100.0, &kept(400, 400)).is_some_and(|f| f * 20_000.0 <= MAX_SIDE as f32));
    assert!(factor(8000.0, 8000.0, &asked(8000, 8000)).is_some_and(|f| (8000.0 * f).powi(2) <= MAX_PIXELS as f32 * 1.001));
}

#[test]
fn nothing_of_the_source_is_in_a_failure() {
    let failed = render(&request("flowchart TD\n  SECRET[unclosed"), Fonts(&[]));
    assert!(matches!(failed, Err(Failure::Syntax { line: 2, .. })), "{failed:?}");
    assert_eq!(render(&request("notADiagram SECRET"), Fonts(&[])), Err(Failure::UnknownType));
}

#[test]
fn a_diagram_becomes_pixels() {
    let picture = render(&request("flowchart LR\n  A --> B"), Fonts(&[]));
    let Ok(picture) = picture else { panic!("{picture:?}") };
    assert!(picture.width <= 600 && picture.height > 0);
    assert_eq!(picture.pixels.len() as u64, u64::from(picture.width) * u64::from(picture.height) * 4);
}

/// A renderer whose child is a shell script.
fn shell(script: &str, watch: bool) -> Renderer {
    Renderer { program: "/bin/sh".into(), arguments: vec!["-c".into(), script.into()], time_limit: Duration::from_millis(600), watch }
}

#[test]
fn a_late_child_is_killed_and_a_silent_one_is_a_failure() {
    let started = Instant::now();
    assert_eq!(shell("exec sleep 30", false).draw(&request("graph TD")), Err(Failure::TooSlow));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(shell("exit 0", false).draw(&request("graph TD")), Err(Failure::Stopped));
}

#[test]
fn a_watched_child_over_the_memory_limit_is_killed() {
    assert!(resident_kb(std::process::id()).is_some_and(|kb| kb > 0));
    assert_eq!(resident_kb(u32::MAX - 1), None);
    // Grows without end, in the shell itself.
    let renderer = Renderer { time_limit: Duration::from_secs(20), ..shell("a=x; while :; do a=$a$a; done", true) };
    assert_eq!(renderer.draw(&request("graph TD")), Err(Failure::TooMuchMemory));
}

#[test]
fn a_source_over_the_cap_starts_no_child() {
    let renderer = Renderer { program: "/does/not/exist".into(), ..shell("", false) };
    assert_eq!(renderer.draw(&request(&"x".repeat(MAX_SOURCE_BYTES + 1))), Err(Failure::TooLarge));
}

#[test]
fn a_softened_edge_keeps_its_colour() {
    // Half opaque: the drawing holds half of each colour, the screen is given the colour and the opacity.
    let mut half = [121, 121, 121, 128];
    straight_bgra(&mut half);
    assert_eq!(half, [241, 241, 241, 128]);
    let mut full = [10, 20, 30, 255];
    straight_bgra(&mut full);
    assert_eq!(full, [30, 20, 10, 255]);
    let mut none = [0; 4];
    straight_bgra(&mut none);
    assert_eq!(none, [0; 4]);
}

/// One of the app's fonts, as the child is given them.
static INTER: &[&[u8]] = &[include_bytes!("../../../../../desktop/src/kit/fonts/Inter-Regular.ttf")];

/// Whether this text, drawn with the app's font alone, has a character it lacks.
fn lacks(text: &str) -> bool {
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"40\"><text font-family=\"Inter\" y=\"20\">{text}</text></svg>"
    );
    let mut options = resvg::usvg::Options::default();
    options.fontdb_mut().load_font_source(resvg::usvg::fontdb::Source::Binary(std::sync::Arc::new(INTER[0])));
    resvg::usvg::Tree::from_str(&svg, &options).is_ok_and(|tree| lacks_a_glyph(tree.root()))
}

#[test]
fn the_fonts_are_asked_for_the_glyph_itself() {
    assert!(!lacks("Đăng nhập, ế — “ổn” →"));
    // In a block the app's fonts mostly have, and in none of them.
    assert!(lacks("\u{2139}"));
    assert!(lacks("中"));
    // Named by its number.
    assert!(lacks("&#x4e2d;"));
}

fn images(group: &resvg::usvg::Group) -> usize {
    group
        .children()
        .iter()
        .map(|node| match node {
            resvg::usvg::Node::Image(_) => 1,
            resvg::usvg::Node::Group(group) => images(group),
            _ => 0,
        })
        .sum()
}

/// The library writes a `style` value into the SVG as it is, so a source can put elements there: here one that
/// names a real picture on the disk, which the reader of the SVG would load by itself.
#[test]
fn a_diagram_cannot_bring_an_image_in() {
    let file = std::env::temp_dir().join(format!("fugue-diagram-{}.png", std::process::id()));
    let Some(pixel) = resvg::tiny_skia::Pixmap::new(1, 1) else { panic!("no pixmap") };
    assert!(pixel.save_png(&file).is_ok());
    let source =
        format!("flowchart LR\n  A --> B\n  style A fill:#fff\"/><image href=\"{}\" width=\"9\" height=\"9\"/><rect x=\"0", file.display());
    let drawn = tree(&request(&source), Fonts(&[]));
    let _ = std::fs::remove_file(&file);
    // Drawn, so that the test says something: the injected element is in the SVG and nothing came of it.
    assert_eq!(drawn.map(|tree| images(tree.root())), Ok(0));
    let evil = "%%{init: {\"securityLevel\":\"loose\",\"themeCSS\":\"@import url(http://evil.example/x.css);\"}}%%\nflowchart LR\n  A[\"<img src='http://evil.example/a.png'>\"] --> B[\"<script>alert(1)</script>\"]\n  C@{ img: \"http://evil.example/c.png\", label: \"i\", w: 60, h: 60 } --> A\n  click B href \"http://evil.example/z\"\n";
    if let Ok(tree) = tree(&request(evil), Fonts(&[])) {
        assert_eq!(images(tree.root()), 0);
    }
}
