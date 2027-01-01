//! The order of the checks, the limits, the mute, and what the event and the audit say.

use std::time::Duration;

use super::*;
use crate::{Verb, MUTE_DURATION, OPENED_WINDOW, RATE_WINDOW, REQUEST_TTL, SESSION_LIMIT, WORKSPACE_LIMIT};

fn open(fixture: &Fixture, session: &str, screen: &str, target: Target) -> Result<Status, Refusal> {
    run(fixture.service.open(session, screen, target, None))
}

fn status(outcome: Result<Status, Refusal>) -> Status {
    outcome.unwrap()
}

#[test]
fn an_open_is_delivered_with_what_the_app_needs() {
    let f = fixture();
    let reply = run(f.service.open("s1", "example.editor", item("A", "1"), Some("preview"))).unwrap();
    assert_eq!(reply, Status::Delivered);
    let events = lock(&f.host.events);
    let event = events.first().unwrap();
    assert!(!event.request_id.is_empty());
    assert_eq!((event.screen, event.title, event.view), ("example.editor", "Example", Some("preview")));
    assert_eq!(event.session_id, "s1");
    // The canonical target, not the one that was typed.
    assert_eq!(event.target, item("a", "1"));
    assert_eq!(event.load, Load::Auto);
    assert!(event.draft.is_empty() && !event.opened_by_session);
    assert_eq!(event.expires_at, start() + REQUEST_TTL);
    // The label is cleaned and cut: it is shown to the user.
    assert!(event.session_label.starts_with("agent #s1x"), "{}", event.session_label);
    assert_eq!(event.session_label.chars().count(), 40);
}

#[test]
fn uia_e03_an_unknown_screen_view_or_module_is_refused() {
    let f = fixture();
    for screen in ["", "example", "example.none", "none.editor", "Example.editor"] {
        assert_eq!(why(open(&f, "s1", screen, Target::default())).0, Code::UnknownScreen, "{screen}");
    }
    assert_eq!(why(run(f.service.open("s1", "example.editor", Target::default(), Some("raw")))).0, Code::UnknownView);
    assert!(matches!(f.service.list(Some("none")), Err(Refusal::Rule { code: Code::UnknownModule, .. })));
    assert_eq!(f.service.list(None).unwrap().len(), 2);
    assert_eq!(f.service.list(Some("sample")).unwrap()[0].screens.len(), 2);
    assert!(lock(&f.host.events).is_empty());
}

#[test]
fn uia_e26_a_target_has_every_key_and_no_other_or_is_empty() {
    let f = fixture();
    assert_eq!(status(open(&f, "s1", "example.editor", Target::default())), Status::Delivered);
    let bad = [
        Target::default().with("id", "1"),
        item("a", "1").with("more", "1"),
        Target::default().with("folder", "a").with("other", "1"),
        item("a", ""),
        item("a", "1\u{202e}"),
        item("a\n", "1"),
        item("a", "1\u{200b}"),
    ];
    for (index, target) in bad.into_iter().enumerate() {
        assert_eq!(why(open(&f, "s2", "example.editor", target)).0, Code::InvalidTarget, "case {index}");
    }
    // One key past its room, and two that are past the room of a target together.
    let long = "a".repeat(1101);
    assert_eq!(why(open(&f, "s3", "example.editor", item(&long, "1"))).0, Code::TooLarge);
    let half = "a".repeat(1025);
    assert_eq!(why(open(&f, "s3", "example.editor", item(&half, &half))).0, Code::TooLarge);
}

#[test]
fn uia_e04_not_there_and_not_visible_are_one_refusal() {
    let f = fixture();
    let absent = why(open(&f, "s1", "example.editor", item("a", "9")));
    let elsewhere = why(open(&f, "w2-s", "example.editor", item("a", "1")));
    assert_eq!(absent, elsewhere);
    assert_eq!(absent, (Code::TargetNotVisible, String::new()));
    // A module that resolves nothing knows no target.
    assert_eq!(why(open(&f, "s1", "sample.bare", Target::default().with("id", "1"))).0, Code::TargetNotVisible);
    assert!(matches!(open(&f, "s1", "example.editor", item("a", "broken")), Err(Refusal::Failed(_))));
    assert!(matches!(open(&f, "gone", "example.editor", Target::default()), Err(Refusal::Failed(_))));
}

#[test]
fn uia_e17_a_locked_vault_passes_no_value() {
    let f = fixture();
    *lock(&f.host.mark) = None;
    assert_eq!(why(open(&f, "s1", "example.locked", Target::default())).0, Code::VaultLocked);
    let filled = run(f.service.prefill("s1", "example.editor", Target::default(), draft(&[("title", text("a"))])));
    assert_eq!(why(filled).0, Code::VaultLocked);
    // A screen that needs no vault still opens, and carries nothing.
    assert_eq!(status(open(&f, "s1", "example.editor", Target::default())), Status::Delivered);
    assert_eq!(*lock(&f.host.marks), [None]);
}

#[test]
fn a_draft_is_published_under_the_unlock_it_was_checked_under() {
    let f = fixture();
    open(&f, "s1", "example.editor", Target::default()).unwrap();
    run(f.service.prefill("s1", "example.editor", Target::default(), draft(&[("title", text("a"))]))).unwrap();
    assert_eq!(*lock(&f.host.marks), [None, Some(7)]);
    // The vault locked between the checks and the delivery.
    *lock(&f.host.delivery) = Delivery::Locked;
    let filled = run(f.service.prefill("s1", "example.editor", Target::default(), draft(&[("title", text("a"))])));
    assert_eq!(why(filled).0, Code::VaultLocked);
}

#[test]
fn uia_e12_e28_no_window_and_a_window_that_cannot_draw_are_told_apart() {
    let f = fixture();
    for (delivery, want) in [(Delivery::NoWindow, Status::NoWindow), (Delivery::NotSupported, Status::NotSupported)] {
        *lock(&f.host.delivery) = delivery;
        assert_eq!(status(open(&f, "s1", "example.editor", item("a", "1"))), want);
    }
    // What was not delivered does not count as opened by the session.
    *lock(&f.host.delivery) = Delivery::Delivered;
    open(&f, "s1", "example.editor", item("a", "1")).unwrap();
    assert!(!lock(&f.host.events)[0].opened_by_session);
}

#[test]
fn uia_e07_a_session_and_a_workspace_are_limited_in_a_sliding_window() {
    let f = fixture();
    for _ in 0..SESSION_LIMIT {
        // A refused request counts too.
        assert_eq!(why(open(&f, "s1", "none.screen", Target::default())).0, Code::UnknownScreen);
    }
    f.clock.advance(Duration::from_millis(1_400));
    let Err(Refusal::Rule { code, retry_after, .. }) = open(&f, "s1", "example.editor", Target::default()) else {
        panic!("admitted past the limit")
    };
    assert_eq!((code, retry_after), (Code::RateLimited, Duration::from_secs(59)));
    // Listing is not limited.
    assert_eq!(f.service.list(None).unwrap().len(), 2);
    for index in 0..WORKSPACE_LIMIT - SESSION_LIMIT {
        open(&f, &format!("s{}", index + 2), "example.editor", Target::default()).unwrap();
    }
    assert_eq!(why(open(&f, "s99", "example.editor", Target::default())).0, Code::RateLimited);
    // Another workspace has a room of its own.
    open(&f, "w2-s", "example.editor", Target::default()).unwrap();
    // A wait is rounded up, so it is never none.
    f.clock.advance(RATE_WINDOW - Duration::from_millis(1_600));
    let Err(Refusal::Rule { retry_after, .. }) = open(&f, "s1", "example.editor", Target::default()) else {
        panic!("admitted inside the window")
    };
    assert_eq!(retry_after, Duration::from_secs(1));
    f.clock.advance(Duration::from_millis(200));
    open(&f, "s1", "example.editor", Target::default()).unwrap();
}

#[test]
fn arguments_that_do_not_parse_count_against_the_limit() {
    let f = fixture();
    for _ in 0..SESSION_LIMIT {
        assert!(matches!(run(f.service.malformed("s1", Verb::Prefill)), Refusal::Rule { code: Code::InvalidValue, .. }));
    }
    assert!(matches!(run(f.service.malformed("s1", Verb::Open)), Refusal::Rule { code: Code::RateLimited, .. }));
    assert_eq!(lock(&f.host.audit).len(), SESSION_LIMIT + 1);
}

#[test]
fn uia_e09_e26_a_declined_draft_silences_one_session_screen_and_target() {
    let f = fixture();
    run(f.service.mute("s1", "example.editor", item("a", "1"))).unwrap();
    // The canonical target is muted, however it is typed.
    assert_eq!(status(open(&f, "s1", "example.editor", item("A", "1"))), Status::Declined);
    assert!(lock(&f.host.events).is_empty());
    // The mute is answered before the draft is judged.
    let bad = draft(&[("count", text("many"))]);
    assert_eq!(status(run(f.service.prefill("s1", "example.editor", item("a", "1"), bad))), Status::Declined);
    assert_eq!(status(open(&f, "s1", "example.editor", item("a", "2"))), Status::Delivered);
    assert_eq!(status(open(&f, "s2", "example.editor", item("a", "1"))), Status::Delivered);
    assert_eq!(status(open(&f, "s1", "example.editor", Target::default())), Status::Delivered);
    f.clock.advance(MUTE_DURATION);
    assert_eq!(status(open(&f, "s1", "example.editor", item("a", "1"))), Status::Delivered);
    assert!(run(f.service.mute("s1", "none.screen", Target::default())).is_err());
    assert!(run(f.service.mute("s1", "example.editor", Target::default().with("id", "1"))).is_err());
    assert!(run(f.service.mute("gone", "example.editor", Target::default())).is_err());
}

#[test]
fn uia_e16_only_the_sessions_own_open_counts_as_its_own() {
    let f = fixture();
    let fill = |session: &str, target: Target| {
        run(f.service.prefill(session, "example.editor", target, draft(&[("title", text("a"))]))).unwrap();
        lock(&f.host.events).last().unwrap().opened_by_session
    };
    // A prefill opens nothing of its own.
    assert!(!fill("s1", item("a", "1")));
    assert!(!fill("s1", item("a", "1")));
    open(&f, "s1", "example.editor", item("a", "1")).unwrap();
    assert!(fill("s1", item("A", "1")));
    assert!(!fill("s1", item("a", "2")));
    assert!(!fill("s2", item("a", "1")));
    f.clock.advance(OPENED_WINDOW);
    assert!(!fill("s1", item("a", "1")));
}

#[test]
fn uia_e19_a_filled_form_waits_for_a_click() {
    let f = fixture();
    open(&f, "s1", "example.editor", item("far", "1")).unwrap();
    open(&f, "s1", "example.editor", item("a", "1")).unwrap();
    run(f.service.prefill("s1", "example.editor", item("a", "1"), draft(&[("title", text("a"))]))).unwrap();
    let loads: Vec<Load> = lock(&f.host.events).iter().map(|event| event.load).collect();
    assert_eq!(loads, [Load::OnClick, Load::Auto, Load::OnClick]);
}

#[test]
fn uia_e11_the_audit_holds_registered_names_and_never_a_value() {
    let f = fixture();
    let values = draft(&[("title", text("the-value")), ("made-up", text("x"))]);
    let refused = run(f.service.prefill("s1", "example.editor", Target::default(), values));
    assert!(!format!("{refused:?}").contains("the-value"), "{refused:?}");
    assert_eq!(why(refused), (Code::UnknownField, String::new()));
    let values = draft(&[("title", text("the-value"))]);
    run(f.service.prefill("s1", "made-up.screen", item("the-value", "1"), values)).unwrap_err();
    let audit = lock(&f.host.audit);
    assert_eq!(audit.len(), 2);
    assert_eq!((audit[0].screen, audit[0].verb, audit[0].result), ("example.editor", Verb::Prefill, "unknown_field"));
    assert_eq!(audit[0].fields, ["title"]);
    assert_eq!((audit[1].screen, audit[1].result), ("", "unknown_screen"));
    let written = format!("{audit:?}");
    assert!(!written.contains("the-value") && !written.contains("made-up"), "{written}");
    drop(audit);
    // A failure is named by its code alone.
    assert!(matches!(open(&f, "s1", "example.editor", item("a", "broken")), Err(Refusal::Failed(_))));
    assert_eq!(lock(&f.host.audit)[2].result, "internal");
}

#[test]
fn uia_e26_a_module_that_answers_a_wrong_target_fails_the_request() {
    let f = fixture();
    for id in ["empty", "short", "bidi"] {
        assert!(matches!(open(&f, "s1", "example.editor", item("a", id)), Err(Refusal::Failed(_))), "{id}");
    }
    assert!(lock(&f.host.events).is_empty());
}

#[test]
fn uia_e26_a_view_names_an_item_where_the_screen_has_items() {
    let f = fixture();
    let view = |screen: &str, target: Target, view: &str| run(f.service.open("s1", screen, target, Some(view)));
    assert_eq!(why(view("example.editor", Target::default(), "form")).0, Code::InvalidTarget);
    assert_eq!(status(view("example.editor", item("a", "1"), "form")), Status::Delivered);
    // A screen without items keeps its views.
    assert_eq!(status(view("sample.bundle", Target::default(), "summary")), Status::Delivered);
}

#[test]
fn uia_e09_a_no_given_while_the_checks_run_is_honoured() {
    let f = fixture();
    let service = f.service.clone();
    *lock(&f.host.during) = Some(Box::new(move || run(service.mute("s1", "example.editor", item("a", "1"))).unwrap()));
    let filled = run(f.service.prefill("s1", "example.editor", item("a", "1"), draft(&[("title", text("a"))])));
    assert_eq!(status(filled), Status::Declined);
    assert!(lock(&f.host.events).is_empty());
}
