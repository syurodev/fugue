use super::*;

fn list(entries: &[&str]) -> Vec<String> {
    entries.iter().map(|e| (*e).to_owned()).collect()
}

fn toggle(filter: &[&str], name: &str, on: bool) -> Vec<String> {
    toggled(&list(filter), &list(&["public", "audit", "tmp"]), "", name, on)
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
