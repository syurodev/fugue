//! A pane that is let go takes its opened picture with it (FUG-683): what a viewer still holding the transcript sees.

use gpui::TestAppContext;

use super::{linked, show};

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
