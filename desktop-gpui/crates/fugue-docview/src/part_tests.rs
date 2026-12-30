use std::cell::RefCell;
use std::rc::Rc;

use gpui::{div, Context, Render, TestAppContext};

use super::*;

struct Host {
    texts: [String; 2],
    states: Rc<RefCell<Vec<Entity<TextViewState>>>>,
    renders: usize,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let states: Vec<_> =
            self.texts.iter().enumerate().map(|(part, text)| part_state("answer".into(), part, text, window, cx)).collect();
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
