//! When to ask the CLI for a session title. Pure: the session sends the request and reports the
//! answer back with the epoch it was asked in.

use fugue_transcript::{Content, Metadata};
use fugue_vendor_contract::{sanitize_title, Observation};

/// The trailing window of session text a title is generated from.
const MAX_CONTEXT_BYTES: usize = 1000;
/// Below this the CLI answers null without calling its model.
const MIN_CONTEXT_CHARS: usize = 10;

/// One title to ask for. The text is the user's and the model's: it has no `Debug`.
#[allow(missing_docs)]
pub struct TitleRequest {
    pub description: String,
    pub epoch: u64,
}

/// One session's title state.
#[derive(Default)]
pub struct Titler {
    settled: bool,
    asked_at_prompt: bool,
    context: String,
    epoch: u64,
}

impl Titler {
    /// `has_title` says the host keeps a title of a resumed session: the CLI is never asked.
    pub fn new(has_title: bool) -> Self {
        Self { settled: has_title, ..Self::default() }
    }

    fn append(&mut self, text: &str) {
        self.context.push_str(text);
        if self.context.len() > MAX_CONTEXT_BYTES {
            let cut = self.context.ceil_char_boundary(self.context.len() - MAX_CONTEXT_BYTES);
            self.context.drain(..cut);
        }
    }

    fn ask(&mut self, description: &str) -> Option<TitleRequest> {
        (description.chars().count() >= MIN_CONTEXT_CHARS).then(|| {
            self.settled = true;
            TitleRequest { description: description.to_owned(), epoch: self.epoch }
        })
    }

    /// Records a prompt and asks at once when it is long enough.
    pub fn prompt_sent(&mut self, text: &str) -> Option<TitleRequest> {
        self.asked_at_prompt = false;
        if self.settled {
            return None;
        }
        self.append("\n");
        self.append(text);
        self.append("\n");
        let request = self.ask(text.trim());
        self.asked_at_prompt = request.is_some();
        request
    }

    /// Feeds one observation: the assistant's text, a conversation reset, an announced title and
    /// the turn end.
    pub fn observe(&mut self, observation: &Observation) -> Option<TitleRequest> {
        if !observation.title.is_empty() {
            self.settled = true;
            self.context.clear();
        }
        for record in &observation.records {
            match (&record.content, &record.metadata) {
                (Some(Content::AssistantMessage(content)), _) if !self.settled => self.append(&content.text),
                (_, Some(Metadata::Notice(meta))) if meta.code == "conversation_reset" => {
                    *self = Self { epoch: self.epoch + 1, ..Self::default() };
                }
                _ => {}
            }
        }
        if observation.turn_end.is_none() || self.settled || self.asked_at_prompt {
            return None;
        }
        let context = self.context.trim().to_owned();
        self.ask(&context)
    }

    /// The answer to a request: the title to publish, or `None`. No title releases the latch so
    /// that a later prompt asks again; an answer from before a reset is dropped.
    pub fn answered(&mut self, epoch: u64, title: Option<&str>) -> Option<String> {
        if self.epoch != epoch {
            return None;
        }
        let title = title.map(sanitize_title).filter(|t| !t.is_empty());
        if title.is_none() {
            self.settled = false;
        } else {
            self.context.clear();
        }
        title
    }
}
