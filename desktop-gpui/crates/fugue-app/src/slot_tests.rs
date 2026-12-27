//! Which slots have a narrow header.

use super::*;

#[test]
fn a_slot_is_narrow_up_to_the_width_where_every_button_leaves_the_title_no_room() {
    let edge = f32::from(px(NARROW_W));
    assert!(is_narrow(edge - 100.0));
    assert!(is_narrow(edge), "two columns beside the sidebar at the smallest window are this wide");
    assert!(!is_narrow(edge + 1.0));
    assert!(!is_narrow(0.0), "a slot with no width");
}
