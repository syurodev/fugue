//! What of a message may be drawn now (FUG-496). A plain one is drawn at once. Another is read by the parser on a
//! thread of its own; meanwhile the last approved text of the same view stays, and a view that has none holds its
//! place quietly before it shows the source. Verdicts are kept by text and shared by every view, so a row scrolled
//! back, or a session opened again, is drawn at once. The list draws rows beyond the screen, so they ask early.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc;
use std::time::Duration;

use gpui::{Context, Global, SharedString, Task};

use crate::answer::{answer, Answer};
use crate::md_blocks::{views, View};
use crate::nesting;

/// How long a view with nothing approved holds its place before it shows the source.
const QUIET: Duration = Duration::from_millis(100);
/// How long an older text stays in place of a newer one that is still being read.
const STALE: Duration = Duration::from_secs(1);
/// A longer text that is not plain is not read: the parser is slow on some (a few seconds at this size), and one
/// thread reads for every view.
pub(crate) const LONGEST: usize = 64 * 1024;
/// How much text the kept verdicts may hold.
const KEPT: usize = 4 * 1024 * 1024;
/// Room for the parser, and for the drop of any tree it can make.
const STACK: usize = 64 * 1024 * 1024;

/// The parts to draw; `None` for a text shown as its source.
pub(crate) type Verdict = Option<Vec<View>>;

pub(crate) struct Job {
    parts: Vec<View>,
    answer: Answer<Verdict>,
}

impl Job {
    pub(crate) fn run(self) {
        self.answer.send(judge(self.parts));
    }
}

/// Every text of every part, as itself: each is read by the view as a document of its own.
fn judge(mut parts: Vec<View>) -> Verdict {
    for part in &mut parts {
        let text = match part {
            View::Prose(text) => text,
            View::Code { source, .. } => source,
            View::Alert { body, .. } => body,
            View::Image { .. } => continue,
        };
        *text = nesting::safe(text)?;
    }
    Some(parts)
}

/// The kept verdicts, the oldest first out, and where the jobs go.
pub(crate) struct Verdicts {
    kept: HashMap<SharedString, Verdict>,
    order: VecDeque<SharedString>,
    size: usize,
    pub(crate) run: Box<dyn Fn(Job)>,
}

impl Global for Verdicts {}

impl Default for Verdicts {
    fn default() -> Self {
        let (jobs, taken) = mpsc::channel::<Job>();
        let reader = std::thread::Builder::new().name("message".into()).stack_size(STACK);
        // A thread that cannot start drops every job, which reads as refused.
        drop(reader.spawn(move || taken.into_iter().for_each(Job::run)));
        Self { kept: HashMap::new(), order: VecDeque::new(), size: 0, run: Box::new(move |job| drop(jobs.send(job))) }
    }
}

impl Verdicts {
    fn keep(&mut self, source: SharedString, verdict: Verdict) {
        self.size += source.len();
        if self.kept.insert(source.clone(), verdict).is_some() {
            self.size -= source.len();
            return;
        }
        self.order.push_back(source);
        while self.size > KEPT && self.order.len() > 1 {
            let Some(old) = self.order.pop_front() else { break };
            self.size -= old.len();
            self.kept.remove(&old);
        }
    }
}

/// What a view draws.
pub(crate) enum Shown {
    /// Approved parts, of this text or of an older one.
    Parts(SharedString, Vec<View>),
    /// The source, as written.
    Plain,
    /// Nothing yet, in the place of the source.
    Held,
}

/// One view's own: what it showed last, and what it is waiting for.
#[derive(Default)]
pub(crate) struct Gate {
    source: SharedString,
    parts: Vec<View>,
    plain: bool,
    approved: Option<(SharedString, Vec<View>)>,
    /// The last verdict refused: an older approved text is not to come back over it.
    refused: bool,
    reading: Option<Task<()>>,
    waited: Duration,
}

impl Gate {
    fn approve(&mut self, source: SharedString, verdict: Verdict) {
        self.refused = verdict.is_none();
        self.approved = verdict.map(|parts| (source, parts));
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let source = self.source.clone();
        let (answer, answered) = answer();
        (cx.default_global::<Verdicts>().run)(Job { parts: self.parts.clone(), answer });
        self.waited = Duration::ZERO;
        // Asked by a timer: a wake from another thread would not be seen by the tests' clock.
        self.reading = Some(cx.spawn(async move |this, cx| {
            let mut step = Duration::from_millis(2);
            let verdict = loop {
                if let Some(verdict) = answered.taken() {
                    break verdict.flatten();
                }
                cx.background_executor().timer(step).await;
                let drawn = this.update(cx, |gate, cx| {
                    let before = gate.waited;
                    gate.waited += step;
                    if [QUIET, STALE].iter().any(|limit| before < *limit && gate.waited >= *limit) {
                        cx.notify();
                    }
                });
                if drawn.is_err() {
                    return;
                }
                step = (step * 2).min(QUIET / 2);
            };
            let _ = this.update(cx, |gate, cx| {
                cx.default_global::<Verdicts>().keep(source.clone(), verdict.clone());
                gate.reading = None;
                gate.approve(source, verdict);
                cx.notify();
            });
        }));
    }

    pub(crate) fn show(&mut self, source: &SharedString, cx: &mut Context<Self>) -> Shown {
        if self.source != *source {
            self.source = source.clone();
            self.parts = views(source);
            // A text in one piece is read whole, as it is written.
            if matches!(self.parts.as_slice(), [View::Prose(_)]) {
                self.parts = vec![View::Prose(source.clone())];
            }
            self.plain = self.parts.iter().all(|part| part.text().is_none_or(|text| nesting::plainly_shallow(text)));
        }
        if self.plain {
            self.approve(source.clone(), Some(self.parts.clone()));
        } else if let Some(verdict) = cx.default_global::<Verdicts>().kept.get(source).cloned() {
            self.approve(source.clone(), verdict);
        } else if source.len() > LONGEST {
            self.approve(source.clone(), None);
        } else if self.reading.is_none() {
            self.read(cx);
        }
        match &self.approved {
            Some((of, parts)) if of == source => Shown::Parts(of.clone(), parts.clone()),
            Some((of, parts)) if self.waited < STALE => Shown::Parts(of.clone(), parts.clone()),
            None if !self.refused && self.waited < QUIET => Shown::Held,
            _ => Shown::Plain,
        }
    }
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;
