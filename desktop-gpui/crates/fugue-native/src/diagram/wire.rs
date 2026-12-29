//! What passes between the app and the child: a request on its input, one frame on its output. Both sides read with
//! bounds. A version in the magic word tells a child of another release (the file was replaced by an upgrade).

use std::io::{self, Read, Write};

use super::render::LEAST_FACTOR;

/// The first argument that makes the program draw a diagram and do nothing else.
pub const CHILD_ARGUMENT: &str = "--draw-diagram";
/// The longest source: the app sends no more and the child reads no more.
pub const MAX_SOURCE_BYTES: usize = 64 * 1024;
pub const MAX_SIDE: u32 = 8192;
pub const MAX_PIXELS: u64 = 16 * 1024 * 1024;

const ASK: &[u8; 4] = b"FDQ1";
const ANSWER: &[u8; 4] = b"FDA1";
/// The series colours a palette holds.
pub const SERIES: usize = 10;
const COLOURS: usize = 8 + SERIES;

/// The colours of a drawing, as red, green and blue: all of them the app's, the child has none of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Palette {
    pub dark: bool,
    pub background: [u8; 3],
    pub text: [u8; 3],
    pub muted: [u8; 3],
    pub node: [u8; 3],
    pub border: [u8; 3],
    pub line: [u8; 3],
    pub note: [u8; 3],
    pub tag: [u8; 3],
    /// Of the series of a chart, in the dark theme.
    pub series: [[u8; 3]; SERIES],
}

impl Palette {
    fn colours(&self) -> [[u8; 3]; COLOURS] {
        let mut all = [[0; 3]; COLOURS];
        let named = [self.background, self.text, self.muted, self.node, self.border, self.line, self.note, self.tag];
        for (to, from) in all.iter_mut().zip(named.into_iter().chain(self.series)) {
            *to = from;
        }
        all
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub source: String,
    /// The most pixels the picture may be wide: the width shown times the display's scale.
    pub width: u32,
    /// The most pixels it may be high.
    pub height: u32,
    /// The display's scale: the picture is never drawn larger than its own size at this scale.
    pub scale: f32,
    /// The part of its own size (at `scale`) under which `width` does not make the picture smaller: it is drawn wider
    /// than asked instead, and the app scrolls it. 0 to fit whatever the width.
    pub least: f32,
    pub palette: Palette,
}

/// A drawn diagram: `width * height` pixels, blue first, the colour not multiplied by the opacity.
#[derive(Clone, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// The diagram's own size, at scale 1: what it is shown by, however many pixels it was drawn with.
    pub own_width: f32,
    pub own_height: f32,
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({}x{})", self.width, self.height)
    }
}

/// Why there is no picture. Nothing of the source is in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The source is not a diagram: the line, or 0, and what was wrong.
    Syntax {
        line: u32,
        kind: u8,
    },
    UnknownType,
    TooLarge,
    TooSlow,
    TooMuchMemory,
    /// The child ended without an answer.
    Stopped,
    /// The child is of another release.
    Upgraded,
}

fn number(from: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    from.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn byte(from: &mut impl Read) -> io::Result<u8> {
    let mut bytes = [0; 1];
    from.read_exact(&mut bytes)?;
    Ok(bytes[0])
}

fn wrong() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

pub fn write_request(to: &mut impl Write, request: &Request) -> io::Result<()> {
    let length = u32::try_from(request.source.len()).map_err(|_| wrong())?;
    to.write_all(ASK)?;
    to.write_all(&request.width.to_le_bytes())?;
    to.write_all(&request.height.to_le_bytes())?;
    to.write_all(&request.scale.to_le_bytes())?;
    to.write_all(&request.least.to_le_bytes())?;
    to.write_all(&[u8::from(request.palette.dark)])?;
    for colour in request.palette.colours() {
        to.write_all(&colour)?;
    }
    to.write_all(&length.to_le_bytes())?;
    to.write_all(request.source.as_bytes())?;
    to.flush()
}

pub(super) fn read_request(from: &mut impl Read) -> io::Result<Request> {
    let mut magic = [0; 4];
    from.read_exact(&mut magic)?;
    if &magic != ASK {
        return Err(wrong());
    }
    let width = number(from)?;
    let height = number(from)?;
    let scale = f32::from_bits(number(from)?);
    let least = f32::from_bits(number(from)?);
    let dark = byte(from)? != 0;
    let mut colours = [[0u8; 3]; COLOURS];
    for colour in &mut colours {
        from.read_exact(colour)?;
    }
    let length = number(from)? as usize;
    if length > MAX_SOURCE_BYTES {
        return Err(wrong());
    }
    let mut source = vec![0; length];
    from.read_exact(&mut source)?;
    let source = String::from_utf8(source).map_err(|_| wrong())?;
    let [background, text, muted, node, border, line, note, tag, series @ ..] = colours;
    Ok(Request {
        source,
        width,
        height,
        scale,
        least,
        palette: Palette { dark, background, text, muted, node, border, line, note, tag, series },
    })
}

pub(super) fn write_answer(to: &mut impl Write, answer: &Result<Picture, Failure>) -> io::Result<()> {
    to.write_all(ANSWER)?;
    match answer {
        Ok(picture) => {
            to.write_all(&[0])?;
            to.write_all(&picture.width.to_le_bytes())?;
            to.write_all(&picture.height.to_le_bytes())?;
            to.write_all(&picture.own_width.to_le_bytes())?;
            to.write_all(&picture.own_height.to_le_bytes())?;
            to.write_all(&picture.pixels)?;
        }
        Err(Failure::Syntax { line, kind }) => {
            to.write_all(&[1, *kind])?;
            to.write_all(&line.to_le_bytes())?;
        }
        Err(Failure::UnknownType) => to.write_all(&[2])?,
        Err(Failure::TooLarge) => to.write_all(&[3])?,
        Err(_) => to.write_all(&[4])?,
    }
    to.flush()
}

/// The pixels of a picture of this size, when it is within what is allowed.
pub(super) fn pixel_bytes(width: u32, height: u32) -> Option<usize> {
    let pixels = u64::from(width) * u64::from(height);
    let allowed = width > 0 && height > 0 && width <= MAX_SIDE && height <= MAX_SIDE && pixels <= MAX_PIXELS;
    allowed.then(|| usize::try_from(pixels * 4).ok()).flatten()
}

/// The child's frame. The size is checked before anything of it is allocated, and nothing is read past it.
pub(super) fn read_answer(from: &mut impl Read) -> Result<Picture, Failure> {
    let lost = |_| Failure::Stopped;
    let mut magic = [0; 4];
    from.read_exact(&mut magic).map_err(lost)?;
    if &magic != ANSWER {
        return Err(if magic.starts_with(b"FDA") { Failure::Upgraded } else { Failure::Stopped });
    }
    match byte(from).map_err(lost)? {
        0 => {
            let width = number(from).map_err(lost)?;
            let height = number(from).map_err(lost)?;
            let bytes = pixel_bytes(width, height).ok_or(Failure::TooLarge)?;
            let own_width = f32::from_bits(number(from).map_err(lost)?);
            let own_height = f32::from_bits(number(from).map_err(lost)?);
            // The largest side of its own that the bounds still draw (`render::factor`).
            let most = MAX_SIDE as f32 / LEAST_FACTOR;
            let sized = |side: f32| side > 0.0 && side <= most;
            if !sized(own_width) || !sized(own_height) {
                return Err(Failure::Stopped);
            }
            let mut pixels = vec![0; bytes];
            from.read_exact(&mut pixels).map_err(lost)?;
            Ok(Picture { width, height, own_width, own_height, pixels })
        }
        1 => {
            let kind = byte(from).map_err(lost)?;
            Err(Failure::Syntax { kind, line: number(from).map_err(lost)? })
        }
        2 => Err(Failure::UnknownType),
        3 => Err(Failure::TooLarge),
        _ => Err(Failure::Stopped),
    }
}
