//! The small shapes the frames are mapped into.

use fugue_transcript::{Content, Item, NoticeContent};
use fugue_vendor_contract::{Observation, Update};

pub(super) fn notice_text(text: impl Into<String>) -> Content {
    Content::Notice(NoticeContent { text: text.into(), ..NoticeContent::default() })
}

pub(super) fn records(records: Vec<Item>) -> Observation {
    Observation { records, ..Observation::default() }
}

pub(super) fn updates(updates: Vec<Update>) -> Observation {
    Observation { updates, ..Observation::default() }
}
