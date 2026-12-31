use std::cell::RefCell;
use std::rc::Rc;

use gpui::{div, Context, Render, TestAppContext};

use super::*;
use crate::pieces::read_pieces;

/// Set for the child process of the test below: which document it draws.
const CHILD: &str = "FUGUE_DRAW_DOCUMENT";

/// Documents that are not crowded in any block, and are once the view cuts them into parts.
fn crowded_alone(which: &str) -> String {
    match which {
        "image" => format!("![x](y) {}\n", "<div>".repeat(10_000)),
        _ => format!("> [!NOTE]\n{}", "> <span>\n".repeat(3000)),
    }
}

struct Host {
    texts: [String; 2],
    states: Rc<RefCell<Vec<Entity<TextViewState>>>>,
    renders: usize,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let states: Vec<_> =
            self.texts.iter().enumerate().map(|(part, text)| part_state("answer".into(), part, false, text, window, cx)).collect();
        let views = states.iter().map(TextView::new);
        let column = div().children(views);
        *self.states.borrow_mut() = states;
        column
    }
}

fn long(word: &str, bytes: usize) -> String {
    format!("{word}\n\n").repeat(bytes / (word.len() + 2) + 1)
}

fn shown(state: &Entity<TextViewState>, cx: &App) -> String {
    state.read(cx).rendered_text().as_str().to_owned()
}

#[gpui::test]
fn two_long_parts_of_one_text_each_show_their_own_and_rest(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    let states: Rc<RefCell<Vec<Entity<TextViewState>>>> = Rc::default();
    let held = states.clone();
    let texts = [long("first", 3 * 1024), long("second", 6 * 1024)];
    let (host, cx) = cx.add_window_view(|_, _| Host { texts, states: held, renders: 0 });
    cx.run_until_parked();
    let held = states.borrow().clone();
    cx.update(|_, cx| {
        assert!(shown(&held[0], cx).starts_with("first") && shown(&held[1], cx).starts_with("second"));
        assert!(held.iter().all(|state| !state.read(cx).is_parsing()));
    });
    let rested = host.read_with(cx, |host, _| host.renders);
    cx.run_until_parked();
    cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    assert_eq!(host.read_with(cx, |host, _| host.renders), rested, "drawn again while nothing changes");

    // A part that grows past the length the Kit parses at once keeps what it shows until the rest is parsed.
    host.update(cx, |host, cx| {
        host.texts[0] = long("first", 9 * 1024);
        cx.notify();
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|_, cx| assert!(shown(&held[0], cx).starts_with("first")));
}

struct Document(Vec<crate::pieces::Piece>);

impl Render for Document {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().children(self.0.iter().enumerate().map(|(at, piece)| {
            let copy = CodeCopy {
                copied: Arc::new(|_, _| false),
                copy: Arc::new(|_, _, _| {}),
                group: "test".into(),
                hold: Arc::new(|_| {}),
                owner: "test".into(),
                copied_label: "".into(),
            };
            let body = markdown(SharedString::from(format!("doc:{at}")), piece.text.clone(), None, copy);
            body.following(piece, Arc::new(|_, _| {}))
        }))
    }
}

#[gpui::test]
#[ignore = "the child process of the test below: without the gate it dies"]
fn draw_in_child(cx: &mut TestAppContext) {
    let Ok(which) = std::env::var(CHILD) else { return };
    let pieces = read(crowded_alone(&which));
    assert!(!pieces.is_empty());
    draw(pieces, cx);
}

fn read(source: String) -> Vec<crate::pieces::Piece> {
    let answered = read_pieces(source.into());
    loop {
        match answered.taken() {
            Some(cut) => return cut.and_then(Result::ok).unwrap_or_default(),
            None => std::thread::yield_now(),
        }
    }
}

fn draw(pieces: Vec<crate::pieces::Piece>, cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let (_, cx) = cx.add_window_view(|_, _| Document(pieces));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

#[test]
fn a_part_too_crowded_to_draw_is_not_handed_to_the_view() {
    let Ok(this) = std::env::current_exe() else { panic!("no test binary") };
    for which in ["image", "alert"] {
        let child =
            std::process::Command::new(&this).args(["--exact", "md_blocks::tests::draw_in_child", "--ignored"]).env(CHILD, which).output();
        let Ok(child) = child else { panic!("no child process") };
        let out = String::from_utf8_lossy(&child.stdout);
        assert!(child.status.success() && out.contains("1 passed"), "{which}: {}", child.status);
    }
}

/// Line two is prose in the document and more lists than the view draws as the body of the alert: asking about it takes
/// long, so it is asked where the document is read and never while it is drawn.
#[gpui::test]
fn drawing_a_document_parses_none_of_it(cx: &mut TestAppContext) {
    let pieces = read(format!("> [!NOTE]\n> {}x\n", "2. ".repeat(60)));
    let texts = || pieces.iter().flat_map(|piece| piece.drawn.iter().filter_map(crate::parts::View::text));
    assert!(texts().count() > 0 && texts().all(|text| text.contains("shown as written")), "refused");
    crate::depth::PARSES.set(0);
    draw(pieces, cx);
    assert_eq!(crate::depth::PARSES.get(), 0);
}
