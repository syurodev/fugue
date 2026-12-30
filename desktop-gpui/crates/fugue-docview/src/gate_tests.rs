use std::cell::RefCell;
use std::rc::Rc;

use gpui::{AppContext as _, Entity, TestAppContext};

use super::*;

type Jobs = Rc<RefCell<Vec<Job>>>;

/// A gate whose jobs are kept until the test runs them.
fn gate(cx: &mut TestAppContext) -> (Entity<Gate>, Jobs) {
    let jobs = Jobs::default();
    let kept = jobs.clone();
    cx.update(|cx| cx.default_global::<Verdicts>().run = Box::new(move |job| kept.borrow_mut().push(job)));
    (cx.new(|_| Gate::default()), jobs)
}

fn show(gate: &Entity<Gate>, text: &str, cx: &mut TestAppContext) -> String {
    let text = SharedString::from(text.to_owned());
    gate.update(cx, |gate, cx| match gate.show(&text, cx) {
        Shown::Parts(of, _) => of.to_string(),
        Shown::Plain => "plain".to_owned(),
        Shown::Held => "held".to_owned(),
    })
}

fn pass(time: Duration, cx: &mut TestAppContext) {
    for _ in 0..time.as_millis() / 10 {
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
    }
}

fn answer_one(jobs: &Jobs, cx: &mut TestAppContext) {
    let job = jobs.borrow_mut().remove(0);
    job.run();
    pass(QUIET, cx);
}

/// Over the count, and shallow.
fn long(n: usize) -> String {
    format!("{}{n}", "- **step**\n".repeat(20))
}

#[gpui::test]
fn a_plain_message_is_drawn_with_no_job(cx: &mut TestAppContext) {
    let (gate, jobs) = gate(cx);
    assert_eq!(show(&gate, "a **word**", cx), "a **word**");
    assert!(jobs.borrow().is_empty());
}

#[gpui::test]
fn a_text_with_nothing_approved_is_held_then_plain_then_formatted(cx: &mut TestAppContext) {
    let (gate, jobs) = gate(cx);
    assert_eq!(show(&gate, &long(1), cx), "held");
    pass(QUIET / 2, cx);
    assert_eq!(show(&gate, &long(1), cx), "held");
    pass(QUIET, cx);
    assert_eq!(show(&gate, &long(1), cx), "plain");
    answer_one(&jobs, cx);
    assert_eq!(show(&gate, &long(1), cx), long(1));
}

#[gpui::test]
fn the_approved_text_stays_while_a_newer_one_is_read(cx: &mut TestAppContext) {
    let (gate, jobs) = gate(cx);
    show(&gate, &long(1), cx);
    answer_one(&jobs, cx);
    assert_eq!(show(&gate, &long(2), cx), long(1));
    assert_eq!(show(&gate, &long(3), cx), long(1));
    assert_eq!(jobs.borrow().len(), 1, "one job at a time");
    answer_one(&jobs, cx);
    // The verdict of the text read, though a newer one is there, which is read next.
    assert_eq!(show(&gate, &long(3), cx), long(2));
    pass(STALE + QUIET, cx);
    assert_eq!(show(&gate, &long(3), cx), "plain");
    answer_one(&jobs, cx);
    assert_eq!(show(&gate, &long(3), cx), long(3));
}

#[gpui::test]
fn a_refused_text_stays_plain_while_it_grows(cx: &mut TestAppContext) {
    let (gate, jobs) = gate(cx);
    show(&gate, &long(1), cx);
    answer_one(&jobs, cx);
    let deep = format!("{}x", "- ".repeat(100));
    show(&gate, &deep, cx);
    answer_one(&jobs, cx);
    assert_eq!(show(&gate, &deep, cx), "plain");
    assert_eq!(show(&gate, &format!("{deep} y"), cx), "plain");
}

#[gpui::test]
fn another_view_takes_the_kept_verdict(cx: &mut TestAppContext) {
    let (first, jobs) = gate(cx);
    show(&first, &long(1), cx);
    answer_one(&jobs, cx);
    let second = cx.new(|_| Gate::default());
    assert_eq!(show(&second, &long(1), cx), long(1));
    assert!(jobs.borrow().is_empty());
}

#[gpui::test]
fn a_text_too_long_for_the_parser_is_not_read(cx: &mut TestAppContext) {
    let (gate, jobs) = gate(cx);
    assert_eq!(show(&gate, &"2. ".repeat(LONGEST / 3 + 1), cx), "plain");
    assert!(jobs.borrow().is_empty());
}

#[test]
fn the_kept_verdicts_are_bounded() {
    let mut kept = Verdicts::default();
    for n in 0..10 {
        kept.keep(format!("{n}{}", "x".repeat(KEPT / 4)).into(), None);
    }
    assert!(kept.size <= KEPT && kept.kept.len() == kept.order.len() && kept.kept.len() == 3);
}
