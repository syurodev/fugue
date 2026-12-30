//! What the shared Markdown view (`fugue-docview`) asks of a transcript: where "Copied" is kept, and how the
//! images of a message are loaded.

use std::sync::Arc;

use fugue_docview::{CodeCopy, HoldFn, ImageContext};
use fugue_store::{ImageState, Transcript};
use gpui::{App, SharedString, WeakEntity};

use crate::trow::RowList;

/// The copy state of the code blocks of one message.
pub(crate) fn code_copy(transcript: &WeakEntity<Transcript>, hold: HoldFn, owner: SharedString, copied_label: SharedString) -> CodeCopy {
    let (read, write) = (transcript.clone(), transcript.clone());
    CodeCopy {
        copied: Arc::new(move |key, cx: &App| read.upgrade().is_some_and(|transcript| transcript.read(cx).is_copied(key))),
        copy: Arc::new(move |key, code, cx: &mut App| {
            write.update(cx, |t, cx| t.copy_text(key, code, cx)).ok();
        }),
        group: crate::trow_actions::group_name(&owner),
        hold,
        owner,
        copied_label,
    }
}

/// The images of the message `item`, loaded through the list it is in.
pub(crate) fn images(item: String, list: RowList, local: Vec<(String, ImageState)>, remote: Vec<(String, ImageState)>) -> ImageContext {
    let (for_local, local_item) = (list.clone(), item.clone());
    ImageContext {
        load_local: Arc::new(move |paths, cx: &mut App| for_local.request_local_images(&local_item, paths, cx)),
        load_remote: Arc::new(move |src, cx: &mut App| list.request_remote_image(&item, src, cx)),
        local,
        remote,
    }
}
