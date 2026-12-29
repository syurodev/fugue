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
}

/// Pixels as the drawing gives them: premultiplied, blue first.
pub struct DrawnDiagram {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Draws one diagram. Called off the UI thread and may block. The error is the reason shown to the reader.
pub trait DrawDiagram: Send + Sync {
    fn draw(&self, source: &str, look: DiagramLook, width: u32, scale: f32) -> Result<DrawnDiagram, String>;
}

struct Job {
    source: SharedString,
    look: DiagramLook,
}

pub struct Diagrams {
    draw: Arc<dyn DrawDiagram>,
    drawings: Drawings<Arc<RenderImage>, Job>,
    /// Blocks whose code the reader chose.
    code: HashSet<String>,
    /// The room a block had last, so that a block that comes back asks for its picture on its first frame.
    room: Option<f32>,
    /// The height a source's picture was shown at, in design pixels.
    heights: HashMap<(u64, usize), f32>,
    owners: u64,
}

struct Shared(Entity<Diagrams>);

impl Global for Shared {}

/// Once, at the start of the app.
pub fn install_diagrams(draw: Arc<dyn DrawDiagram>, cx: &mut App) {
    let diagrams =
        cx.new(|_| Diagrams { draw, drawings: Drawings::default(), code: HashSet::new(), room: None, heights: HashMap::new(), owners: 0 });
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

pub fn diagram_key(source: &str, look: DiagramLook, width: u32, scale: f32) -> DiagramKey {
    DiagramKey { source: (hash(source), source.len()), look: hash(look), width, scale: (scale * 100.0).round() as u32 }
}

impl Diagrams {
    /// A number for a block that asks, so that what it waits for can be given up.
    pub fn owner(&mut self) -> u64 {
        self.owners += 1;
        self.owners
    }

    pub fn want(
        &mut self,
        owner: u64,
        source: &SharedString,
        look: DiagramLook,
        width: u32,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Drawing<Arc<RenderImage>> {
        let key = diagram_key(source, look, width, scale);
        let drawing = self.drawings.want(owner, key, || Job { source: source.clone(), look });
        self.pump(cx);
        drawing
    }

    pub fn release(&mut self, owner: u64) {
        self.drawings.release(owner);
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        while let Some((key, job)) = self.drawings.start() {
            let draw = self.draw.clone();
            // The demo's skeletons stay: their drawings never end.
            let held = env_flag("FUGUE_DEMO_SKELETON", false);
            let drawn = cx.background_executor().spawn(async move {
                if held {
                    std::future::pending::<()>().await;
                }
                let scale = key.scale as f32 / 100.0;
                draw.draw(&job.source, job.look, key.width, scale).and_then(picture)
            });
            cx.spawn(async move |this, cx| {
                let result = drawn.await;
                this.update(cx, |this, cx| {
                    for gone in this.drawings.finished(key, result) {
                        cx.drop_image(gone, None);
                    }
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

    pub fn room(&self) -> Option<f32> {
        self.room
    }

    pub fn keep_room(&mut self, room: f32) {
        self.room = Some(room);
    }

    pub fn height(&self, source: &str) -> Option<f32> {
        self.heights.get(&(hash(source), source.len())).copied()
    }

    pub fn keep_height(&mut self, source: &str, height: f32) {
        if self.heights.len() >= REMEMBERED {
            self.heights.clear();
        }
        self.heights.insert((hash(source), source.len()), height);
    }
}

fn picture(drawn: DrawnDiagram) -> Result<(Arc<RenderImage>, usize), String> {
    let bytes = drawn.pixels.len();
    let buffer = image::RgbaImage::from_raw(drawn.width, drawn.height, drawn.pixels);
    let buffer = buffer.ok_or_else(|| "The diagram could not be drawn.".to_owned())?;
    Ok((Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])), bytes))
}
