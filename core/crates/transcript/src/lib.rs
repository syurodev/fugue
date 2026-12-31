//! Purpose: the transcript projection: stored items read as rows, grouped work, opened details,
//! subagent runs and the wording around them. Pure code: no database, no process, no network. Every
//! text it takes is untrusted vendor output, so it is displayed and never acted on, and no type here
//! puts it in `Debug` output.
//! Owner: transcript (FUG-619).
//! Callers: the session host, once ported.

mod text;

mod annotate;
mod delta;
mod detail;
mod fileref;
mod item;
mod json;
mod row;
mod subagent;
#[cfg(test)]
mod tests;
mod time;
mod view;

pub use annotate::{
    annotate_text, folders_named, FileRefAnnotation, ImageAnnotation, LinkAnnotation, TextAnnotations, FILE_REF_CODE, FILE_REF_LINK,
    FILE_REF_MENTION,
};
pub use delta::{Delta, DeltaCoalescer, DeltaSink};
pub use detail::*;
pub use fileref::{find_mentions, parse_file_ref, parse_link_file, split_link, FileRef, Mention};
pub use item::*;
pub use row::*;
pub use subagent::*;
pub use time::{parse_row_time, Zone};
pub use view::{build_view, fit_storage, FileSummary, Redactor, View, ViewKind};
