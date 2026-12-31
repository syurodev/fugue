use super::*;

#[test]
fn a_followed_reply_of_rows_of_one_height_is_not_taken_for_a_page_put_in_front() {
    let top = |item_ix| ListOffset { item_ix, offset_in_item: screen_px(5.0) };
    let press = Press { ix: 3, share: 0.5, top: top(2), at_end: true, below: None };
    let mut seen = Seen { count: 6, press: Some(press), ..Seen::default() };
    seen.follow_front(top(3), 7, true);
    assert_eq!(seen.press.map(|p| p.ix), Some(3));
    seen.follow_front(top(3), 7, false);
    assert_eq!(seen.press.map(|p| p.ix), Some(4));
}
