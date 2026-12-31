//! What a session says of a file name one of its messages shows (FUG-710): the folders that message names and the
//! files the session worked on. Nothing of it leaves while the vault is locked.

use fugue_platform::errcode::{Code, Error};
use fugue_transcript::{folders_named, tool_file, Content, Kind};
use fugue_vendorstore::{refusal_of, Refusal, StoredItem};
use fugue_workspace::files::{ends_with_parts, NAMED_FOLDERS, NAMED_TOUCHED};
use tokio::time::Instant;

use super::content;
use super::read::hides_text;
use super::{session_error, Transcripts};

/// The items one read scans, and how far back the scan goes.
const PAGE: usize = 500;
const PAGES: usize = 8;

/// What the search for a named file starts from.
#[derive(Default)]
pub(crate) struct Names {
    pub(crate) workspace_id: String,
    pub(crate) folders: Vec<String>,
    /// Newest first.
    pub(crate) touched: Vec<String>,
}

/// The files an item says it worked on.
fn worked_on(content: Content) -> Vec<String> {
    match content {
        Content::FileChange(change) => vec![change.path, change.old_path],
        Content::ToolCall(call) => vec![tool_file(&call.input)],
        // What the turn's own snapshots saw change, a shell's writes among them.
        Content::TurnDiff(diff) => diff.files.into_iter().map(|file| file.path).collect(),
        _ => Vec::new(),
    }
}

impl Transcripts {
    /// `None` while the vault is locked. `name` picks the files that end with it; the scan stops at `until`.
    pub(crate) async fn names(&self, session: &str, item: &str, name: &str, until: Instant) -> Result<Option<Names>, Error> {
        let row = self.store.snapshot(session).await.map_err(session_error)?;
        let mut names = Names { workspace_id: row.workspace_id, ..Names::default() };
        let Some(epoch) = self.read_epoch().await? else { return Ok(None) };
        // A row of a subagent's own view is no item of the session: it names no folders, the other steps still do.
        let stored = match self.store.stored_item(session, item).await {
            Ok(stored) => Some(stored),
            Err(error) if refusal_of(&error) == Some(Refusal::ItemNotFound) => None,
            Err(error) => return Err(error),
        };
        if let Some(stored) = stored {
            let kind = Kind::parse(&stored.kind);
            if matches!(kind, Kind::UserMessage | Kind::AssistantMessage) {
                if let Some(content) = self.opened(session, &stored).await? {
                    let view = content::item_view(content, kind, self.mask.as_ref());
                    names.folders = folders_named(&view.text, kind == Kind::UserMessage, NAMED_FOLDERS);
                }
            }
        }
        let name = name.trim_start_matches("./");
        let mut before = 0;
        for _ in 0..PAGES {
            if names.touched.len() >= NAMED_TOUCHED || Instant::now() >= until {
                break;
            }
            let items = self.store.transcript(session, before, PAGE).await.map_err(session_error)?;
            let Some(oldest) = items.first() else { break };
            before = oldest.sequence;
            let worked: Vec<&StoredItem> = items
                .iter()
                .rev()
                .filter(|item| matches!(Kind::parse(&item.kind), Kind::ToolCall | Kind::FileChange | Kind::TurnDiff))
                .filter(|item| !item.payload_id.is_empty() && !hides_text(item))
                .collect();
            let mut rest = worked.as_slice();
            while !rest.is_empty() && names.touched.len() < NAMED_TOUCHED && Instant::now() < until {
                let ids = rest.iter().map(|item| item.payload_id.clone()).collect();
                let opened = self.store.open_payloads(session, ids).await?;
                if opened.is_empty() {
                    return Err(Error::new(Code::Internal, "the transcript payloads were not read"));
                }
                let (now, later) = rest.split_at(opened.len());
                for (item, plain) in now.iter().zip(opened) {
                    // One that cannot be read is left out.
                    let Ok(plain) = plain else { continue };
                    let Ok(Some(content)) = content::decode(Kind::parse(&item.kind), plain.reveal()) else { continue };
                    for path in worked_on(content) {
                        if ends_with_parts(&path, name) && !names.touched.contains(&path) {
                            names.touched.push(path);
                        }
                    }
                }
                rest = later;
            }
        }
        Ok(self.still(&epoch).then_some(names))
    }
}
