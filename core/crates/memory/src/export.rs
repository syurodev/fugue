//! The `fugue-memory/1` file of a workspace: every entry, valid or not, without history.

use std::collections::BTreeSet;

use fugue_platform::errcode::{Code, Error};

use crate::error::{too_large, Failure};
use crate::ports::SecretScanner;
use crate::read::{rows, ListFilter};
use crate::sql::EntryRow;
use crate::store::{blocking, require, Memory};
use crate::time::Time;
use crate::yaml::emit::{mapping, Value};

/// The largest file an export writes and an import reads.
pub const EXPORT_MAX_BYTES: usize = 32 * 1024 * 1024;

/// How many entries a refused export names, and how much of each name.
const NAMED_ENTRIES: usize = 20;
const NAMED_CHARS: usize = 128;

pub(crate) const FORMAT: &str = "fugue-memory/1";
pub(crate) const OPEN_MARKER: &str = "<!-- fugue:entry -->";
pub(crate) const CLOSE_MARKER: &str = "<!-- /fugue:entry -->";

impl Memory {
    /// The file of the workspace. It is refused while any entry holds a secret.
    pub async fn export(&self, workspace_id: &str) -> Result<Vec<u8>, Failure> {
        require(&[workspace_id], "workspace_id is required")?;
        let filter = ListFilter { workspace_id: workspace_id.to_owned(), ..ListFilter::default() };
        let (name, mut entries) = self
            .db(move |memory, conn| {
                let files = memory.parts.workspaces.open(conn, &filter.workspace_id)?;
                Ok((files.name().to_owned(), rows(conn, &filter)?))
            })
            .await?;
        let (scanner, now) = (self.parts.scanner.clone(), self.now());
        blocking(move || {
            entries.sort_by(|a, b| a.id.cmp(&b.id));
            // The name is written into the file too; the Go host does not look at it.
            if let Some(kind) = scanner.kinds(&name).first() {
                let message = format!("cannot export workspace memory: the workspace name contains a detected secret ({kind})");
                return Err(Error::new(Code::MemoryContainsSecret, message).into());
            }
            refuse_secrets(&*scanner, &entries)?;
            encode(&name, now, &entries)
        })
        .await?
    }
}

/// Names the entries with a secret by id and kinds, and by label when the label is clean: the
/// first 20, each name cut at 128 characters, and how many more there are. The Go host does not
/// look at the id, the successor and the anchors, and does not bound the message (docs/adr/0016).
fn refuse_secrets(scanner: &dyn SecretScanner, entries: &[EntryRow]) -> Result<(), Failure> {
    let (mut hits, mut more) = (Vec::new(), 0_usize);
    for entry in entries {
        let in_label = scanner.kinds(&entry.label);
        let anchors = entry.anchors.iter().flat_map(|a| [&a.root_name, &a.rel_path, &a.content_hash]);
        let fields = [&entry.id, &entry.summary, &entry.body, &entry.invalid_reason, &entry.superseded_by];
        let mut kinds: BTreeSet<String> = fields
            .into_iter()
            .chain(&entry.keywords)
            .chain(anchors)
            .filter(|field| !field.is_empty())
            .flat_map(|field| scanner.kinds(field))
            .collect();
        let clean_label = in_label.is_empty();
        kinds.extend(in_label);
        if kinds.is_empty() {
            continue;
        }
        if hits.len() == NAMED_ENTRIES {
            more += 1;
            continue;
        }
        // Scanned whole above, so a cut name holds no part of a secret.
        let cut = |name: &str| name.chars().take(NAMED_CHARS).collect::<String>();
        let id = if scanner.kinds(&entry.id).is_empty() { cut(&entry.id) } else { "(id withheld)".to_owned() };
        let kinds = kinds.into_iter().collect::<Vec<_>>().join(", ");
        hits.push(if clean_label { format!("{id} ({}: {kinds})", cut(&entry.label)) } else { format!("{id} ({kinds})") });
    }
    if hits.is_empty() {
        return Ok(());
    }
    let mut names = hits.join("; ");
    if more > 0 {
        names.push_str(&format!("; and {more} more"));
    }
    let message = format!("cannot export workspace memory containing detected secrets in entries: {names}");
    Err(Error::new(Code::MemoryContainsSecret, message).into())
}

/// The bytes of the file. Each body follows its metadata, which holds its length, so a body may
/// hold anything, the markers included.
pub(crate) fn encode(workspace: &str, now: Time, entries: &[EntryRow]) -> Result<Vec<u8>, Failure> {
    let now = now.rfc3339();
    let head = mapping(&[("format", Value::Text(FORMAT)), ("workspace", Value::Text(workspace)), ("exported_at", Value::Text(&now))]);
    let mut out = format!("---\n{head}---\n");
    for entry in entries {
        let updated = Time::from_millis(entry.updated_at).rfc3339();
        let meta = mapping(&[
            ("id", Value::Text(&entry.id)),
            ("kind", Value::Text(entry.kind.as_str())),
            ("label", Value::Text(&entry.label)),
            ("summary", Value::Text(&entry.summary)),
            ("keywords", Value::Texts(&entry.keywords)),
            ("anchors", Value::Anchors(&entry.anchors)),
            ("author", Value::Text(entry.author.as_str())),
            ("verified", Value::Flag(entry.verified)),
            ("validity", Value::Text(entry.validity.as_str())),
            ("invalid_reason", Value::Text(&entry.invalid_reason)),
            ("superseded_by", Value::Text(&entry.superseded_by)),
            ("updated_at", Value::Text(&updated)),
            ("revision", Value::Number(entry.revision)),
            ("body_bytes", Value::Number(entry.body.len() as u64)),
        ]);
        let heading = entry.label.replace(['\r', '\n'], " ");
        for part in ["\n", OPEN_MARKER, "\n## ", &heading, "\n\n```yaml\n", &meta, "```\n", &entry.body, "\n", CLOSE_MARKER, "\n"] {
            out.push_str(part);
        }
        if out.len() > EXPORT_MAX_BYTES {
            return Err(too_large("exported memory file exceeds 32 MiB limit"));
        }
    }
    Ok(out.into_bytes())
}
