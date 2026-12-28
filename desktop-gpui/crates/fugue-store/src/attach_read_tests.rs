use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::attach_model::next_id;

/// A directory of generated files, removed at the end of the test.
pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("fugue-attach-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// A file at `name` under the directory, with the folders to it.
    pub(crate) fn file(&self, name: &str, data: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, data).unwrap();
        path
    }

    /// Picked one-byte files of these names.
    pub(crate) fn picked(&self, names: &[&str]) -> Vec<Picked> {
        names.iter().map(|n| Picked::Path(self.file(n, b"x"))).collect()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn job(source: FileSource, kind: FileKind, size: u64) -> ReadJob {
    ReadJob { id: next_id(), name: "f".into(), media_type: "image/png".into(), kind, size, source }
}

fn refusal(path: PathBuf) -> String {
    inspect(Picked::Path(path)).err().unwrap_or_default()
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    image::RgbaImage::new(width, height).write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

#[test]
fn only_a_regular_file_is_taken_and_nothing_else_blocks() {
    let scratch = Scratch::new();
    let fifo = scratch.0.join("pipe.txt");
    assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
    let socket = scratch.0.join("sock.txt");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    assert!(refusal(scratch.0.clone()).ends_with("is not a file."));
    // A FIFO with no writer would hang a blocking open.
    assert!(refusal(fifo).ends_with("is not a file."));
    assert!(refusal(socket).ends_with("could not be opened."));
    assert!(refusal(PathBuf::from("/dev/null")).ends_with("is not a file."));
    let missing = refusal(scratch.0.join("missing.txt"));
    assert_eq!(missing, "\"missing.txt\" could not be opened.");
}

#[test]
fn inspecting_learns_name_type_and_size_without_the_path() {
    let scratch = Scratch::new();
    let offered = inspect(Picked::Path(scratch.file("Shot\u{202e}.PNG", b"12345"))).unwrap();
    assert_eq!((offered.name.as_str(), offered.media_type.as_str(), offered.size), ("Shot.PNG", "image/png", 5));
    let pasted = inspect(Picked::Image { format: ImageFormat::Jpeg, bytes: vec![1, 2] }).unwrap();
    assert_eq!((pasted.name.as_str(), pasted.media_type.as_str(), pasted.size), ("image.jpeg", "image/jpeg", 2));
}

#[test]
fn a_name_is_bounded_and_keeps_its_end() {
    let long = clean_name(&format!("{}.pdf", "é".repeat(600)));
    assert!(long.len() <= MAX_FILE_FIELD_BYTES && long.ends_with(".pdf"), "{}", long.len());
    assert_eq!(clean_name("\n\u{200b}"), "attachment");
}

#[test]
fn a_read_is_bounded_by_the_size_the_host_judged() {
    let scratch = Scratch::new();
    let path = scratch.file("a.txt", b"0123456789");
    let handle = || FileSource::File(Arc::new(File::open(&path).unwrap()));
    assert_eq!(read(job(handle(), FileKind::Pdf, 10)).map(|r| r.data.len()).ok(), Some(10));
    // It grew, or shrank, after it was checked.
    for size in [4, 20] {
        let why = read(job(handle(), FileKind::Pdf, size)).err().unwrap_or_default();
        assert!(why.contains("changed while it was read"), "{why}");
    }
    let why = read(job(handle(), FileKind::Pdf, MAX_FILE_BYTES + 1)).err().unwrap_or_default();
    assert!(why.contains("too large"), "{why}");
}

#[test]
fn the_largest_image_read_is_the_hosts_and_fits_a_decoder() {
    // `MAX_PIXELS` of the host's `imagehdr`; the client does not depend on that crate.
    assert_eq!(MAX_THUMB_PIXELS, 50_000_000);
    const { assert!(MAX_THUMB_PIXELS * 4 <= MAX_DECODE_BYTES) };
}

#[test]
fn a_thumbnail_is_small_and_in_the_order_gpui_draws() {
    let thumb = thumbnail("image/png", &png(400, 200)).unwrap();
    let size = thumb.size(0);
    assert_eq!((size.width.0, size.height.0), (96, 48));
}

#[test]
fn an_image_that_declares_too_much_or_is_broken_gets_no_thumbnail() {
    // A header alone: 60000 by 60000, and one inside the side limit with too many pixels.
    for (width, height) in [(60_000u32, 60_000u32), (16_000, 16_000)] {
        let mut lie = png(1, 1);
        lie[16..20].copy_from_slice(&width.to_be_bytes());
        lie[20..24].copy_from_slice(&height.to_be_bytes());
        let crc = crc32(&lie[12..29]);
        lie[29..33].copy_from_slice(&crc.to_be_bytes());
        assert!(thumbnail("image/png", &lie).is_none(), "{width}x{height}");
    }
    assert!(thumbnail("image/png", b"not an image").is_none());
    assert!(thumbnail("image/svg+xml", b"<svg/>").is_none());
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |crc, byte| (0..8).fold(crc ^ u32::from(*byte), |c, _| (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg())))
}

#[test]
fn every_format_and_ignorable_character_counts_as_hidden() {
    // Unicode's Cf and Default_Ignorable_Code_Point, by their first and last, with the controls and blanks added here.
    let ranges: &[(u32, u32)] = &[
        (0x00, 0x1f),
        (0x7f, 0x9f),
        (0xad, 0xad),
        (0x34f, 0x34f),
        (0x600, 0x605),
        (0x61c, 0x61c),
        (0x6dd, 0x6dd),
        (0x70f, 0x70f),
        (0x890, 0x891),
        (0x8e2, 0x8e2),
        (0x115f, 0x1160),
        (0x17b4, 0x17b5),
        (0x180b, 0x180f),
        (0x200b, 0x200f),
        (0x2028, 0x202e),
        (0x2060, 0x206f),
        (0x2800, 0x2800),
        (0x3164, 0x3164),
        (0xfe00, 0xfe0d),
        (0xfeff, 0xfeff),
        (0xffa0, 0xffa0),
        (0xfff0, 0xfffb),
        (0x110bd, 0x110bd),
        (0x110cd, 0x110cd),
        (0x13430, 0x1343f),
        (0x1bca0, 0x1bca3),
        (0x1d173, 0x1d17a),
        (0xe0000, 0xe0fff),
    ];
    for c in ranges.iter().flat_map(|&(from, to)| from..=to).filter_map(char::from_u32) {
        assert!(hidden(c), "U+{:04X}", u32::from(c));
    }
    for c in ['a', ' ', '\u{a0}', '\u{202f}', '\u{3000}', 'à', '\u{301}', '\u{fe0e}', '\u{fe0f}', '\u{fffc}', '\u{1f600}'] {
        assert!(!hidden(c), "U+{:04X}", u32::from(c));
    }
}
