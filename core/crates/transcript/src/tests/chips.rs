//! What a row says of a message whose session ended before the vendor finished it.

use crate::item::{Kind, MESSAGE_CUT_OFF};
use crate::row::{project, ProjectOptions, RowItem};

/// The chips of the row of a message of `kind` with `status`, locked or not.
fn chips(kind: Kind, status: &str, locked: bool) -> Vec<(String, String, String)> {
    let mut item = RowItem { id: "m".into(), turn_id: "t1".into(), kind, locked, ..RowItem::default() };
    item.meta.status = status.into();
    item.view.text = "half an ans".into();
    let projection = project(&[item], &ProjectOptions::default());
    let chips = projection.specs["m"].chips.iter();
    chips.map(|chip| (chip.kind.to_owned(), chip.label.clone(), chip.tooltip.clone())).collect()
}

#[test]
fn an_answer_that_was_cut_off_says_so_also_while_the_vault_is_locked() {
    let cut_off = ("cut_off".to_owned(), "Cut off".to_owned(), "The session ended before this was finished.".to_owned());
    for kind in [Kind::AssistantMessage, Kind::Reasoning] {
        for locked in [false, true] {
            assert_eq!(chips(kind, MESSAGE_CUT_OFF, locked), std::slice::from_ref(&cut_off));
        }
        assert_eq!(chips(kind, "", false), []);
    }
}
