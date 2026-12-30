//! Which texts of a message the view may be given while the message is drawn (FUG-496). Plain counts answer for almost
//! every text. A doubtful one is read by the reader of `linking`: a small one where it is drawn, a larger one on its
//! thread, so that no message holds the UI thread.

use gpui::{AnyWeakEntity, App, ElementId, SharedString};

use crate::depth;
use crate::linking;
use crate::parts::{self, View};

/// What the row was last told of one of its parts.
#[derive(Clone)]
struct Held {
    text: SharedString,
    /// `None` while nothing is known of it or of a text it grew from.
    passes: Option<bool>,
    /// The bytes and the tags of the text the verdict was found for, which `text` may have grown from.
    read: (usize, usize),
}

impl Held {
    fn of(text: &SharedString, passes: bool) -> Self {
        Self { text: text.clone(), passes: Some(passes), read: (text.len(), depth::tags(text)) }
    }
}

/// The row whose message is judged.
pub(crate) struct Row<'a> {
    pub(crate) id: &'a ElementId,
    /// Its state: a text it waits for is not read once that is gone.
    pub(crate) holder: AnyWeakEntity,
}

/// The verdicts of one row, by the place of the part.
#[derive(Default)]
pub(crate) struct Judged {
    /// The message as it came, before its files were made links.
    raw: SharedString,
    held: Vec<(usize, Held)>,
    /// An answer is still to come, so the next draw asks again.
    pub(crate) waiting: bool,
}

impl Judged {
    /// The parts of `source`, the message `raw` with its links, one the view may not draw as it is written. `settled`
    /// says that the message grows no more.
    pub(crate) fn parts(&mut self, row: &Row, raw: &SharedString, source: &SharedString, settled: bool, cx: &mut App) -> Option<Vec<View>> {
        let before = std::mem::take(&mut self.held);
        // Only its links changed, so each part is what it was.
        let same = self.raw == *raw;
        self.raw = raw.clone();
        self.waiting = false;
        parts::of_message(source, &mut |ix, text| {
            let prior = before.iter().find(|(at, held)| *at == ix && (same || text.starts_with(held.text.as_str())));
            let (held, passes) = self.judge(row, ix, text, prior.map(|(_, held)| held), settled, cx);
            self.held.push((ix, held));
            passes
        })
    }

    fn judge(&mut self, row: &Row, ix: usize, text: &SharedString, prior: Option<&Held>, settled: bool, cx: &mut App) -> (Held, bool) {
        if let Some(passes) = depth::counted(text) {
            return (Held::of(text, passes), passes);
        }
        // A refused text that has grown is asked about again only when it is whole: a long hostile one would be read
        // at every token.
        if let Some(held) = prior.filter(|held| !settled && held.passes == Some(false)) {
            return (Held { text: text.clone(), ..held.clone() }, false);
        }
        let key = ElementId::NamedChild(std::sync::Arc::new(row.id.clone()), format!("judge:{ix}").into());
        if let Some(passes) = linking::may_draw(&key, row.holder.clone(), text, cx) {
            return (Held::of(text, passes), passes);
        }
        self.waiting = true;
        // Until it is read, the verdict of the longest text it grew from stands: the row's own, or one that was read
        // while the row already waited for a longer text.
        let mut held = prior.cloned().unwrap_or(Held { text: text.clone(), passes: None, read: (0, 0) });
        if let Some((read, passes)) = linking::grown_from(text, cx) {
            if held.passes.is_none() || read.len() > held.read.0 {
                held = Held::of(&read, passes);
            }
        }
        held.text = text.clone();
        // A verdict that passed is not stretched over much new HTML: each tag may be one level more to draw.
        let passes = held.passes == Some(true) && depth::tags(text) <= held.read.1 + depth::TAGS / 2;
        (held, passes)
    }
}
