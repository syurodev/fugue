//! How the scroller follows the rows of a live session.

use gpui::{AppContext as _, TestAppContext};

use super::*;
use crate::hold::scroll_to;
use crate::row_motion::Top;
use crate::rows_model::Splice;

#[gpui::test]
fn a_reader_inside_a_row_stays_there_when_it_changes(cx: &mut TestAppContext) {
    let transcript = cx.new(|cx| Transcript::demo_host_rows("s", cx));
    transcript.update(cx, |t, cx| {
        let len = t.rows().unwrap().rows().len();
        let reading = Top { item_ix: 1, offset: 40.0 };
        let mut changed = |kept| {
            scroll_to(reading, &t.scroller, cx);
            let splice = Some(Splice { at: 1, removed: 1, inserted: 1, kept });
            t.follow(Change { splice, ..Change::default() }, len, true, cx);
            view_of(t.scroller.read(cx)).top
        };
        assert_eq!(changed(1), reading);
        assert_eq!(changed(0), Top { item_ix: 1, offset: 0.0 }, "another row stands there now");
    });
}

#[gpui::test]
fn rows_gone_from_the_front_leave_the_view_on_its_row(cx: &mut TestAppContext) {
    let transcript = cx.new(|cx| Transcript::demo_host_rows("s", cx));
    transcript.update(cx, |t, cx| {
        let len = t.rows().unwrap().rows().len();
        scroll_to(Top { item_ix: 3, offset: 10.0 }, &t.scroller, cx);
        t.follow(Change { dropped: 2, ..Change::default() }, len - 2, true, cx);
        let view = view_of(t.scroller.read(cx));
        assert_eq!((view.top, view.following_tail), (Top { item_ix: 1, offset: 10.0 }, false));
        assert_eq!(t.scroller.read(cx).item_count(), len - 2);
    });
}

#[gpui::test]
fn a_first_read_is_made_again_after_the_pause_and_not_after_a_lock(cx: &mut TestAppContext) {
    let transcript = cx.new(|cx| Transcript::demo_host_rows("s", cx));
    let fail = |t: &mut Transcript, cx: &mut Context<Transcript>| {
        let tag = t.rows().unwrap().inflight_tag().expect("a rows read on its way");
        let result = Err(fugue_hostlink::RpcFailure { code: "unavailable".into() });
        t.apply_rows(RowsUpdate::Window { session_id: "t".into(), tag, result }, cx);
    };
    let on_its_way = |cx: &mut TestAppContext| transcript.read_with(cx, |t, _| t.rows().unwrap().inflight_tag().is_some());
    transcript.update(cx, |t, cx| {
        t.select(Some("t".into()), cx);
        fail(t, cx);
    });
    assert!(!on_its_way(cx));
    cx.executor().advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    assert!(on_its_way(cx), "the pause ended");
    transcript.update(cx, |t, cx| {
        fail(t, cx);
        t.set_vault_locked(true, cx);
    });
    cx.executor().advance_clock(std::time::Duration::from_secs(60));
    cx.run_until_parked();
    assert!(!on_its_way(cx), "a lock ends the pause");
}
