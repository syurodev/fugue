//! Source to pixels, in the child. Nothing outside the source is read but fonts: no image of any kind is loaded, by
//! path, by data or by address.

use std::sync::Arc;

use mermaid_svg::{ParseError, RenderError, SyntaxKind, Theme};
use resvg::{tiny_skia, usvg};

use super::wire::{pixel_bytes, Failure, Palette, Picture, Request, MAX_PIXELS, MAX_SIDE};

const FAMILY: &str = "Inter";
const MONOSPACE: &str = "JetBrains Mono";

/// The app's fonts, as they are in the program.
#[derive(Clone, Copy)]
pub struct Fonts(pub &'static [&'static [u8]]);

fn hex([r, g, b]: [u8; 3]) -> std::borrow::Cow<'static, str> {
    format!("#{r:02x}{g:02x}{b:02x}").into()
}

/// The library's theme in Fugue's colours. The light theme keeps the library's series colours.
fn theme(p: &Palette) -> Theme {
    let mut t = if p.dark { Theme::dark() } else { Theme::default_theme() };
    (t.fg, t.fg_muted, t.bg) = (hex(p.text), hex(p.muted), hex(p.background));
    (t.actor_fill, t.actor_stroke, t.lifeline) = (hex(p.node), hex(p.border), hex(p.border));
    (t.arrow_stroke, t.flow_edge_stroke) = (hex(p.line), hex(p.line));
    (t.actor_text_color, t.signal_text_color, t.title_color) = (Some(hex(p.text)), Some(hex(p.text)), Some(hex(p.text)));
    (t.note_fill, t.note_stroke) = (hex(p.note), hex(p.border));
    (t.activation_fill, t.activation_stroke, t.frame_label_fill) = (hex(p.node), hex(p.border), hex(p.node));
    (t.flow_node_fill, t.flow_node_stroke, t.flow_label_bg) = (hex(p.node), hex(p.border), hex(p.background));
    (t.flow_cluster_fill, t.flow_cluster_stroke) = (hex(p.background), hex(p.border));
    // A tag is a pale yellow box in either theme.
    (t.commit_label_color, t.tag_label_color) = (Some(hex(p.text)), Some(hex(p.tag)));
    if p.dark {
        let series = || p.series.iter().map(|colour| hex(*colour)).collect::<Vec<_>>().into();
        (t.cscale_palette, t.pie_palette, t.git_palette) = (series(), series(), series());
    }
    t.pie_stroke = Some(hex(p.background));
    t.font_family = FAMILY.into();
    t.responsive = false;
    t
}

fn failure(error: RenderError) -> Failure {
    let RenderError::Parse(error) = error else { return Failure::Syntax { line: 0, kind: 5 } };
    match error {
        ParseError::Syntax { kind, line, .. } => {
            let kind = match kind {
                SyntaxKind::MissingHeader => 1,
                SyntaxKind::UnknownStatement => 2,
                SyntaxKind::InvalidNumber => 3,
                SyntaxKind::Unclosed => 4,
                _ => 5,
            };
            Failure::Syntax { line: u32::try_from(line).unwrap_or(0), kind }
        }
        ParseError::UnknownDiagramType(_) => Failure::UnknownType,
        _ => Failure::Syntax { line: 0, kind: 5 },
    }
}

/// The library writes a sequence number white, on a disc of the arrow colour: light in the dark theme. It takes the
/// background's colour there.
fn readable(svg: String, palette: &Palette) -> String {
    if !palette.dark {
        return svg;
    }
    svg.replace("fill=\"#fff\" font-size=\"11\"", &format!("fill=\"{}\" font-size=\"11\"", hex(palette.background)))
}

/// Whether some character drawn has no glyph in the fonts there are: asked of the drawing made with the app's own, so
/// that a character they lack is found whatever names it.
pub(super) fn lacks_a_glyph(group: &usvg::Group) -> bool {
    group.children().iter().any(|node| match node {
        usvg::Node::Group(group) => lacks_a_glyph(group),
        // Glyph 0 is what a font draws for a character it does not have.
        usvg::Node::Text(text) => text.layouted().iter().any(|span| span.positioned_glyphs.iter().any(|glyph| glyph.id.0 == 0)),
        _ => false,
    })
}

fn options(fonts: Fonts, system_fonts: bool) -> usvg::Options<'static> {
    let mut options = usvg::Options { font_family: FAMILY.into(), ..usvg::Options::default() };
    let database = options.fontdb_mut();
    for font in fonts.0 {
        database.load_font_source(usvg::fontdb::Source::Binary(Arc::new(*font)));
    }
    if system_fonts {
        database.load_system_fonts();
    }
    database.set_serif_family(FAMILY);
    database.set_sans_serif_family(FAMILY);
    database.set_monospace_family(MONOSPACE);
    options.image_href_resolver = usvg::ImageHrefResolver { resolve_data: Box::new(|_, _, _| None), resolve_string: Box::new(|_, _| None) };
    options
}

/// Under this part of its own size a picture that the bounds shrink has no label anybody can read.
pub(super) const LEAST_FACTOR: f32 = 0.25;

/// The factor a picture of this size is drawn at: within what was asked, never more than its own size at the
/// display's scale, and within the bounds. `None` when the bounds alone would make it unreadable.
pub(super) fn factor(width: f32, height: f32, request: &Request) -> Option<f32> {
    let side = MAX_SIDE as f32;
    let bounds = (side / width).min(side / height).min((MAX_PIXELS as f32 / (width * height)).sqrt());
    // A wide one keeps labels that can be read: the width asked for shrinks it no further than `least`.
    let across = (request.width as f32 / width).max(request.least * request.scale);
    let asked = across.min(request.height as f32 / height);
    let factor = asked.min(request.scale).min(bounds);
    (bounds >= LEAST_FACTOR && factor.is_finite() && factor > 0.0).then_some(factor)
}

/// The drawing of a source, as the library and the two readers of its output make it.
pub(super) fn tree(request: &Request, fonts: Fonts) -> Result<usvg::Tree, Failure> {
    let svg = mermaid_svg::render_with(&request.source, &theme(&request.palette)).map_err(failure)?;
    let svg = readable(svg, &request.palette);
    let parse = |system_fonts| usvg::Tree::from_str(&svg, &options(fonts, system_fonts)).map_err(|_| Failure::Stopped);
    // Scanning the system's fonts costs most of the time there is: only for what the app's own do not have.
    let drawn = parse(false)?;
    if !lacks_a_glyph(drawn.root()) {
        return Ok(drawn);
    }
    // Both would count against the child's memory.
    drop(drawn);
    parse(true)
}

/// From the drawing's pixels to the screen's: blue first, and the colour no longer multiplied by the opacity, which
/// GPUI does itself. Left multiplied, every softened edge was darkened twice: a line beside a label's ground.
pub(super) fn straight_bgra(pixel: &mut [u8; 4]) {
    let [red, green, blue, alpha] = *pixel;
    let straight = |colour: u8| match alpha {
        0 | u8::MAX => colour,
        _ => u8::try_from((u32::from(colour) * 255 + u32::from(alpha) / 2) / u32::from(alpha)).unwrap_or(u8::MAX),
    };
    *pixel = [straight(blue), straight(green), straight(red), alpha];
}

pub(super) fn render(request: &Request, fonts: Fonts) -> Result<Picture, Failure> {
    let tree = tree(request, fonts)?;
    let size = tree.size();
    let factor = factor(size.width(), size.height(), request).ok_or(Failure::TooLarge)?;
    // Rounded down, so that a bound met by the factor stays met.
    let side = |length: f32| ((length * factor) as u32).max(1);
    let (width, height) = (side(size.width()), side(size.height()));
    pixel_bytes(width, height).ok_or(Failure::TooLarge)?;
    let mut pixmap = tiny_skia::Pixmap::new(width, height).ok_or(Failure::TooLarge)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(factor, factor), &mut pixmap.as_mut());
    let mut pixels = pixmap.take();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        straight_bgra(pixel);
    }
    Ok(Picture { width, height, own_width: size.width(), own_height: size.height(), pixels })
}
