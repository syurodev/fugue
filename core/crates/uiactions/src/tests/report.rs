//! What the agent reads of a request: masked, bounded, with what the user changed, and without any
//! text after a lock.

use serde_json::{json, Value as Json};

use super::request::{as_asked, ask, start, state};
use super::*;
use crate::{Outcome, RequestState, Started, MAX_EDITED_BYTES, MAX_OUTCOME_BYTES, MAX_PROGRESS_BYTES, MAX_STEPS, MAX_TEXT_BYTES};

const SECRET: &str = "hidden-value";

fn report(fixture: &Fixture, id: &str) -> serde_json::Map<String, Json> {
    run(fixture.service.report("s1", id)).unwrap().body
}

/// An outcome with the secret in every text it can hold.
fn telling() -> Outcome {
    let step = Outcome::failed("refused", format!("step {SECRET}"));
    Outcome::partial().count("sent", 1).error("half", format!("all {SECRET}")).item(step).field("state", format!("is {SECRET}"))
}

#[test]
fn every_text_for_the_agent_is_masked() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    // Stored after the ask: the mask is asked at the exit.
    lock(&f.host.known).push(SECRET.to_string());
    let edited = Started { draft: draft(&[("title", text(&format!("my {SECRET}")))]), ..as_asked("New") };
    let running = start(&f, &id, edited).unwrap();
    running.progress(&format!("at {SECRET}"));
    let waiting = report(&f, &id);
    assert_eq!((waiting["progress"].as_str(), &waiting["edited"][0]["value"]), (Some("at ***"), &json!("my ***")));
    let done = running.finish(telling());
    let body = report(&f, &id);
    let text = serde_json::to_string(&body).unwrap();
    assert!(!text.contains(SECRET) && text.matches("***").count() == 4, "{text}");
    done.update("state", format!("now {SECRET}"));
    assert_eq!(report(&f, &id)["outcome"]["fields"]["state"], "now ***");
    // What cannot be masked is left out.
    *lock(&f.host.unready) = true;
    let read = run(f.service.report("s1", &id)).unwrap();
    let text = serde_json::to_string(&read.body).unwrap();
    assert!(!text.contains("now") && !text.contains("step") && !text.contains("my "), "{text}");
    // It says that something is left out, and the end still counts as not heard.
    assert_eq!((&read.body["truncated"], &read.body["edited"]), (&json!(true), &json!([{"name": "title"}])));
    assert!(read.heard.is_none());
}

#[test]
fn an_outcome_that_cannot_be_masked_says_that_something_is_left_out() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    start(&f, &id, as_asked("New")).unwrap().finish(Outcome::failed("refused", "why"));
    *lock(&f.host.unready) = true;
    // The user changed nothing, so no edit says it.
    let read = run(f.service.report("s1", &id)).unwrap();
    let said = (&read.body["truncated"], &read.body["edited"], &read.body["outcome"]["error"]["message"]);
    assert_eq!(said, (&json!(true), &json!([]), &json!("")));
    assert!(read.heard.is_none());
}

#[test]
fn a_secret_is_masked_before_a_line_is_made_of_it_or_cut() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    lock(&f.host.known).extend([SECRET.to_string(), "hidden\nvalue".to_string()]);
    let running = start(&f, &id, as_asked("New")).unwrap();
    // One that holds a line end: one line is made after the mask.
    running.progress("at hidden\nvalue");
    assert_eq!(report(&f, &id)["progress"], "at ***");
    // One across the cut.
    running.progress(&format!("{}{SECRET}", "x".repeat(MAX_PROGRESS_BYTES - 3)));
    assert!(!report(&f, &id)["progress"].as_str().unwrap().contains("hid"));
    // What is over the bound is not cut before the mask: it is left out whole.
    let long = format!("{}{SECRET}", "y".repeat(MAX_TEXT_BYTES - 3));
    running.progress(&long);
    assert_eq!(report(&f, &id)["progress"], "(too long to keep)");
    let done = running.finish(Outcome::failed("refused", long.clone()).field("state", long.clone()));
    let outcome = report(&f, &id)["outcome"].clone();
    assert_eq!((&outcome["error"]["message"], &outcome["fields"]["state"]), (&json!("(too long to keep)"), &json!("(too long to keep)")));
    done.update("state", "now hidden\nvalue");
    assert_eq!(report(&f, &id)["outcome"]["fields"]["state"], "now ***");
    done.update("state", long);
    assert_eq!(report(&f, &id)["outcome"]["fields"]["state"], "(too long to keep)");
}

#[test]
fn uia_e25_the_failed_steps_are_the_last_to_be_given_up() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    let running = start(&f, &id, as_asked("New")).unwrap();
    let steps = (0..299).fold(Outcome::partial(), |all, _| all.item(Outcome::ok()));
    running.finish(steps.item(Outcome::failed("refused", "the last one")));
    // No more is kept, whatever a module gives.
    let kept = f.service.requests.snapshot("s1", &id).unwrap().outcome.unwrap();
    assert_eq!((kept.items.len(), kept.omitted), (MAX_STEPS, 300 - MAX_STEPS));
    let outcome = report(&f, &id)["outcome"].clone();
    let items = outcome["items"].as_array().unwrap();
    assert_eq!(items.last().unwrap()["error"]["message"], "the last one");
    assert_eq!(outcome["omitted_items"].as_u64(), Some(300 - items.len() as u64));
    assert!(outcome.to_string().len() <= MAX_OUTCOME_BYTES && items.len() > 100);
}

#[test]
fn uia_e25_long_texts_are_cut_before_a_step_is_given_up() {
    let f = fixture();
    let long = "m".repeat(10 << 10);
    // A step's own long message does not cost the others more than its room.
    let id = ask(&f, "s1", "New").unwrap();
    let running = start(&f, &id, as_asked("New")).unwrap();
    let steps = (0..299).fold(Outcome::partial(), |all, _| all.item(Outcome::ok()));
    running.finish(steps.item(Outcome::failed("refused", long.clone())));
    let outcome = report(&f, &id)["outcome"].clone();
    let items = outcome["items"].as_array().unwrap();
    assert_eq!(items.last().unwrap()["error"]["message"].as_str().map(str::len), Some(512));
    assert!(items.len() > 100, "{}", items.len());

    // Nor does a long field cost a step that fits beside it.
    let id = ask(&f, "s1", "Other").unwrap();
    let running = start(&f, &id, as_asked("Other")).unwrap();
    let steps = (0..10).fold(Outcome::partial(), |all, _| all.item(Outcome::failed("refused", "no")));
    running.finish(steps.field("state", long));
    let outcome = report(&f, &id)["outcome"].clone();
    let kept = (outcome["items"].as_array().unwrap().len(), outcome.get("omitted_items"));
    assert_eq!((kept, outcome["fields"]["state"].as_str().map(str::len)), ((10, None), Some(512)));
    assert_eq!(report(&f, &id)["truncated"], true);

    // Fields too many for the whole go before a failed step does.
    let sent = draft(&[("name", text("x"))]);
    let id = run(f.service.request("s2", "sample.run", Target::default(), sent.clone())).unwrap();
    let started = Started { action: "sample.run", workspace: "w1", target: Target::default(), draft: sent, user_filled: Vec::new() };
    let failed = Outcome::partial().item(Outcome::failed("refused", "no"));
    start(&f, &id, started).unwrap().finish(LONG_FIELDS.iter().fold(failed, |all, name| all.field(name, "m".repeat(600))));
    let outcome = run(f.service.report("s2", &id)).unwrap().body["outcome"].clone();
    assert_eq!((outcome["items"][0]["error"]["message"].as_str(), outcome["omitted_fields"].as_u64()), (Some("no"), Some(9)));
    assert!(outcome.get("fields").is_none() && outcome.to_string().len() <= MAX_OUTCOME_BYTES);
}

#[test]
fn uia_e25_a_form_that_was_not_touched_tells_no_change() {
    let f = fixture();
    let sent = draft(&[("title", text("First"))]);
    let id = run(f.service.request("s1", "example.send", item("a", "1"), sent.clone())).unwrap();
    let mut form = sent.clone();
    let running = start(&f, &id, Started { draft: form.clone(), ..as_asked("") }).unwrap();
    assert_eq!(running.draft(), &form);
    assert_eq!(running.target(), &item("a", "1"));
    assert_eq!(report(&f, &id)["edited"], json!([]));

    let id = run(f.service.request("s2", "example.send", item("a", "1"), sent)).unwrap();
    // What is sent was touched: also a default that was turned off or emptied.
    form.extend(draft(&[("enabled", Value::Bool(false)), ("file", text("")), ("mode", text("beta"))]));
    start(&f, &id, Started { draft: form, ..as_asked("") }).unwrap().finish(Outcome::ok());
    let body = run(f.service.report("s2", &id)).unwrap().body;
    assert_eq!(
        body["edited"],
        json!([{"name": "mode", "value": "beta"}, {"name": "enabled", "value": false}, {"name": "file", "value": ""}])
    );
}

#[test]
fn uia_e25_every_edited_name_is_listed_however_long_a_value() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    let long = text(&"x".repeat(MAX_EDITED_BYTES - 40));
    let ran = draft(&[("title", long), ("count", Value::Int(4)), ("notes", text("b"))]);
    let _running = start(&f, &id, Started { draft: ran, ..as_asked("") }).unwrap();
    let body = report(&f, &id);
    let names: Vec<&str> = body["edited"].as_array().unwrap().iter().filter_map(|edit| edit["name"].as_str()).collect();
    assert_eq!((names, &body["truncated"]), (vec!["title", "count", "notes"], &json!(true)));
    assert!(body["edited"][1]["value"] == 4 && serde_json::to_string(&body["edited"]).unwrap().len() <= MAX_EDITED_BYTES);
}

#[test]
fn the_card_says_one_masked_line() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    assert_eq!(lock(&f.host.asks)[0].1, "Send New.");
    lock(&f.host.endings).insert(id, Some(crate::End::Declined));
    lock(&f.host.known).push("Send".to_string());
    ask(&f, "s2", "x").unwrap();
    assert_eq!(lock(&f.host.asks)[1].1, "*** x.");
}

#[test]
fn uia_e23_a_lock_drops_every_text_at_every_state() {
    let f = fixture();
    // Waiting: the content goes; the owner ends the request itself.
    let waiting = ask(&f, "w2-s", "New");
    assert!(waiting.is_err(), "the second workspace sees no item");
    let waiting = ask(&f, "s2", "New").unwrap();
    let running_id = ask(&f, "s1", "One").unwrap();
    let running = start(&f, &running_id, as_asked("changed by the user")).unwrap();
    running.progress("half");
    let done_id = ask(&f, "s1", "Two").unwrap();
    let done = start(&f, &done_id, as_asked("also changed")).unwrap().finish(telling());
    f.service.lock();
    assert!(f.service.asked(&waiting).is_none());
    assert_eq!(start(&f, &waiting, as_asked("New")).err(), Some(fugue_platform::errcode::Code::FailedPrecondition));

    let bare = json!({"result": "partial", "counts": {"sent": 1}, "error": {"code": "half", "message": ""},
        "items": [{"result": "failed", "error": {"code": "refused", "message": ""}}]});
    let kept = report(&f, &done_id);
    assert_eq!((&kept["outcome"], &kept["edited"]), (&bare, &json!([])));
    done.update("state", "after");
    assert_eq!(report(&f, &done_id)["outcome"], bare);

    let kept = report(&f, &running_id);
    assert!(!kept.contains_key("progress") && kept["edited"] == json!([]), "{kept:?}");
    running.progress("more");
    assert!(!report(&f, &running_id).contains_key("progress"));
    // It still becomes done, without texts.
    running.finish(telling());
    assert_eq!((state(&f, &running_id), &report(&f, &running_id)["outcome"]), (Some(RequestState::Done), &bare));
    // The same ask is still known by its keyed hash.
    let other = ask(&f, "s1", "Three").unwrap();
    f.service.lock();
    assert_eq!(ask(&f, "s1", "Three").unwrap(), other);
}

#[test]
fn uia_e23_content_read_before_a_lock_does_not_come_back_with_the_unlock() {
    let f = fixture();
    // Locked and unlocked again.
    let relock = || {
        let (service, host) = (f.service.clone(), f.host.clone());
        move || {
            service.lock();
            let mut mark = lock(&host.mark);
            *mark = Some(mark.map_or(1, |mark| mark + 1));
        }
    };
    let locked = |asked: Result<String, Refusal>| matches!(asked, Err(Refusal::Rule { code: Code::VaultLocked, .. }));
    // While the ask is checked: nothing is put before the user.
    *lock(&f.host.during) = Some(Box::new(relock()));
    assert!(locked(ask(&f, "s1", "New")) && lock(&f.host.asks).is_empty());
    // While the owner takes it: the entry is taken back.
    *lock(&f.host.on_ask) = Some(Box::new(relock()));
    assert!(locked(ask(&f, "s1", "New")));
    assert_eq!(lock(&f.host.retracted).as_slice(), ["s1"]);
    assert!(f.service.asked("ask-1").is_none() && lock(&f.host.events).is_empty());
}

#[test]
fn uia_e23_a_lock_while_a_start_is_checked_keeps_no_text_of_it() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    let service = f.service.clone();
    *lock(&f.host.reading_mode) = Some(Box::new(move || service.lock()));
    let running = start(&f, &id, as_asked("typed before the lock")).unwrap();
    running.progress("after");
    let body = report(&f, &id);
    assert!(body["edited"] == json!([]) && !body.contains_key("progress"), "{body:?}");
}

#[test]
fn uia_e23_a_lock_while_the_answer_is_made_leaves_no_text_in_it() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    let running = start(&f, &id, as_asked("typed before the lock")).unwrap();
    running.progress("half");
    running.finish(telling());
    // At the first text that is masked: what was copied before must not leave.
    let (service, host) = (f.service.clone(), f.host.clone());
    *lock(&f.host.masking) = Some(Box::new(move || {
        service.lock();
        *lock(&host.mark) = Some(8);
    }));
    let body = report(&f, &id);
    let text = serde_json::to_string(&body).unwrap();
    assert!(!text.contains("typed") && !text.contains("step") && !text.contains(SECRET), "{text}");
    assert!(!body.contains_key("progress") && body["edited"] == json!([]), "{text}");
}

#[test]
fn uia_e23_a_lock_between_the_claim_and_the_record_keeps_no_change_of_the_user() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    let service = f.service.clone();
    *lock(&f.host.claiming) = Some(Box::new(move || service.lock()));
    let _running = start(&f, &id, as_asked("typed before the lock")).unwrap();
    assert_eq!(report(&f, &id)["edited"], json!([]));
}

#[test]
fn uia_e25_what_the_user_changed_is_told_with_what_ran() {
    let f = fixture();
    let sent = draft(&[("title", text("First")), ("address", text("a.example")), ("count", Value::Int(3)), ("notes", text("a\nb"))]);
    let id = run(f.service.request("s1", "example.send", item("a", "1"), sent.clone())).unwrap();
    // As asked, with the saved title: nothing was changed.
    let mut all = sent.clone();
    all.extend(draft(&[("title", text("First"))]));
    let running = start(&f, &id, Started { draft: all.clone(), ..as_asked("") }).unwrap();
    assert_eq!(report(&f, &id)["edited"], json!([]));
    drop(running);

    let id = run(f.service.request("s2", "example.send", item("a", "1"), sent)).unwrap();
    let mut changed = all.clone();
    changed.extend(draft(&[("notes", text("a\nc")), ("count", Value::Int(4)), ("title", text("Renamed"))]));
    changed.remove("address");
    let started = Started { target: item("a", "2"), draft: changed, user_filled: vec!["passphrase", "unheard_of"], ..as_asked("") };
    start(&f, &id, started).unwrap().finish(Outcome::ok());
    let body = run(f.service.report("s2", &id)).unwrap().body;
    let expected = json!([
        {"name": "target.id", "value": "2"},
        {"name": "title", "value": "Renamed"},
        {"name": "address", "value": null},
        {"name": "count", "value": 4},
        {"name": "notes", "value": "a\nc"},
        {"name": "passphrase"},
    ]);
    assert_eq!((&body["edited"], body.get("truncated")), (&expected, None));
}

#[test]
fn uia_e25_a_changed_entry_of_a_list_is_told() {
    let f = fixture();
    let asked = draft(&[("entries", entries(&[("label", text("one")), ("port", Value::Int(1))]))]);
    let id = run(f.service.request("s1", "sample.run", Target::default(), asked)).unwrap();
    let ran = draft(&[("entries", entries(&[("label", text("one")), ("port", Value::Int(2))]))]);
    let started = Started { action: "sample.run", target: Target::default(), draft: ran, ..as_asked("") };
    let _running = start(&f, &id, started).unwrap();
    assert_eq!(report(&f, &id)["edited"], json!([{"name": "entries", "value": [{"label": "one", "port": 2}]}]));
}

#[test]
fn uia_e25_long_edits_are_cut_and_say_so() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    let long = text(&"é\n".repeat(MAX_EDITED_BYTES));
    let ran = draft(&[("notes", long), ("title", text("Renamed"))]);
    let _running = start(&f, &id, Started { draft: ran, ..as_asked("") }).unwrap();
    let body = report(&f, &id);
    assert_eq!(body["truncated"], true);
    assert!(serde_json::to_string(&body["edited"]).unwrap().len() <= MAX_EDITED_BYTES);
    // The title comes first on the screen and stays whole; the long text keeps its start.
    assert_eq!(body["edited"][0], json!({"name": "title", "value": "Renamed"}));
    assert!(body["edited"][1]["value"].as_str().unwrap().starts_with("é\n"));
}

#[test]
fn uia_e25_an_outcome_over_its_size_keeps_the_errors_and_the_totals() {
    let f = fixture();
    let id = ask(&f, "s1", "New").unwrap();
    let running = start(&f, &id, as_asked("New")).unwrap();
    let steps = (0..500).fold(Outcome::partial(), |all, _| all.item(Outcome::failed("refused", "no".repeat(20))));
    let done = running.finish(steps.count("sent", 7).count("failed", 500).error("half", "x".repeat(2000)));
    let outcome = report(&f, &id)["outcome"].clone();
    let items = outcome["items"].as_array().unwrap().len();
    assert!(outcome.to_string().len() <= MAX_OUTCOME_BYTES && items > 0, "{items}");
    assert_eq!(outcome["omitted_items"].as_u64(), Some(500 - items as u64));
    assert_eq!((outcome["counts"]["sent"].as_i64(), outcome["error"]["code"].as_str()), (Some(7), Some("half")));

    // A field too long for the room is cut, and the codes and the steps that fit stay.
    done.update("state", "y".repeat(MAX_OUTCOME_BYTES * 2));
    let outcome = report(&f, &id)["outcome"].clone();
    assert!(outcome.to_string().len() <= MAX_OUTCOME_BYTES);
    let items = outcome["items"].as_array().unwrap().len();
    assert!(items > 0 && outcome["omitted_items"].as_u64() == Some(500 - items as u64), "{items}");
    assert_eq!(outcome["fields"]["state"].as_str().unwrap().len(), 512);
    assert_eq!(outcome["error"]["message"].as_str().unwrap().len(), 512);
}
