//! What goes to the model of a message, and what is refused. All images are made up.

use std::io::Cursor;
use std::sync::Arc;

use fugue_vendor_contract::{Attachment, ImageLimits};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};

use super::fit::all_as_they_are;
use super::image_id;
use tokio_util::sync::CancellationToken;

const LIMITS: ImageLimits =
    ImageLimits { long_edge: 2576, patches: 4784, line_bytes: (8 << 20) - (256 << 10), region_bytes: 5 << 19, max_side: 8000 };
const TOOL: Option<&str> = Some("fugue_view_image");

/// As the host calls it, with a caller that waits.
fn fit(text: &str, files: Vec<Attachment>, limits: ImageLimits, tool: Option<&str>) -> Result<Vec<Attachment>, String> {
    super::fit::fit(text, files, limits, tool, &CancellationToken::new())
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let image = RgbImage::from_fn(width, height, |x, y| Rgb([(x % 251) as u8, (y % 241) as u8, 7]));
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(image).write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A PNG that does not compress: about three bytes a pixel.
fn noise(width: u32, height: u32) -> Vec<u8> {
    let mut seed = 0x9e37_79b9_u32;
    let image = RgbImage::from_fn(width, height, |_, _| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let [r, g, b, _] = seed.to_le_bytes();
        Rgb([r, g, b])
    });
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(image).write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn file(name: &str, media_type: &str, data: Vec<u8>) -> Attachment {
    Attachment { name: name.to_owned(), media_type: media_type.to_owned(), data: Arc::new(data), note: String::new() }
}

/// The bytes of the files in base64 and their notes: what they take of the line.
fn in_line(files: &[Attachment]) -> usize {
    files.iter().map(|f| f.data.len().div_ceil(3) * 4 + f.note.len()).sum()
}

#[test]
fn what_fits_goes_byte_for_byte() {
    let files = vec![file("a.png", "image/png", png(1500, 1500)), file("b.pdf", "application/pdf", b"%PDF-1.7".to_vec())];
    assert!(all_as_they_are("look", &files, LIMITS));
    let fitted = fit("look", files.clone(), LIMITS, TOOL).unwrap();
    for (before, after) in files.iter().zip(&fitted) {
        assert!(Arc::ptr_eq(&before.data, &after.data) && after.note.is_empty());
    }
}

#[test]
fn a_design_over_the_long_edge_goes_as_an_overview_that_names_it() {
    let original = png(3544, 7900);
    let files = vec![file("design.png", "image/png", original.clone())];
    assert!(!all_as_they_are("look", &files, LIMITS));
    let fitted = fit("look", files.clone(), LIMITS, TOOL).unwrap();
    let [shown] = fitted.as_slice() else { panic!("one file") };
    let info = fugue_imagehdr::inspect(&shown.data).unwrap();
    assert_eq!((info.width, info.height), (1156, 2576));
    assert_eq!(shown.media_type, info.media.as_str());
    let told = format!(
        "[Image {}: the picture above is a 1156x2576 overview (32%) of a 3544x7900 original. Small text may be \
         unreadable in it: call fugue_view_image with this id and x, y, width, height in pixels of the original to \
         see a region at full resolution.]",
        image_id(&original)
    );
    assert_eq!(shown.note, told);
    // A retry sends the same.
    let again = fit("look", files, LIMITS, TOOL).unwrap();
    assert_eq!((&again[0].data, &again[0].note), (&shown.data, &shown.note));
}

#[test]
fn a_session_without_the_tool_is_not_told_of_it() {
    let fitted = fit("look", vec![file("a.png", "image/png", png(3000, 100))], LIMITS, None).unwrap();
    assert!(fitted[0].note.contains("3000x100") && !fitted[0].note.contains("fugue_"), "{}", fitted[0].note);
}

#[test]
fn several_images_and_a_pdf_share_one_line() {
    let small = png(100, 100);
    let files = vec![
        file("one.png", "image/png", noise(1500, 700)),
        file("small.png", "image/png", small.clone()),
        file("two.png", "image/png", noise(1500, 700)),
        file("paper.pdf", "application/pdf", vec![b'x'; 1 << 20]),
    ];
    let fitted = fit("look", files, LIMITS, TOOL).unwrap();
    assert!(in_line(&fitted) < LIMITS.line_bytes, "{}", in_line(&fitted));
    assert_eq!(*fitted[1].data, small);
    assert!(!fitted[0].note.is_empty() && !fitted[2].note.is_empty());
    assert_eq!(fitted[3].data.len(), 1 << 20);
}

#[test]
fn a_pdf_that_cannot_go_is_refused_by_name_and_limit() {
    let files = vec![file("dir/big\u{202e}.pdf", "application/pdf", vec![b'x'; 7 << 20])];
    assert!(!all_as_they_are("", &files, LIMITS));
    let refused = fit("", files, LIMITS, TOOL).unwrap_err();
    assert!(refused.starts_with("\"big.pdf\" is too large to send: the PDFs of one message can be at most 5."), "{refused}");
}

#[test]
fn a_prompt_that_fills_the_line_is_refused() {
    let text = "<".repeat(2 << 20);
    assert!(!all_as_they_are(&text, &[], LIMITS));
    assert!(fit(&text, Vec::new(), LIMITS, TOOL).unwrap_err().contains("too large"));
}

fn crc32(data: &[u8]) -> u32 {
    !data
        .iter()
        .fold(u32::MAX, |crc, &byte| (0..8).fold(crc ^ u32::from(byte), |crc, _| (crc >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(crc & 1))))
}

#[test]
fn what_the_api_is_sure_to_refuse_and_cannot_be_scaled_is_refused() {
    // Over the caps by its header, small in bytes.
    let mut huge = png(2, 2);
    huge[16..20].copy_from_slice(&20_000_u32.to_be_bytes());
    // The header is only read with its checksum right.
    let crc = crc32(&huge[12..29]);
    huge[29..33].copy_from_slice(&crc.to_be_bytes());
    let refused = fit("", vec![file("huge.png", "image/png", huge)], LIMITS, TOOL).unwrap_err();
    assert!(refused.contains("\"huge.png\"") && refused.contains("16384"), "{refused}");
    // Readable header, data that does not decode, a side over 8000.
    let mut broken = png(9000, 10);
    broken.truncate(100);
    let refused = fit("", vec![file("broken.png", "image/png", broken)], LIMITS, TOOL).unwrap_err();
    assert!(refused.contains("\"broken.png\"") && refused.contains("8000"), "{refused}");
    // Not an image at all and too large for the line.
    let refused = fit("", vec![file("junk.png", "image/png", vec![1; 7 << 20])], LIMITS, TOOL).unwrap_err();
    assert!(refused.contains("\"junk.png\""), "{refused}");
}

#[test]
fn what_cannot_be_decoded_and_may_still_be_taken_goes_as_it_is() {
    let mut broken = png(3000, 10);
    broken.truncate(100);
    let junk = b"no picture at all".to_vec();
    for data in [broken, junk] {
        let fitted = fit("", vec![file("a.png", "image/png", data.clone())], LIMITS, TOOL).unwrap();
        assert_eq!((&*fitted[0].data, fitted[0].note.as_str()), (&data, ""));
    }
}

/// A sentence over 256 bytes is not passed on, and with it would go the file and the limit.
#[test]
fn a_long_name_is_cut_and_the_limit_stays() {
    let name = format!("{}.png", "\u{8a2d}".repeat(80));
    let mut broken = png(9000, 10);
    broken.truncate(100);
    let refused = fit("", vec![file(&name, "image/png", broken)], LIMITS, TOOL).unwrap_err();
    assert!(refused.len() <= 256, "{} bytes", refused.len());
    assert!(refused.starts_with("\"\u{8a2d}") && refused.contains("...\"") && refused.contains("8000"), "{refused}");
    let pdf = vec![file(&name.replace("png", "pdf"), "application/pdf", vec![b'x'; 7 << 20])];
    let refused = fit("", pdf, LIMITS, TOOL).unwrap_err();
    assert!(refused.len() <= 256 && refused.contains("MB"), "{refused}");
}

#[test]
fn an_overview_too_small_to_read_is_refused() {
    let filler = || file("paper.pdf", "application/pdf", vec![b'x'; 5_900_000]);
    // Noise does not compress: in what the PDF leaves, only a thumbnail fits.
    for (width, height) in [(1200, 1600), (500, 500)] {
        let files = vec![filler(), file("shot.png", "image/png", noise(width, height))];
        let refused = fit("", files, LIMITS, TOOL).unwrap_err();
        assert!(refused.starts_with("\"shot.png\" would be too small to read") && refused.contains("Remove"), "{refused}");
    }
    // What compresses keeps its size in the same room.
    let fitted = fit("", vec![filler(), file("flat.png", "image/png", png(1500, 3000))], LIMITS, TOOL).unwrap();
    let shown = fugue_imagehdr::inspect(&fitted[1].data).unwrap();
    assert!(shown.height >= 1000, "{}x{}", shown.width, shown.height);
}

#[test]
fn a_message_nobody_waits_for_is_not_worked_on() {
    let gone = CancellationToken::new();
    gone.cancel();
    let files = vec![file("design.png", "image/png", png(3544, 100))];
    assert_eq!(super::fit::fit("", files, LIMITS, TOOL, &gone).map(drop), Err(String::new()));
}
