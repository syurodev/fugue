//! Plays the scripted turn of `demo_turn_script.rs` (FUG-643): `FUGUE_DEMO=1 FUGUE_DEMO_TURN=tail|sent|up`. The
//! transcript is a live one whose reads go to a host made here, so rows, details, images and the older page take the
//! path real answers take, with a pause before each answer as over a link.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use fugue_hostlink::{Command, Delta, Handle, ImagePayload, Live, RowsCommand, RowsUpdate};
use gpui::Context;

use crate::demo_turn_script::{detail, script, Act, DemoHost, DemoReader, IMAGE_PATH, SLOW_TOOL};
use crate::live_turn::LiveTurn;
use crate::rows_apply::names;
use crate::transcript::Transcript;

const ROWS_MS: u64 = 8;
const FAST_MS: u64 = 40;
const SLOW_MS: u64 = 900;
const IMAGE_MS: u64 = 600;
const IMAGE_SIZE: (u32, u32) = (560, 280);

/// How long the demo's host takes to answer.
fn pause(command: &RowsCommand) -> Duration {
    let ms = match command {
        RowsCommand::Detail { item_id, .. } if item_id == SLOW_TOOL => SLOW_MS,
        RowsCommand::Detail { .. } => FAST_MS,
        RowsCommand::LocalImage { .. } | RowsCommand::RemoteImage { .. } | RowsCommand::Attachment { .. } => IMAGE_MS,
        RowsCommand::Read { .. } | RowsCommand::Item { .. } => ROWS_MS,
    };
    Duration::from_millis(ms)
}

/// A gradient, so the picture is told from the canvas on Dark and on Light.
fn picture() -> Option<ImagePayload> {
    let (width, height) = IMAGE_SIZE;
    let shade = |at: u32, of: u32| u8::try_from(60 + at * 140 / of).unwrap_or(u8::MAX);
    let pixels = image::RgbImage::from_fn(width, height, |x, y| image::Rgb([shade(x, width), shade(y, height), 180]));
    let mut data = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut data, image::ImageFormat::Png).ok()?;
    let (width, height) = (i32::try_from(width).ok()?, i32::try_from(height).ok()?);
    Some(ImagePayload { data: data.into_inner(), media_type: "image/png".into(), width, height })
}

/// The answer to a read; `None` for what the script never asks.
fn answer(host: &DemoHost, command: RowsCommand) -> Option<RowsUpdate> {
    match command {
        RowsCommand::Read { session_id, tag, request } => {
            Some(RowsUpdate::Window { session_id, tag, result: Ok(Box::new(host.window(request))) })
        }
        RowsCommand::Detail { session_id, item_id, full } => {
            let result = Ok(Box::new(detail(&item_id)));
            Some(RowsUpdate::Detail { session_id, item_id, full, result })
        }
        RowsCommand::LocalImage { session_id, workspace_id, root_name, path } if path == IMAGE_PATH => {
            Some(RowsUpdate::LocalImage { session_id, workspace_id, root_name, path, result: Ok(picture()?) })
        }
        RowsCommand::LocalImage { .. } | RowsCommand::RemoteImage { .. } | RowsCommand::Attachment { .. } | RowsCommand::Item { .. } => {
            None
        }
    }
}

impl Transcript {
    pub fn demo_turn(session_id: &str, reader: DemoReader, cx: &mut Context<Self>) -> Self {
        let (handle, mut commands) = Handle::watched();
        let mut this = Self::live(handle, cx);
        // No turn runs until the script starts one.
        this.hush.idle = true;
        let host = Rc::new(RefCell::new(DemoHost::new()));
        let answers = host.clone();
        this.timers.push(cx.spawn(async move |this, cx| {
            while let Some(command) = commands.recv().await {
                let Command::Rows(command) = command else { continue };
                let host = answers.clone();
                let sent = this.update(cx, |_, cx| {
                    // Each answer has its own pause, so a slow detail holds nothing else up.
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(pause(&command)).await;
                        let update = answer(&host.borrow(), command);
                        if let Some(update) = update {
                            this.update(cx, |t, cx| t.apply_rows(update, cx)).ok();
                        }
                    })
                    .detach();
                });
                if sent.is_err() {
                    break;
                }
            }
        }));
        this.select(Some(session_id.to_owned()), cx);
        this.set_image_scope("demo".into(), "main".into());
        this.timers.push(cx.spawn(async move |this, cx| {
            for step in script(reader) {
                cx.background_executor().timer(Duration::from_millis(step.after_ms)).await;
                if this.update(cx, |t, cx| t.play(step.name, step.act, &host, cx)).is_err() {
                    break;
                }
            }
        }));
        this
    }

    /// The name of the step played last, for a measurement of what it moved.
    pub fn demo_step(&self) -> Option<&'static str> {
        self.demo_step
    }

    fn play(&mut self, name: &'static str, act: Act, host: &RefCell<DemoHost>, cx: &mut Context<Self>) {
        self.demo_step = Some(name);
        let Some(session) = self.open_session().map(str::to_owned) else { return };
        match act {
            Act::Host(changes) => {
                for change in changes {
                    host.borrow_mut().put(change);
                }
                self.apply_live(&session, Live::State, cx);
            }
            Act::Write { id, kind, text } => {
                let base_revision = self.rows().and_then(|rows| rows.item(id)).map_or(0, |item| item.revision);
                let delta = Delta { item_id: id.into(), base_revision, kind, text, truncated: false };
                self.apply_live(&session, Live::Deltas { items: vec![delta], content_locked: false }, cx);
            }
            Act::Line(label) => {
                self.set_turn(false, label.is_none(), cx);
                self.set_live_turn(label.map(|label| LiveTurn { label: label.into(), tokens: String::new() }), cx);
            }
            Act::Open(id) => {
                if let Some(ix) = self.demo_row_of(id) {
                    self.toggle_open(&crate::tool_toggle_key(id), false, ix, cx);
                }
            }
            Act::Go(id) => {
                let ix = id.and_then(|id| self.demo_row_of(id));
                match ix {
                    Some(ix) => self.land_on(ix, cx),
                    None => self.scroller.update(cx, |scroller, cx| scroller.scroll_to_end(cx)),
                }
            }
            Act::Older => self.request_older(),
        }
    }

    fn demo_row_of(&self, id: &str) -> Option<usize> {
        self.rows()?.rows().iter().position(|row| names(row).contains(&id))
    }
}
