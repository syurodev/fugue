use super::*;

fn list(entries: &[&str]) -> Vec<String> {
    entries.iter().map(|e| (*e).to_owned()).collect()
}

fn shown(filter: &[String], name: &str, database: &str) -> bool {
    marks(filter, [name], database)[0].shown
}

fn held_by_pattern<'a>(filter: &'a [String], name: &str, database: &str) -> Option<&'a str> {
    marks(filter, [name], database)[0].pattern
}

fn toggle(filter: &[&str], name: &str, on: bool) -> Vec<String> {
    toggled(&list(filter), &list(&["public", "audit", "tmp"]), "", name, on).unwrap()
}

#[test]
fn unticking_one_writes_the_others_and_ticking_all_shows_all_again() {
    let hidden = toggle(&[], "tmp", false);
    assert_eq!(hidden, ["public", "audit"]);
    assert!(!shown(&hidden, "tmp", ""));
    assert!(shown(&[], "tmp", ""));
    assert_eq!(toggle(&["public", "audit"], "tmp", true), Vec::<String>::new());
}

#[test]
fn a_hidden_schema_is_ticked_again_without_bringing_back_the_others() {
    assert_eq!(toggle(&["public"], "audit", true), ["public", "audit"]);
    let unticked = toggle(&["public", "audit"], "audit", false);
    assert_eq!(unticked, ["public"]);
    assert_eq!(toggle(&["public"], "audit", true), ["public", "audit"]);
}

#[test]
fn patterns_are_kept_and_stop_the_filter_from_emptying() {
    assert_eq!(toggle(&["public", "tmp_*"], "audit", true), ["public", "audit", "tmp_*"]);
    assert_eq!(toggle(&["public", "audit", "tmp"], "tmp", true), Vec::<String>::new());
    assert_eq!(toggle(&["public", "audit", "*"], "tmp", true), ["public", "audit", "tmp", "*"]);
}

#[test]
fn patterns_match_as_the_host_matches_them() {
    assert!(shown(&list(&["tmp_*"]), "tmp_7", ""));
    assert!(!shown(&list(&["tmp_*"]), "public", ""));
    assert!(shown(&list(&["*_log"]), "audit_log", ""));
    assert!(shown(&list(&["a*c"]), "abbc", ""));
    assert!(!shown(&list(&["a*c"]), "abbd", ""));
    assert!(shown(&list(&["orders.pub*"]), "public", "orders"));
    assert!(!shown(&list(&["orders.pub*"]), "public", "shop"));
    let filter = list(&["public", "pub*", "x*"]);
    assert_eq!(held_by_pattern(&filter, "public", ""), Some("pub*"));
    assert_eq!(held_by_pattern(&list(&["public"]), "public", ""), None);
}

#[test]
fn a_name_written_with_its_database_is_that_schemas_box_and_not_an_entry_of_its_own() {
    let filter = list(&["orders.public", "shop.audit", "gone", "tmp_*"]);
    assert!(shown(&filter, "public", "orders"));
    assert!(!shown(&filter, "public", "shop"));
    assert_eq!(own_entries(&filter, ["public", "audit"], "orders"), [1, 2, 3]);
    assert_eq!(toggled(&filter, &list(&["public", "audit"]), "orders", "public", false).unwrap(), ["shop.audit", "gone", "tmp_*"]);
}

#[test]
fn hiding_one_of_many_writes_every_other_name() {
    let all: Vec<String> = (0..2_000).map(|n| format!("app_{n}")).collect();
    let hidden = toggled(&[], &all, "", "app_7", false).unwrap();
    assert_eq!(hidden.len(), 1_999);
    let shown = marks(&hidden, all.iter().map(String::as_str), "").into_iter().filter(|mark| mark.shown).count();
    assert_eq!(shown, 1_999);
    assert_eq!(toggled(&hidden, &all, "", "app_7", true).unwrap(), Vec::<String>::new());
}

#[test]
fn the_last_ticked_schema_stays() {
    let all = list(&["public", "audit"]);
    assert_eq!(toggled(&list(&["public"]), &all, "", "public", false), Err(Refused::LastShown));
    assert_eq!(toggled(&[], &list(&["public"]), "", "public", false), Err(Refused::LastShown));
    // Something else is left of the filter, so it does not turn into "show everything".
    assert_eq!(toggled(&list(&["public", "gone"]), &all, "", "public", false).unwrap(), ["gone"]);
}

#[test]
fn ticking_the_rest_keeps_an_entry_of_another_database() {
    let all = list(&["public", "audit"]);
    let filter = list(&["public", "shop.audit"]);
    assert_eq!(toggled(&filter, &all, "orders", "audit", true).unwrap(), ["public", "shop.audit", "audit"]);
    let own = list(&["orders.public"]);
    assert_eq!(toggled(&own, &all, "orders", "audit", true).unwrap(), Vec::<String>::new());
}

#[test]
fn the_filter_takes_no_more_entries_than_the_host() {
    let full: Vec<String> = (0..MAX_FILTER_ENTRIES).map(|n| format!("app_{n}")).collect();
    assert_eq!(added(&full, "one_more"), Err(Refused::Full));
    assert_eq!(added(&full, "app_1").unwrap(), full);
    assert_eq!(added(&full[1..], "one_more").unwrap().len(), MAX_FILTER_ENTRIES);
    assert!(Refused::Full.words().contains(&MAX_FILTER_ENTRIES.to_string()));
}
