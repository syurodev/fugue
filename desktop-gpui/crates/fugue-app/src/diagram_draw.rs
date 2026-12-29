//! Diagrams drawn by a child of this program (FUG-701): `fugue-native` starts it, the store asks through here.

use std::sync::Arc;

use fugue_native::{DiagramFailure, DiagramPalette, DiagramRenderer, DiagramRequest};
use fugue_store::{DiagramLook, DiagramRoom, DrawDiagram, DrawError, DrawnDiagram};
use gpui::App;

struct Child(DiagramRenderer);

impl DrawDiagram for Child {
    fn draw(&self, source: &str, look: DiagramLook, room: DiagramRoom) -> Result<DrawnDiagram, DrawError> {
        let DiagramLook { dark, background, text, muted, node, border, line, note, tag, series } = look;
        let palette = DiagramPalette { dark, background, text, muted, node, border, line, note, tag, series };
        let DiagramRoom { width, height, scale, least } = room;
        let request = DiagramRequest { source: source.to_owned(), width, height, scale, least, palette };
        let picture = self.0.draw(&request).map_err(|failure| {
            // What depends on the size asked for may succeed at another one.
            let every_size = matches!(failure, DiagramFailure::Syntax { .. } | DiagramFailure::UnknownType | DiagramFailure::Upgraded);
            DrawError { reason: reason(failure), every_size }
        })?;
        let own = (picture.own_width, picture.own_height);
        Ok(DrawnDiagram { width: picture.width, height: picture.height, own, pixels: picture.pixels })
    }
}

/// What the reader is told. Nothing of the source is in it.
fn reason(failure: DiagramFailure) -> String {
    let kind = |kind: u8| match kind {
        1 => "a missing diagram header",
        2 => "a statement it does not know",
        3 => "a number it cannot read",
        4 => "something left open",
        _ => "a malformed statement",
    };
    match failure {
        DiagramFailure::Syntax { line: 0, kind: k } => format!("The diagram has {}.", kind(k)),
        DiagramFailure::Syntax { line, kind: k } => format!("Line {line} has {}.", kind(k)),
        DiagramFailure::UnknownType => "This kind of diagram is not known.".into(),
        DiagramFailure::TooLarge => "The diagram is too large to draw.".into(),
        DiagramFailure::TooSlow => "The diagram took too long to draw.".into(),
        DiagramFailure::TooMuchMemory => "The diagram needs too much memory to draw.".into(),
        DiagramFailure::Stopped => "The diagram could not be drawn.".into(),
        DiagramFailure::Upgraded => "Restart Fugue to draw diagrams: it was upgraded.".into(),
    }
}

/// At the start of the app, while its file is the one that runs.
pub fn install(cx: &mut App) {
    match DiagramRenderer::own_program() {
        Ok(renderer) => fugue_store::install_diagrams(Arc::new(Child(renderer)), cx),
        Err(err) => eprintln!("diagrams are shown as code: {err}"),
    }
}
