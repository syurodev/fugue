//! The diagrams of every window (FUG-701): asks for drawings, keeps them and their textures bounded, and remembers per
//! block whether the reader chose its code. The drawing itself is the app's (`DrawDiagram`), in a child process.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use gpui::{App, AppContext as _, Context, Entity, Global, RenderImage, SharedString};

use crate::diagram_model::{DiagramKey, Drawing, Drawings};
use crate::env::env_flag;

/// The most choices and heights remembered.
const REMEMBERED: usize = 4096;

/// The theme's colours for a picture, as red, green and blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct DiagramLook {
    pub dark: bool,
    pub background: [u8; 3],
    pub text: [u8; 3],
    pub muted: [u8; 3],
    pub node: [u8; 3],
    pub border: [u8; 3],
    pub line: [u8; 3],
    pub note: [u8; 3],
    pub tag: [u8; 3],
    pub series: [[u8; 3]; 10],
}

/// What a picture is drawn for: the most pixels wide and high, and the scale it is shown at.
#[derive(Debug, Clone, Copy)]
pub struct DiagramRoom {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    /// The part of its own size under which the width does not shrink a picture; 0 in the zoom view.
    pub least: f32,
}

/// An inline picture is not made narrower than this part of its own size: its labels are still read, and a wider one
/// scrolls sideways.
pub const INLINE_LEAST: f32 = 0.7;

/// Pixels as GPUI takes them: blue first, the colour not multiplied by the opacity.
pub struct DrawnDiagram {
    pub width: u32,
    pub height: u32,
    /// The diagram's own width and height at scale 1.
    pub own: (f32, f32),
    pub pixels: Vec<u8>,
}

/// A picture a block or the zoom view shows.
#[derive(Debug, Clone)]
pub struct DiagramPicture {
    pub image: Arc<RenderImage>,
    pub own: (f32, f32),
}

pub struct DrawError {
    /// Shown to the reader.
    pub reason: String,
    /// Another size would fail the same way.
    pub every_size: bool,
}

/// Draws one diagram. Called off the UI thread and may block.
pub trait DrawDiagram: Send + Sync {
    fn draw(&self, source: &str, look: DiagramLook, room: DiagramRoom) -> Result<DrawnDiagram, DrawError>;
}

struct Job {
    source: SharedString,
    look: DiagramLook,
}

pub struct Diagrams {
    draw: Arc<dyn DrawDiagram>,
    drawings: Drawings<DiagramPicture, Job>,
    /// Blocks whose code the reader chose.
    code: HashSet<String>,
    /// The width a block had last, so that a block that comes back asks for its picture on its first frame.
    width: Option<f32>,
    /// The height a source's picture was shown at, in design pixels.
    heights: HashMap<(u64, usize, u32), f32>,
    owners: u64,
}

struct Shared(Entity<Diagrams>);

impl Global for Shared {}

/// Once, at the start of the app.
pub fn install_diagrams(draw: Arc<dyn DrawDiagram>, cx: &mut App) {
    let diagrams =
        cx.new(|_| Diagrams { draw, drawings: Drawings::default(), code: HashSet::new(), width: None, heights: HashMap::new(), owners: 0 });
    cx.set_global(Shared(diagrams));
}

/// `None` where nothing draws diagrams (tests of the views): their code is shown.
pub fn diagrams(cx: &App) -> Option<Entity<Diagrams>> {
    cx.try_global::<Shared>().map(|shared| shared.0.clone())
}

fn hash(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn drop_textures(gone: Vec<DiagramPicture>, cx: &mut App) {
    for DiagramPicture { image, .. } in gone {
        cx.drop_image(image, None);
    }
}

impl Diagrams {
    /// A number for a block that asks, so that what it waits for and shows can be given up.
    pub fn owner(&mut self) -> u64 {
        self.owners += 1;
        self.owners
    }

    pub fn key(&self, source: &str, look: DiagramLook, room: DiagramRoom, zoom: bool) -> DiagramKey {
        DiagramKey {
            source: (hash(source), source.len()),
            look: hash(look),
            width: room.width,
            height: room.height,
            scale: (room.scale * 100.0).round() as u32,
            zoom,
        }
    }

    /// Counts the vault's locks: a picture taken before the last one is not to be shown.
    pub fn generation(&self) -> u64 {
        self.drawings.generation()
    }

    /// Counts the pictures blocks let go: what had no room may ask again.
    pub fn freed(&self) -> u64 {
        self.drawings.freed()
    }

    pub fn want(
        &mut self,
        owner: u64,
        source: &SharedString,
        look: DiagramLook,
        key: DiagramKey,
        seen: bool,
        cx: &mut Context<Self>,
    ) -> Drawing<DiagramPicture> {
        let freed = self.freed();
        let drawing = self.drawings.want(owner, key, seen, || Job { source: source.clone(), look });
        // A block that waits for room is told, after this: blocks ask while they are drawn, and what is told then is
        // dropped.
        if freed != self.freed() {
            let this = cx.entity_id();
            cx.defer(move |cx| cx.notify(this));
        }
        self.pump(cx);
        drawing
    }

    pub fn release(&mut self, owner: u64, cx: &mut Context<Self>) {
        let freed = self.freed();
        drop_textures(self.drawings.release(owner), cx);
        if freed != self.freed() {
            cx.notify();
        }
    }

    /// The vault locked: every picture, wish, failure and height goes.
    pub fn lock(&mut self, cx: &mut Context<Self>) {
        drop_textures(self.drawings.lock(), cx);
        self.heights.clear();
        cx.notify();
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        while let Some((key, job)) = self.drawings.start() {
            let (draw, generation) = (self.draw.clone(), self.drawings.generation());
            // The demo's skeletons stay: their drawings never end. Not in a release build.
            let held = cfg!(debug_assertions) && env_flag("FUGUE_DEMO_SKELETON", false);
            let drawn = cx.background_executor().spawn(async move {
                if held {
                    std::future::pending::<()>().await;
                }
                let least = if key.zoom { 0.0 } else { INLINE_LEAST };
                let room = DiagramRoom { width: key.width, height: key.height, scale: key.scale as f32 / 100.0, least };
                draw.draw(&job.source, job.look, room).map_err(|e| (e.reason, e.every_size)).and_then(picture)
            });
            cx.spawn(async move |this, cx| {
                let result = drawn.await;
                this.update(cx, |this, cx| {
                    drop_textures(this.drawings.finished(generation, key, result), cx);
                    this.pump(cx);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    pub fn shows_code(&self, block: &str) -> bool {
        self.code.contains(block)
    }

    pub fn show_code(&mut self, block: &str, code: bool, cx: &mut Context<Self>) {
        if code {
            if self.code.len() >= REMEMBERED {
                self.code.clear();
            }
            self.code.insert(block.to_owned());
        } else {
            self.code.remove(block);
        }
        cx.notify();
    }

    pub fn width(&self) -> Option<f32> {
        self.width
    }

    pub fn keep_width(&mut self, width: f32) {
        self.width = Some(width);
    }

    /// The height a source's picture had in a block `width` wide (in steps, as widths are asked).
    pub fn height(&self, source: &str, width: u32) -> Option<f32> {
        self.heights.get(&(hash(source), source.len(), width)).copied()
    }

    pub fn keep_height(&mut self, source: &str, width: u32, height: f32) {
        if self.heights.len() >= REMEMBERED {
            self.heights.clear();
        }
        self.heights.insert((hash(source), source.len(), width), height);
    }
}

fn picture(drawn: DrawnDiagram) -> Result<(DiagramPicture, usize), (String, bool)> {
    let bytes = drawn.pixels.len();
    let buffer = image::RgbaImage::from_raw(drawn.width, drawn.height, drawn.pixels);
    let buffer = buffer.ok_or_else(|| ("The diagram could not be drawn.".to_owned(), false))?;
    let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
    Ok((DiagramPicture { image, own: drawn.own }, bytes))
}
