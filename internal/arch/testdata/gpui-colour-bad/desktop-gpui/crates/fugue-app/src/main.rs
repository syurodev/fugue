//! A comment may mention rgb(0x112233) without being a colour.

fn paint() {
    let kept = 0xdeadbeef_u32;
    let a = rgb(0x1c1d20);
    let b = rgba(0x1c1d2080);
    let c = hsla(0.5, 0.5, 0.5, 1.0);
    let d = Hsla { h: 0.0, s: 0.0, l: 0.0, a: 1.0 };
    let e = hex(0xe5e7eb);
    let f = color(0xe5e7ebff);
    let g = Hsla::from(x);
    let h = Rgba::from(x);
    let i = Rgba::try_from(x);
    let j = opaque_grey(0.5, 1.0);
    let k = gpui::red();
    let l = (black(), white());
    let m = (blue(), green(), yellow());
    let n = Hsla::transparent_black();
}
