use super::*;

#[test]
fn only_an_exact_name_confirms_and_outer_space_is_trimmed() {
    assert!(name_matches("demo", "demo"));
    assert!(name_matches("  demo ", "demo"));
    assert!(name_matches("demo", " demo "));
    for typed in ["", "dem", "demo2", "Demo", "de mo"] {
        assert!(!name_matches(typed, "demo"), "{typed:?}");
    }
    assert!(!name_matches("", ""));
    assert!(!name_matches("  ", "   "));
}

#[test]
fn composed_and_decomposed_spellings_are_different_names() {
    let (composed, decomposed) = ("Vi\u{1EC7}t", "Vie\u{323}\u{302}t");
    assert!(name_matches(composed, composed) && name_matches(decomposed, decomposed));
    assert!(!name_matches(composed, decomposed) && !name_matches(decomposed, composed));
}

#[test]
fn hidden_characters_are_written_out_and_typed_as_written() {
    for (name, shown) in [
        ("prod\u{202E}txt", "prod\\u{202e}txt"),
        ("pr\u{200B}od", "pr\\u{200b}od"),
        ("a\nb", "a\\u{a}b"),
        ("a\u{a0}b", "a\\u{a0}b"),
        ("\u{FEFF}x", "\\u{feff}x"),
        ("t\u{E0041}", "t\\u{e0041}"),
    ] {
        assert_eq!(shown_name(name), shown);
        assert!(name_matches(shown, name), "{shown}");
        assert!(!name_matches(name, name), "{shown}: the raw text is not what was shown");
    }
    // The plain look-alike of a name with a hidden character does not confirm it.
    assert!(!name_matches("prod", "pr\u{200B}od"));
    assert_eq!(shown_name("my app (2) Việt"), "my app (2) Việt");
}

#[test]
fn a_submit_waits_for_the_input_method_and_never_runs_twice() {
    let open = Gate { ready: true, ..Gate::default() };
    assert!(open.may_submit());
    for gate in
        [Gate { busy: true, ..open }, Gate { composing: true, ..open }, Gate { dismissed: true, ..open }, Gate { ready: false, ..open }]
    {
        assert!(!gate.may_submit());
    }
}

#[test]
fn enter_and_the_dim_layer_cannot_destroy_work() {
    assert!(enter_submits(false) && !enter_submits(true));
    assert!(backdrop_closes(false, false));
    assert!(!backdrop_closes(true, false) && !backdrop_closes(false, true));
}
