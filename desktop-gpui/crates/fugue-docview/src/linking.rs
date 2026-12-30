//! The reader of the texts of messages (FUG-496), which answers two questions that take a parse: where the spans of a
//! message are made links, and whether a doubtful text may be drawn (`judged`). Only a text that costs little is read
//! where it is drawn. A larger one is read once on a thread of its own, and its row is drawn again with the answer.
//! What was read is kept per text, and dropped when the vault is locked.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::{select, Either};
use gpui::{AnyWeakEntity, App, AppContext as _, Context, ElementId, Entity, Global, SharedString};

use fugue_store::{TranscriptFileRefAnnotation, TranscriptRowSpec};

use crate::answer::{answer, Answered};
use crate::{depth, file_refs, pieces};

/// A text is read where it is drawn up to this weight, which is under 1 ms in a release build for the worst text
/// measured: each byte counts one, a backtick `TICK` more, and each line and each mark the parser has to pair `HEAVY`
/// more. Some 1 KiB of an ordinary answer.
const INLINE: usize = 1500;
const HEAVY: usize = 12;
const TICK: usize = 3;
/// A longer message keeps plain spans. The worst texts of this size take the parser 1 to 3 s, four times as long ones
/// 50 s, and its thread cannot be stopped.
const LONGEST: usize = 64 << 10;
/// What is kept of the texts read: this many of them, and about this many bytes.
const KEPT: usize = 64;
const KEPT_BYTES: usize = 4 << 20;
/// Threads that read at one time. One that is past the limit cannot be stopped, and counts until it ends.
const READERS: usize = 2;
/// A text that takes longer to read than this keeps its plain spans, and one asked about is shown as written.
const LIMIT: Duration = Duration::from_secs(3);

/// A text and what is asked of it: with the files the host listed, where its links are; with none, whether it may be
/// drawn.
#[derive(PartialEq)]
struct Job {
    source: SharedString,
    listed: Option<Vec<TranscriptFileRefAnnotation>>,
}

impl Job {
    /// The text with its links, `None` for none. Of a text asked about, something (nothing in it) when it may be drawn.
    fn read(&self) -> Option<String> {
        match &self.listed {
            Some(listed) => file_refs::rewritten(&self.source, listed),
            None => depth::drawable(&self.source).then(String::new),
        }
    }
}

fn small(source: &str) -> bool {
    let weight = |byte: u8| match byte {
        b'\n' | b'\r' | b'*' | b'_' | b'~' | b'[' | b'|' => HEAVY,
        b'`' => TICK,
        _ => 0,
    };
    source.len() <= INLINE && source.len() + source.bytes().map(weight).sum::<usize>() <= INLINE
}

/// Reads a job.
type Reader = fn(Arc<Job>) -> Answered<Option<String>>;

/// On a thread with the room the document reader has.
fn on_a_thread(job: Arc<Job>) -> Answered<Option<String>> {
    let (answer, answered) = answer();
    let reader = std::thread::Builder::new().name("texts".into()).stack_size(pieces::STACK);
    // A thread that cannot start drops the sender, which reads as no links, or as not to be drawn.
    drop(reader.spawn(move || answer.send(job.read())));
    answered
}

/// The texts read and being read, one for the whole client.
struct Linker {
    kept: VecDeque<(Arc<Job>, Option<SharedString>)>,
    /// The newest text each row waits for. The handle is gone once the row is no longer drawn.
    waiting: VecDeque<(ElementId, AnyWeakEntity, Arc<Job>)>,
    running: Vec<Arc<Job>>,
    /// Goes up at each lock: what was asked before it is not kept.
    locks: u64,
    read: Reader,
}

impl Linker {
    fn found(&self, job: &Job) -> Option<Option<SharedString>> {
        self.kept.iter().find(|(read, _)| **read == *job).map(|(_, out)| out.clone())
    }

    /// What `job` came to, when it is known; else it is read in its turn, in place of what `row` waited for before.
    fn ask(&mut self, row: &ElementId, holder: AnyWeakEntity, job: Arc<Job>, cx: &mut Context<Self>) -> Option<Option<SharedString>> {
        // Asked again at each draw: a row that waits for the same text keeps its turn.
        if let Some(entry) = self.waiting.iter_mut().find(|(held, _, queued)| held == row && *queued == job) {
            entry.1 = holder;
            return None;
        }
        self.waiting.retain(|(held, ..)| held != row);
        if let Some(out) = self.found(&job) {
            return Some(out);
        }
        if small(&job.source) {
            let out = job.read().map(SharedString::from);
            self.keep(self.locks, job, out.clone());
            return Some(out);
        }
        if !self.running.contains(&job) {
            self.waiting.push_back((row.clone(), holder, job));
            self.start(cx);
        }
        None
    }

    fn keep(&mut self, locks: u64, job: Arc<Job>, out: Option<SharedString>) {
        if locks != self.locks || self.found(&job).is_some() {
            return;
        }
        self.kept.push_front((job, out));
        let mut bytes = 0;
        let within = self.kept.iter().take(KEPT).take_while(|(job, out)| {
            bytes += job.source.len() + out.as_ref().map_or(0, |out| out.len());
            bytes <= KEPT_BYTES
        });
        let count = within.count().max(1);
        self.kept.truncate(count);
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        while self.running.len() < READERS {
            let Some((_, holder, job)) = self.waiting.pop_front() else { return };
            // Its row is no longer shown, or another row had the same text read in the meantime.
            if holder.upgrade().is_none() || self.found(&job).is_some() || self.running.contains(&job) {
                continue;
            }
            self.running.push(job.clone());
            let (answered, locks) = ((self.read)(job.clone()), self.locks);
            cx.spawn(async move |this, cx| {
                let limit = cx.background_executor().timer(LIMIT);
                let out = match select(answered, limit).await {
                    Either::Left((out, _)) => out.flatten(),
                    Either::Right((_, late)) => {
                        late.give_up();
                        this.update(cx, |this, cx| {
                            this.keep(locks, job.clone(), None);
                            cx.notify();
                        })
                        .ok();
                        drop(late.await);
                        None
                    }
                };
                this.update(cx, |this, cx| {
                    this.running.retain(|held| !Arc::ptr_eq(held, &job));
                    this.keep(locks, job, out.map(SharedString::from));
                    this.start(cx);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }
}

struct Shared(Entity<Linker>);

impl Global for Shared {}

fn linker(cx: &mut App) -> Entity<Linker> {
    if let Some(shared) = cx.try_global::<Shared>() {
        return shared.0.clone();
    }
    let linker = cx.new(|_| Linker { kept: VecDeque::new(), waiting: VecDeque::new(), running: Vec::new(), locks: 0, read: on_a_thread });
    cx.set_global(Shared(linker.clone()));
    linker
}

/// Whether a view may draw `source`, when that is known; else it is read in its turn, in place of what `key` waited
/// for before. It is read while `holder`, the state of the row, is there.
pub(crate) fn may_draw(key: &ElementId, holder: AnyWeakEntity, source: &SharedString, cx: &mut App) -> Option<bool> {
    let job = Arc::new(Job { source: source.clone(), listed: None });
    linker(cx).update(cx, |linker, cx| linker.ask(key, holder, job, cx)).map(|out| out.is_some())
}

/// The longest text asked about that `source` grew from, and whether it may be drawn.
pub(crate) fn grown_from(source: &str, cx: &mut App) -> Option<(SharedString, bool)> {
    let kept = &linker(cx).read(cx).kept;
    let grown = kept.iter().filter(|(job, _)| job.listed.is_none() && source.starts_with(job.source.as_ref()));
    grown.max_by_key(|(job, _)| job.source.len()).map(|(job, out)| (job.source.clone(), out.is_some()))
}

/// Drops every text held here: the vault is locked.
pub fn forget_linked(cx: &mut App) {
    linker(cx).update(cx, |linker, _| {
        linker.kept.clear();
        linker.waiting.clear();
        linker.locks += 1;
    });
}

/// How many locks dropped the texts, for the frame's own test.
pub fn linked_locks(cx: &mut App) -> u64 {
    linker(cx).read(cx).locks
}

/// The text of one row with its listed files made links, as far as it is known. A row that asked while it was drawn is
/// drawn again when an answer is there: it used the linker, which then tells its view.
#[derive(Default)]
pub(crate) struct Linked {
    of: Option<(SharedString, Arc<TranscriptRowSpec>)>,
    pub(crate) text: SharedString,
    waiting: bool,
    /// What it waits for, so that a draw while waiting copies nothing.
    asked: Option<Arc<Job>>,
    /// The last text that was read with links, for one that has grown from it.
    done: Option<(Arc<Job>, SharedString)>,
}

impl Linked {
    pub(crate) fn refresh(&mut self, row: &ElementId, source: &SharedString, spec: &Arc<TranscriptRowSpec>, cx: &mut Context<Self>) {
        let same = self.of.as_ref().is_some_and(|(held, of)| held == source && Arc::ptr_eq(of, spec));
        if same && !self.waiting {
            return;
        }
        self.of = Some((source.clone(), spec.clone()));
        let asked = self.asked.take().filter(|_| same);
        let job = asked.or_else(|| {
            let listed = file_refs::listed(spec).filter(|_| source.len() <= LONGEST)?;
            Some(Arc::new(Job { source: source.clone(), listed: Some(listed.to_vec()) }))
        });
        let Some(job) = job else {
            (self.text, self.waiting) = (source.clone(), false);
            return;
        };
        let holder = cx.weak_entity().into();
        let found = linker(cx).update(cx, |linker, cx| linker.ask(row, holder, job.clone(), cx));
        self.waiting = found.is_none();
        match found {
            Some(Some(out)) => {
                self.text = out.clone();
                self.done = Some((job, out));
            }
            Some(None) => self.text = source.clone(),
            None => {
                if !same {
                    self.text = self.grown(&job);
                }
                self.asked = Some(job);
            }
        }
    }

    /// While a grown text is being read, the part read before keeps its links: what was added is put behind it, so no
    /// link goes and comes as the text grows. A link's number is its place in the host's list, which must still hold.
    fn grown(&self, job: &Job) -> SharedString {
        let still = |done: &Job| job.listed.as_deref().zip(done.listed.as_deref()).is_some_and(|(now, then)| now.starts_with(then));
        let kept = self.done.as_ref().filter(|(done, _)| still(done));
        let added = kept.and_then(|(done, out)| Some((done, job.source.strip_prefix(done.source.as_ref())?, out)));
        let Some((done, added, out)) = added else { return job.source.clone() };
        let block = last_block(&done.source);
        // What is added can take a link of the last block into a code span, which would show its address. A blank
        // line stops that, and the links leave the lines alone, so both texts are cut at the same one.
        match done.source.get(block..).is_some_and(|open| may_take_in(open, added)) {
            true => format!("{}{}", out.get(..last_block(out)).unwrap_or_default(), job.source.get(block..).unwrap_or_default()).into(),
            false => format!("{out}{added}").into(),
        }
    }
}

/// Where the last block of `text` starts: after its last blank line.
fn last_block(text: &str) -> usize {
    let mut end = 0;
    let lines = text.split_inclusive('\n').map(|line| {
        end += line.len();
        (end, line)
    });
    lines.filter(|(_, line)| line.ends_with('\n') && line.trim().is_empty()).last().map_or(0, |(end, _)| end)
}

/// Whether `added` could change how `block`, before it, is read: something in it is not closed. It errs on the side of
/// yes, and each line and table cell must close by itself.
fn may_take_in(block: &str, added: &str) -> bool {
    (block.ends_with('`') && added.starts_with('`')) || block.split(['\n', '|']).any(unclosed)
}

/// A backtick run with no run of its length after it, an escaped backtick, or what may open a tag outside a span.
fn unclosed(line: &str) -> bool {
    let start = line.trim_start();
    // A fence is a block's border, not the start of a span.
    if start.starts_with("```") && !start.trim_start_matches('`').contains('`') {
        return false;
    }
    let bytes = line.as_bytes();
    let (mut open, mut at) = (None, 0);
    while let Some(&byte) = bytes.get(at) {
        let next = bytes.get(at + 1).copied();
        match byte {
            b'\\' if next == Some(b'`') => return true,
            b'<' if open.is_none() && next.is_some_and(|c| c.is_ascii_alphabetic() || c == b'/' || c == b'!') => return true,
            b'`' => {
                let run = bytes.iter().skip(at).take_while(|c| **c == b'`').count();
                open = match open {
                    None => Some(run),
                    Some(opened) if opened == run => None,
                    held => held,
                };
                at += run;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    open.is_some()
}

#[cfg(test)]
#[path = "linking_tests.rs"]
pub(crate) mod tests;
