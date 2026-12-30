//! What a model keeps.

use crate::scale::Keep;

const KEEP: Keep = Keep { long_edge: 2576, patches: 4784 };

fn patches(width: u32, height: u32) -> u64 {
    u64::from(width.div_ceil(28)) * u64::from(height.div_ceil(28))
}

#[test]
fn the_real_case_is_bound_by_its_long_edge() {
    assert_eq!(KEEP.fit(3544, 7900), (1156, 2576));
}

#[test]
fn a_square_at_the_long_edge_is_over_the_patches() {
    assert!(patches(2576, 2576) > 4784);
    assert!(!KEEP.holds(2576, 2576));
    let (w, h) = KEEP.fit(2576, 2576);
    assert_eq!(w, h);
    assert!(patches(w, h) <= 4784 && w > 1900, "{w}");
}

#[test]
fn every_size_fits_both_bounds_and_keeps_its_shape() {
    let sides = [1, 2, 27, 28, 29, 100, 999, 1092, 1568, 1932, 2000, 2576, 2577, 3544, 7900, 8001, 16384];
    let mut all: Vec<(u32, u32)> = sides.iter().flat_map(|&w| sides.iter().map(move |&h| (w, h))).collect();
    all.extend((1..4000).step_by(7).map(|n| (n, 4000 - n)));
    for keep in [KEEP, Keep { long_edge: 1568, patches: 1568 }, Keep { long_edge: 2576, patches: 1 }] {
        for &(width, height) in &all {
            let (w, h) = keep.fit(width, height);
            assert!(w >= 1 && h >= 1 && w <= width && h <= height, "{width}x{height} -> {w}x{h}");
            assert!(w.max(h) <= keep.long_edge, "{width}x{height} -> {w}x{h}");
            assert!(patches(w, h) <= u64::from(keep.patches), "{width}x{height} -> {w}x{h}");
            assert_eq!(keep.fit(w, h), (w, h), "{width}x{height}");
            // One scale for both sides, to the nearest pixel.
            let scale = f64::from(w.max(h)) / f64::from(width.max(height));
            let short = f64::from(width.min(height)) * scale;
            assert!((f64::from(w.min(h)) - short).abs() <= 1.0, "{width}x{height} -> {w}x{h}");
        }
    }
}
