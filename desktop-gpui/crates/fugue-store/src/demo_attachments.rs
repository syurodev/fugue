//! Messages with images and files for the demo (FUG-683): `FUGUE_DEMO=1 FUGUE_DEMO_ROWS=1 FUGUE_DEMO_ATTACHMENTS=1`.
//! The pictures are read as from a host, so they are decoded and drawn the way real ones are. Everything is made up.

use std::time::Duration;

use fugue_hostlink::pb::transcript::{TranscriptMessageAttachment, TranscriptRowItem, TranscriptRowSpec};
use fugue_hostlink::{Command, ComposerCommand, Handle, ImagePayload, RowsCommand, RowsUpdate, RowsWindow};
use gpui::Context;

use crate::demo_rows::{message, row, words};
use crate::transcript::Transcript;

/// The pause before a picture's answer, so that its waiting box is seen.
const IMAGE_MS: u64 = 400;

/// The items with files: their id and each file's name, kind, size as the host words it and, for a picture, its size in
/// pixels and hue.
const SENT: [(&str, &str, &[File]); 4] = [
    ("one", "The end of the list jumps here. Can you see why?", &[image("scroll-jump.png", "212 KB", (1280, 720), 0)]),
    (
        "three",
        "Before, during and after the turn.",
        &[
            image("before-the-turn.png", "96 KB", (900, 600), 1),
            image("while-it-streams.png", "104 KB", (600, 900), 2),
            image("after-the-turn.png", "88 KB", (800, 800), 3),
        ],
    ),
    (
        "file",
        "",
        &[
            File { name: "quarterly-rendering-budget-review-final.pdf", kind: "pdf", size_label: "1.4 MB", picture: None, path: "" },
            File { name: "trace.log", kind: "text", size_label: "18 KB", picture: None, path: "" },
        ],
    ),
    (
        "paths",
        "Compare these with the portal notes.",
        &[
            named("/srv/docs/CoreBS developer portal.md", "CoreBS developer portal.md", "file", "4 KB"),
            image("portal-home.png", "88 KB", (900, 600), 1),
            named("/srv/docs/portal-assets", "portal-assets", "folder", "Folder"),
            named(
                "/srv/docs/quarterly-developer-portal-migration-checklist-final.yaml",
                "quarterly-developer-portal-migration-checklist-final.yaml",
                "file",
                "12 KB",
            ),
        ],
    ),
];

struct File {
    name: &'static str,
    kind: &'static str,
    size_label: &'static str,
    picture: Option<((u32, u32), u8)>,
    /// Set for a file or folder sent by its path.
    path: &'static str,
}

const fn named(path: &'static str, name: &'static str, kind: &'static str, size_label: &'static str) -> File {
    File { name, kind, size_label, picture: None, path }
}

const fn image(name: &'static str, size_label: &'static str, side: (u32, u32), hue: u8) -> File {
    File { name, kind: "image", size_label, picture: Some((side, hue)), path: "" }
}

fn spec(files: &[File]) -> TranscriptRowSpec {
    let files = (0..).zip(files).map(|(index, file)| TranscriptMessageAttachment {
        index,
        name: file.name.into(),
        kind: file.kind.into(),
        size_label: file.size_label.into(),
        readable: file.picture.is_some(),
        path: file.path.into(),
    });
    TranscriptRowSpec { verb: "message".into(), attachments: files.collect(), ..Default::default() }
}

fn window() -> RowsWindow {
    let (mut rows, mut items): (Vec<_>, Vec<TranscriptRowItem>) = (Vec::new(), Vec::new());
    for (n, (id, text, files)) in (0..).zip(SENT) {
        let mut item = message(id, 2 * n + 1, words(text, "14:32", !text.is_empty()));
        item.spec = Some(spec(files));
        items.push(item);
        rows.push(row(id, "user", ""));
        let answer = format!("answer-{id}");
        items.push(message(&answer, 2 * n + 2, words("I have them.", "14:33", true)));
        rows.push(row(&answer, "assistant", "Sonnet 5.5 \u{00b7} 1.2s"));
    }
    let end = 2 * SENT.len() as u64;
    RowsWindow {
        rows,
        items,
        has_more: false,
        next_before_sequence: 0,
        sequence: end,
        start_sequence: 1,
        end_sequence: end,
        partial_turn: false,
    }
}

/// A flat picture with a frame and a few bars, so that cropping and its corners can be seen.
fn picture(item_id: &str, index: u32) -> Option<ImagePayload> {
    let files = SENT.iter().find(|(id, ..)| *id == item_id)?.2;
    let ((width, height), hue) = files.get(usize::try_from(index).ok()?)?.picture?;
    let base = [[58, 110, 190], [46, 140, 110], [170, 104, 52], [122, 88, 170]][usize::from(hue % 4)];
    let pixels = image::RgbImage::from_fn(width, height, |x, y| {
        let framed = x < 24 || y < 24 || x >= width - 24 || y >= height - 24;
        let bar = y % 120 < 36 && x > 80 && x < width / 2 + (y / 120) * 60;
        let shift = u8::try_from(y * 40 / height).unwrap_or(0);
        image::Rgb(match (framed, bar) {
            (true, _) => [230, 232, 236],
            (false, true) => [245, 246, 248],
            (false, false) => base.map(|c: u8| c.saturating_add(shift)),
        })
    });
    let mut data = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut data, image::ImageFormat::Png).ok()?;
    let (width, height) = (i32::try_from(width).ok()?, i32::try_from(height).ok()?);
    Some(ImagePayload { data: data.into_inner(), media_type: "image/png".into(), width, height })
}

/// The files of the demo message `id`, as a host lists them.
pub(crate) fn sent_files(id: &str) -> Vec<TranscriptMessageAttachment> {
    SENT.iter().find(|(sent, ..)| *sent == id).map(|(_, _, files)| spec(files).attachments).unwrap_or_default()
}

impl Transcript {
    pub(crate) fn demo_attachments(session_id: &str, cx: &mut Context<Self>) -> Self {
        let mut this = Self::demo_pictures(cx);
        this.seed(session_id, window(), cx);
        this
    }

    /// A demo transcript whose pictures are answered as a host answers them.
    pub(crate) fn demo_pictures(cx: &mut Context<Self>) -> Self {
        let (handle, mut commands) = Handle::watched();
        let mut this = Self::live(handle, cx);
        this.timers.push(cx.spawn(async move |this, cx| {
            while let Some(command) = commands.recv().await {
                // A press on "Send now" is answered, so that the control of the demo does not stay busy.
                if let Command::Composer(ComposerCommand::SendNow { command_id, item_id, .. }) = &command {
                    if this.update(cx, |t, cx| t.on_sent_now(item_id, command_id, cx)).is_err() {
                        break;
                    }
                }
                let Command::Rows(RowsCommand::Attachment { session_id, item_id, index, read }) = command else { continue };
                cx.background_executor().timer(Duration::from_millis(IMAGE_MS)).await;
                let Some(payload) = picture(&item_id, index) else { continue };
                let update = RowsUpdate::Attachment { session_id, item_id, index, read, result: Ok(payload) };
                if this.update(cx, |t, cx| t.apply_rows(update, cx)).is_err() {
                    break;
                }
            }
        }));
        this
    }
}
