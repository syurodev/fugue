//! What a session says of a file name one of its messages shows (FUG-710): the folders that message names and the
//! files the session worked on. Nothing of it leaves while the vault is locked.

use fugue_platform::errcode::{Code, Error};
use fugue_transcript::{folders_named, tool_file, Content, Kind};
use fugue_vault::Snapshot;
use fugue_vendorstore::{refusal_of, Refusal, StoredItem};
use fugue_workspace::files::{ends_with_parts, NAMED_FOLDERS, NAMED_TOUCHED};
use tokio::time::Instant;

use super::content;
use super::{session_error, Transcripts};

/// The items one read scans, and how far back the scan goes.
const PAGE: usize = 500;
const PAGES: usize = 8;

/// How much of the session a scan for touched files saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scan {
    Whole,
    /// Items are left unread: older than the scan goes back to, or with a content that cannot be read.
    Older,
    /// Its time ran out.
    Late,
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
    /// The session's workspace and the unlock it is read in; `None` while the vault is locked.
    pub(crate) async fn named_begin(&self, session: &str) -> Result<Option<(String, Snapshot)>, Error> {
        let row = self.store.snapshot(session).await.map_err(session_error)?;
        Ok(self.read_epoch().await?.map(|epoch| (row.workspace_id, epoch)))
    }

    /// Whether the vault is still in the unlock `epoch`.
    pub(crate) fn named_still(&self, epoch: &Snapshot) -> bool {
        self.still(epoch)
    }

    /// The folders the reply `item` names. A tool's or a thought's text names none, nor does a row the store does
    /// not hold.
    pub(crate) async fn named_folders(&self, session: &str, item: &str) -> Result<Vec<String>, Error> {
        let stored = match self.store.stored_item(session, item).await {
            Ok(stored) => stored,
            Err(error) if refusal_of(&error) == Some(Refusal::ItemNotFound) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let kind = Kind::parse(&stored.kind);
        if kind != Kind::AssistantMessage {
            return Ok(Vec::new());
        }
        let Some(content) = self.opened(session, &stored).await? else { return Ok(Vec::new()) };
        Ok(folders_named(&content::item_view(content, kind, self.mask.as_ref()).text, NAMED_FOLDERS))
    }

    /// The paths the session worked on that end with `name`, newest first, and how much was scanned.
    pub(crate) async fn named_touched(&self, session: &str, name: &str, until: Instant) -> Result<(Vec<String>, Scan), Error> {
        self.named_scan(session, name, until, (PAGES, PAGE)).await
    }

    /// `named_touched` over at most `pages` reads of `page` items.
    pub(crate) async fn named_scan(
        &self,
        session: &str,
        name: &str,
        until: Instant,
        (pages, page): (usize, usize),
    ) -> Result<(Vec<String>, Scan), Error> {
        let name = name.trim_start_matches("./");
        let mut touched = Vec::new();
        let mut before = 0;
        let mut unread = false;
        let scanned = |unread: bool| if unread { Scan::Older } else { Scan::Whole };
        for _ in 0..pages {
            if Instant::now() >= until {
                return Ok((touched, Scan::Late));
            }
            let items = self.store.transcript(session, before, page).await.map_err(session_error)?;
            let Some(oldest) = items.first() else { return Ok((touched, scanned(unread))) };
            before = oldest.sequence;
            let worked: Vec<&StoredItem> = items
                .iter()
                .rev()
                .filter(|item| matches!(Kind::parse(&item.kind), Kind::ToolCall | Kind::FileChange | Kind::TurnDiff))
                .filter(|item| !item.payload_id.is_empty())
                .collect();
            let mut rest = worked.as_slice();
            while !rest.is_empty() {
                if Instant::now() >= until {
                    return Ok((touched, Scan::Late));
                }
                let ids = rest.iter().map(|item| item.payload_id.clone()).collect();
                let opened = self.store.open_payloads(session, ids).await?;
                if opened.is_empty() {
                    return Err(Error::new(Code::Internal, "the transcript payloads were not read"));
                }
                let (now, later) = rest.split_at(opened.len());
                for (item, plain) in now.iter().zip(opened) {
                    // One that cannot be read is left out, and the scan says it did not see all.
                    let decoded = plain.ok().map(|plain| content::decode(Kind::parse(&item.kind), plain.reveal()));
                    let Some(Ok(content)) = decoded else {
                        unread = true;
                        continue;
                    };
                    let Some(content) = content else { continue };
                    for path in worked_on(content) {
                        if ends_with_parts(&path, name) && !touched.contains(&path) {
                            touched.push(path);
                        }
                    }
                }
                if touched.len() >= NAMED_TOUCHED {
                    return Ok((touched, Scan::Older));
                }
                rest = later;
            }
        }
        let left = self.store.transcript(session, before, 1).await.map_err(session_error)?;
        Ok((touched, scanned(unread || !left.is_empty())))
    }
}
