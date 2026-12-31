//! Which texts of a message the view may be given while the message is drawn (FUG-496). Plain counts answer for almost
//! every text, at every length it has as it grows. A doubtful one is shown as written until the message is whole, then
//! read by the reader of `linking`: a small one where it is drawn, a larger one on its thread, so that no message holds
//! the UI thread. No verdict is kept for a text that has grown: what was added can make marks that were read as code
//! into links and emphasis, and no count of what is new sees that.

use std::collections::HashMap;

use gpui::{AnyWeakEntity, App, ElementId, SharedString};

use crate::depth;
use crate::linking;
use crate::parts::{self, Verdict, View};

fn verdict(passes: bool) -> Verdict {
    if passes {
        Verdict::Drawn
    } else {
        Verdict::Refused
    }
}

/// The row whose message is judged.
pub(crate) struct Row<'a> {
    pub(crate) id: &'a ElementId,
    /// Its state: a text it waits for is not read once that is gone.
    pub(crate) holder: AnyWeakEntity,
}

/// What one row was told of its parts, and waits for.
#[derive(Default)]
pub(crate) struct Judged {
    /// Whether each part that was read passes, by its place, for the text `parts` is given until `forget`. The cache of
    /// the reader is shared and holds only so many answers: a row that asked it again at each draw could push out, with
    /// its own reads, the one it waits for, and never settle.
    read: HashMap<usize, bool>,
    /// An answer is still to come, so the next draw asks again.
    pub(crate) waiting: bool,
}

impl Judged {
    /// The text of the message is another one, or has become whole: nothing said of its parts stands.
    pub(crate) fn forget(&mut self) {
        self.read.clear();
    }

    /// The parts of `source`, the text of a message with its links, one the view may not draw as it is written.
    /// `settled` says that the message is whole.
    pub(crate) fn parts(&mut self, row: &Row, source: &SharedString, settled: bool, cx: &mut App) -> Option<Vec<View>> {
        self.waiting = false;
        parts::of_message(source, &mut |ix, text| self.judge(row, ix, text, settled, cx))
    }

    fn judge(&mut self, row: &Row, ix: usize, text: &SharedString, settled: bool, cx: &mut App) -> Verdict {
        if let Some(passes) = depth::counted(text) {
            return verdict(passes);
        }
        if !settled {
            return Verdict::Waiting;
        }
        if let Some(&passes) = self.read.get(&ix) {
            return verdict(passes);
        }
        let key = ElementId::NamedChild(std::sync::Arc::new(row.id.clone()), format!("judge:{ix}").into());
        match linking::may_draw(&key, row.holder.clone(), text, cx) {
            Some(passes) => {
                self.read.insert(ix, passes);
                verdict(passes)
            }
            None => {
                self.waiting = true;
                Verdict::Waiting
            }
        }
    }
}
