//! A pane that is let go takes its opened picture with it (FUG-683): what a viewer still holding the transcript sees.

use fugue_hostlink::{Command, LinkState, RowsCommand, Update};
use gpui::TestAppContext;

use super::{apply, linked, show};

#[gpui::test]
fn a_pane_let_go_closes_the_picture_opened_on_it(cx: &mut TestAppContext) {
    let l = linked(cx);
    show(&l, &["s1"], cx);
    let transcript = cx.update(|cx| l.store.read(cx).pane("s1").map(|pane| pane.transcript.clone())).unwrap();
    cx.update(|cx| transcript.update(cx, |t, cx| t.open_attachment(1, "m", 0, cx)));
    assert!(cx.update(|cx| transcript.read(cx).viewed_attachment("m", 0).is_some()));
    // Shown beside another, its pane stays, and so does the picture.
    show(&l, &["s1", "s2"], cx);
    assert!(cx.update(|cx| transcript.read(cx).viewed_attachment("m", 0).is_some()));
    show(&l, &["s2"], cx);
    assert!(cx.update(|cx| transcript.read(cx).viewed_attachment("m", 0).is_none()));
}

#[gpui::test]
fn a_link_that_came_back_reads_the_opened_picture_again(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    let up = LinkState::Connected { host_version: "test".into() };
    apply(&l, Update::Link(up.clone()), cx);
    show(&l, &["s1"], cx);
    let transcript = cx.update(|cx| l.store.read(cx).pane("s1").map(|pane| pane.transcript.clone())).unwrap();
    cx.update(|cx| transcript.update(cx, |t, cx| t.open_attachment(1, "m", 0, cx)));
    apply(&l, Update::Link(LinkState::Disconnected), cx);
    while l.sent.try_recv().is_ok() {}
    apply(&l, Update::Link(up), cx);
    let again = std::iter::from_fn(|| l.sent.try_recv().ok())
        .filter(|c| matches!(c, Command::Rows(RowsCommand::Attachment { item_id, index: 0, .. }) if item_id == "m"))
        .count();
    assert_eq!(again, 1);
}
