//! Decoding, scaling, cropping and encoding.

use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};

use super::fixtures::{coordinates, encode, noise, png_of, turned};
use crate::{decode, Fault, Keep, Media, Picture, Rect};

const KEEP: Keep = Keep { long_edge: 2576, patches: 4784 };
const ROOM: usize = 4 << 20;

fn png(width: u32, height: u32) -> Vec<u8> {
    encode(&coordinates(width, height), ImageFormat::Png)
}

fn pixels(picture: &Picture) -> RgbaImage {
    let format = match picture.media {
        Media::Png => ImageFormat::Png,
        _ => ImageFormat::Jpeg,
    };
    let image = image::load_from_memory_with_format(&picture.data, format).unwrap();
    assert_eq!((image.width(), image.height()), (picture.width, picture.height));
    image.into_rgba8()
}

fn near(a: Rgba<u8>, b: [u8; 3]) -> bool {
    a.0.iter().zip(b).all(|(&a, b)| a.abs_diff(b) <= 8)
}

#[test]
fn every_format_decodes_to_an_overview() {
    for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Gif, ImageFormat::WebP] {
        let raw = encode(&DynamicImage::ImageRgb8(RgbImage::from_pixel(3000, 100, Rgb([200, 30, 30]))), format);
        let decoded = decode(&raw).unwrap();
        assert_eq!(decoded.size(), (3000, 100), "{format:?}");
        let picture = decoded.overview(KEEP, ROOM).unwrap();
        assert_eq!((picture.width, picture.height, picture.media), (2576, 86, Media::Png), "{format:?}");
        assert!(near(pixels(&picture)[(1000, 40)], [200, 30, 30]), "{format:?}");
    }
}

#[test]
fn a_region_is_the_pixels_of_the_original() {
    let decoded = decode(&png(3000, 4000)).unwrap();
    let (picture, rect) = decoded.region(2000, 3000, 300, 200, KEEP, ROOM).unwrap();
    assert_eq!(rect, Rect { x: 2000, y: 3000, width: 300, height: 200 });
    assert_eq!((picture.width, picture.height), (300, 200));
    let pixels = pixels(&picture);
    for (x, y) in [(0, 0), (299, 199), (17, 150)] {
        assert_eq!(pixels[(x, y)].0, [((2000 + x) % 251) as u8, ((3000 + y) % 241) as u8, 7, 255]);
    }
}

#[test]
fn a_region_over_what_the_model_keeps_is_scaled_and_its_size_says_so() {
    let (picture, rect) = decode(&png(3000, 4000)).unwrap().region(0, 0, 3000, 4000, KEEP, ROOM).unwrap();
    assert_eq!((rect.width, rect.height), (3000, 4000));
    assert_eq!((picture.width, picture.height), KEEP.fit(3000, 4000));
}

#[test]
fn a_region_is_clipped_to_the_image_and_refused_when_nothing_is_left() {
    let decoded = decode(&png(100, 50)).unwrap();
    let clipped = |x, y, w, h| decoded.region(x, y, w, h, KEEP, ROOM).map(|(_, rect)| (rect.x, rect.y, rect.width, rect.height));
    assert_eq!(clipped(-10, -10, 30, 30), Ok((0, 0, 20, 20)));
    assert_eq!(clipped(90, 40, 1000, 1000), Ok((90, 40, 10, 10)));
    assert_eq!(clipped(99, 49, 1, 1), Ok((99, 49, 1, 1)));
    assert_eq!(clipped(0, 0, i64::MAX, i64::MAX), Ok((0, 0, 100, 50)));
    for (x, y, w, h) in [(100, 0, 1, 1), (0, 50, 1, 1), (0, 0, 0, 1), (0, 0, 1, -1), (-5, 0, 5, 1), (i64::MAX, 0, i64::MAX, 1)] {
        assert_eq!(clipped(x, y, w, h), Err(Fault::Outside), "{x} {y} {w} {h}");
    }
    assert_eq!(clipped(i64::MIN, 0, i64::MIN, 1), Err(Fault::Outside));
}

#[test]
fn strips_of_one_pixel_work() {
    for (width, height) in [(1, 9000), (9000, 1)] {
        let decoded = decode(&png(width, height)).unwrap();
        let picture = decoded.overview(KEEP, ROOM).unwrap();
        assert_eq!(picture.width.max(picture.height), 2576);
        assert_eq!(picture.width.min(picture.height), 1);
        assert!(decoded.region(0, 0, 1, 1, KEEP, ROOM).is_ok());
    }
}

#[test]
fn alpha_stays_in_a_png() {
    let clear = DynamicImage::ImageRgba8(RgbaImage::from_pixel(3000, 100, Rgba([10, 20, 30, 0])));
    let picture = decode(&encode(&clear, ImageFormat::Png)).unwrap().overview(KEEP, ROOM).unwrap();
    assert_eq!(picture.media, Media::Png);
    assert_eq!(pixels(&picture)[(5, 5)].0[3], 0);
}

#[test]
fn a_jpeg_is_flattened_on_white_in_an_overview_and_in_a_region() {
    // Noise that a PNG cannot hold, under a fully clear left half that is black underneath.
    let mut image = noise(400, 400, 255).into_rgba8();
    for (x, _, pixel) in image.enumerate_pixels_mut() {
        if x < 200 {
            *pixel = Rgba([0, 0, 0, 0]);
        }
    }
    let decoded = decode(&encode(&DynamicImage::ImageRgba8(image), ImageFormat::Png)).unwrap();
    let overview = decoded.overview(KEEP, 200_000).unwrap();
    let (region, _) = decoded.region(0, 0, 400, 400, KEEP, 200_000).unwrap();
    for picture in [overview, region] {
        assert_eq!(picture.media, Media::Jpeg);
        assert!(picture.data.len() <= 200_000);
        assert!(near(pixels(&picture)[(50, 50)], [255, 255, 255]), "{:?}", pixels(&picture)[(50, 50)]);
    }
}

#[test]
fn what_no_encoding_can_hold_is_made_smaller_and_at_last_refused() {
    let decoded = decode(&encode(&noise(600, 600, 255), ImageFormat::Png)).unwrap();
    let picture = decoded.overview(KEEP, 20_000).unwrap();
    assert!(picture.data.len() <= 20_000 && picture.width < 600);
    assert_eq!(decoded.overview(KEEP, 10), Err(Fault::NoRoom));
}

#[test]
fn sixteen_bits_and_a_palette_keep_their_colours() {
    // Two pixels of 16 bits a channel: red and blue.
    let row = [0, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff];
    let deep = png_of(2, 1, 16, 2, &[], &row);
    // Two pixels of a palette of green and white.
    let indexed = png_of(2, 1, 8, 3, &[0, 255, 0, 255, 255, 255], &[0, 0, 1]);
    for (raw, left, right) in [(deep, [255, 0, 0], [0, 0, 255]), (indexed, [0, 255, 0], [255, 255, 255])] {
        let picture = decode(&raw).unwrap().overview(KEEP, ROOM).unwrap();
        let pixels = pixels(&picture);
        assert_eq!((&pixels[(0, 0)].0[..3], &pixels[(1, 0)].0[..3]), (&left[..], &right[..]));
    }
}

#[test]
fn coordinates_are_those_of_the_turned_image() {
    // Red on the left, blue on the right, stored; orientation 6 shows it turned a quarter to the right.
    let stored = RgbImage::from_fn(64, 32, |x, _| if x < 32 { Rgb([255, 0, 0]) } else { Rgb([0, 0, 255]) });
    let raw = turned(&encode(&DynamicImage::ImageRgb8(stored), ImageFormat::Jpeg), 6);
    let decoded = decode(&raw).unwrap();
    assert_eq!(decoded.size(), (32, 64));
    let (top, _) = decoded.region(8, 8, 16, 16, KEEP, ROOM).unwrap();
    let (bottom, _) = decoded.region(8, 40, 16, 16, KEEP, ROOM).unwrap();
    assert!(near(pixels(&top)[(8, 8)], [255, 0, 0]));
    assert!(near(pixels(&bottom)[(8, 8)], [0, 0, 255]));
}

#[test]
fn of_an_animation_the_first_frame_is_taken() {
    let mut raw = Vec::new();
    let mut encoder = image::codecs::gif::GifEncoder::new(&mut raw);
    for colour in [[255, 0, 0, 255], [0, 0, 255, 255]] {
        encoder.encode_frame(image::Frame::new(RgbaImage::from_pixel(8, 8, Rgba(colour)))).unwrap();
    }
    drop(encoder);
    let picture = decode(&raw).unwrap().overview(KEEP, ROOM).unwrap();
    assert!(near(pixels(&picture)[(4, 4)], [255, 0, 0]));
}

fn refusal(raw: &[u8]) -> Option<Fault> {
    decode(raw).err()
}

#[test]
fn bad_files_are_refused_without_their_words() {
    assert_eq!(refusal(b"not an image"), Some(Fault::Unsupported));
    let whole = png(200, 200);
    assert_eq!(refusal(&whole[..whole.len() / 2]), Some(Fault::Broken));
    // Over the caps by the header alone: refused before any decode.
    assert_eq!(refusal(&png_of(20_000, 1, 8, 2, &[], &[0])), Some(Fault::TooLarge));
    assert_eq!(refusal(&png_of(8000, 8000, 8, 2, &[], &[0])), Some(Fault::TooLarge));
    // Within the caps, but 16 bits of RGBA would take 384 MB.
    assert_eq!(refusal(&png_of(8000, 6000, 16, 6, &[], &[0])), Some(Fault::TooLarge));
    // The header says far more than the data holds.
    assert_eq!(refusal(&png_of(7000, 7000, 8, 2, &[], &[0, 1, 2, 3])), Some(Fault::Broken));
    // And far less: what is over the announced size is not decoded.
    let small = png_of(1, 1, 8, 2, &[], &vec![0; 4000]);
    assert!(matches!(decode(&small).map(|d| d.size()), Ok((1, 1)) | Err(Fault::Broken)));
}

/// `cargo test -p fugue-imagework --release -- --ignored --nocapture`: the peak memory of the
/// real case, a design of 3544x7900. Linux only, and alone, so that the peak is its own.
#[test]
#[ignore = "a measurement"]
fn memory_of_the_real_case() {
    let peak = || {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        status.lines().find(|line| line.starts_with("VmHWM")).map(str::to_owned).unwrap()
    };
    let mut design = coordinates(3544, 7900).into_rgb8();
    for (x, y, pixel) in design.enumerate_pixels_mut() {
        if (x / 3 + y / 7) % 5 == 0 {
            *pixel = Rgb([20, 20, 20]);
        }
    }
    let raw = encode(&DynamicImage::ImageRgb8(design), ImageFormat::Png);
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
    println!("file {} bytes, before: {}", raw.len(), peak());
    let decoded = decode(&raw).unwrap();
    println!("decoded: {}", peak());
    let overview = decoded.overview(KEEP, ROOM).unwrap();
    println!("overview {}x{} {:?} {} bytes: {}", overview.width, overview.height, overview.media, overview.data.len(), peak());
    let (region, _) = decoded.region(0, 0, 1800, 2576, KEEP, ROOM).unwrap();
    println!("region {} bytes: {}", region.data.len(), peak());
}

#[test]
fn a_picture_nobody_waits_for_is_given_up_between_the_steps() {
    let mut decoded = decode(&png(3000, 4000)).unwrap();
    for steps in 0..3 {
        let asked = std::sync::atomic::AtomicUsize::new(0);
        decoded.stop_when(move || asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= steps);
        // Too few bytes for a PNG: resize, PNG and JPEG are each a step.
        assert_eq!(decoded.overview(KEEP, 100), Err(Fault::Stopped), "after {steps} steps");
    }
}
