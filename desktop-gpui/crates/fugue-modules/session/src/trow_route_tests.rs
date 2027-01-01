//! The actions of a row in a subagent's transcript act on that list (FUG-654).

use fugue_store::{
    RowsRead, SubagentRowsPage, SubagentsStore, Transcript, TranscriptMessageText, TranscriptRowItem, TranscriptRowRecord,
    TranscriptRowSpec,
};
use gpui::prelude::*;
use gpui::{App, TestAppContext};

use crate::trow::Ctx;

type Act = Box<dyn Fn(&mut App)>;

fn page() -> SubagentRowsPage {
    let row = |id: &str, kind: &str| TranscriptRowRecord { key: id.into(), item_id: id.into(), r#type: kind.into(), ..Default::default() };
    let item = |id: &str, message: Option<TranscriptMessageText>| TranscriptRowItem {
        item_id: id.into(),
        sequence: 1,
        revision: 1,
        spec: Some(TranscriptRowSpec { opens: true, ..Default::default() }),
        message,
    };
    let message = TranscriptMessageText { text: "the answer".into(), copy_label: "Copy".into(), ..Default::default() };
    SubagentRowsPage {
        rows: vec![row("m1", "assistant"), row("t1", "tool")],
        items: vec![item("m1", Some(message)), item("t1", None)],
        ..Default::default()
    }
}

#[gpui::test]
fn a_runs_rows_ask_the_runs_store(cx: &mut TestAppContext) {
    let transcript = cx.new(|cx| Transcript::demo_host_rows("s1", cx));
    let store = cx.new(|cx| SubagentsStore::demo("s1".into(), cx));
    store.update(cx, |store, cx| {
        store.seed_detail("demo-sub-1", page(), cx);
        store.set_image_scope("w".into(), "main".into(), cx);
    });
    let (session, run) = (transcript.downgrade(), store.downgrade());
    let actions: Vec<Act> = cx.update(|cx| {
        let state = store.read(cx).state().detail_rows();
        let ctx = Ctx {
            state,
            this: &session,
            ix: 0,
            model: transcript.read(cx),
            open_inbox: std::rc::Rc::new(|_, _| {}),
            open_run: None,
            open_file: std::sync::Arc::new(|_, _| {}),
            run: Some(&run),
            hold: std::sync::Arc::new(|_| {}),
            shimmer: &Default::default(),
            still: false,
        };
        let (local, remote) = (ctx.list(), ctx.list());
        let boxed: [Act; 6] = [
            Box::new(ctx.show_more("m1")),
            Box::new(ctx.request_full("t1")),
            Box::new(move |cx: &mut App| local.request_local_images("m1", vec!["a.png".into()], cx)),
            Box::new(move |cx: &mut App| remote.request_remote_image("m1", "https://example.com/a.png", cx)),
            Box::new(ctx.copy("m1")),
            Box::new(ctx.toggle_detail_wrap("t1")),
        ];
        boxed.into()
    });
    cx.update(|cx| actions.iter().for_each(|act| act(cx)));

    let awaited = store.read_with(cx, |store, _| store.state().awaited().to_vec());
    let local = RowsRead::LocalImage { workspace_id: "w".into(), root_name: "main".into(), path: "a.png".into() };
    let wanted = [
        RowsRead::Item { item_id: "m1".into() },
        RowsRead::Detail { item_id: "t1".into(), full: true },
        local,
        RowsRead::RemoteImage { src: "https://example.com/a.png".into() },
    ];
    for read in wanted {
        assert!(awaited.contains(&read), "{read:?} not in {awaited:?}");
    }
    assert!(store.read_with(cx, |store, _| store.state().detail_rows().detail_cache().is_wrapped("t1")));
    // The session's transcript has no `m1`: it shows "Copied" only for a text taken from the run's rows.
    assert!(transcript.read_with(cx, |t, _| t.is_copied("m1")));
}
