//! Content kept out of sight by layout or by characters that read as others, and what a card says
//! about it.

use crate::{build_card, ApprovalCard, View, ViewOption};

fn confirm(detail: String) -> View {
    View {
        kind: "confirm".to_string(),
        tool: "Bash".to_string(),
        summary: "Bash".to_string(),
        detail,
        offered_outcomes: vec!["answered", "denied"],
        options: vec![option("allow", "Allow")],
        ..View::default()
    }
}

fn option(id: &str, label: &str) -> ViewOption {
    ViewOption { id: id.to_string(), label: label.to_string(), description: String::new() }
}

fn command(command: &str) -> ApprovalCard {
    build_card(&confirm(serde_json::json!({ "command": command }).to_string()))
}

const LAST: &str = "rm -rf ~";

#[test]
fn padding_by_the_shape_of_the_lines_is_flagged() {
    let padded = [
        " \\\n".repeat(200),
        "#\n".repeat(200),
        format!("{}:", "\n".repeat(7)).repeat(30),
        format!("{};", " ".repeat(79)).repeat(4),
        "# step\n# wait\n".repeat(20),
        "echo waiting\n".repeat(20),
        format!("{}echo x\n", " ".repeat(70)).repeat(20),
        "echo one\n:\necho two\n:\n;\n".repeat(20),
        // Few lines, all of them near empty and no two alike in a row.
        "a\n:\n;\n".repeat(4),
    ];
    for (at, padding) in padded.iter().enumerate() {
        let card = command(&format!("echo ok\n{padding}{LAST}"));
        assert!(card.has_hidden_characters && card.preview.has_hidden_characters, "padding {at}");
    }
    // The same in a text that is not a command.
    let mut view = confirm("{}".to_string());
    view.summary = format!("ok\n{}{LAST}", "#\n".repeat(200));
    assert!(build_card(&view).has_hidden_characters);
}

#[test]
fn ordinary_scripts_and_here_documents_are_not_flagged() {
    let license = "# Copyright\n".to_string() + &(1..25).map(|n| format!("# term {n}\n")).collect::<String>();
    let manifest = "cat <<EOF | kubectl diff -f -\napiVersion: v1\nkind: Pod\nmetadata:\n  name: x\nspec:\n  containers:\n    - name: a\n      image: b\n      env:\n        - name: C\n          value: \"1\"\nEOF\n";
    let go = "cat > main.go <<'EOF'\npackage main\n\nfunc main() {\n\tfor i := range 3 {\n\t\tif i > 1 {\n\t\t\tfunc() {\n\t\t\t}()\n\t\t}\n\t}\n}\nEOF\n";
    let json = "cat > a.json <<EOF\n{\n  \"a\": {\n    \"b\": {\n      \"c\": [\n        {\n          \"d\": []\n        }\n      ]\n    }\n  }\n}\nEOF\n";
    let columns = "printf '%s'        \"a\"        # first\nprintf '%s'        \"b\"        # second\n";
    for script in [license.as_str(), manifest, go, json, columns] {
        let card = command(script);
        assert!(!card.has_hidden_characters, "{script}");
    }
}

#[test]
fn what_follows_a_long_run_of_blanks_stays_in_the_preview() {
    let card = command(&format!("echo ok{}{LAST}", "\n".repeat(100_000)));
    assert_eq!(card.preview.text, format!("echo ok\n\\u{{A*100000}}\n{LAST}"));
    // A run too short to be padding by its lines still counts past the cut of the preview.
    let card = command(&format!("{}{}{LAST}", "echo a ".repeat(3000), "\n".repeat(9)));
    assert!(card.preview.text_truncated && card.has_hidden_characters);
    // Past the cut of the preview the flags still come from the whole input.
    let card = command(&format!("{}\u{202e}", "echo a ".repeat(3000)));
    assert!(card.preview.text_truncated && card.has_hidden_characters);
}

#[test]
fn letters_that_read_as_others_are_flagged() {
    for text in [
        "\u{ff52}\u{ff4d} x",
        "\u{1d42b}\u{1d426} x",
        // Cyrillic and Greek words that look like Latin ones.
        "\u{441}\u{43e}\u{440} a b",
        "ls -\u{441}",
        "\u{3bf}\u{3b9} x",
        // A letter of the same script elsewhere does not hide it at the start of a line.
        "\u{441}\u{43e}\u{440} a b # \u{434}",
    ] {
        assert!(command(text).mixed_script, "{text:?}");
    }
    for text in ["echo \u{43f}\u{440}\u{438}\u{432}\u{435}\u{442} \u{441}\u{43e}\u{440}", "echo \u{4e2d}\u{ff0c}\u{6587}", "ls"] {
        assert!(!command(text).mixed_script, "{text:?}");
    }
    // The shown value of an escaped input, the raw input, an option and a question.
    assert!(build_card(&confirm(r#"{"command":"p\u0430ypal"}"#.to_string())).mixed_script);
    assert!(build_card(&confirm("p\u{430}ypal".to_string())).mixed_script);
    let mut view = confirm("{}".to_string());
    view.options = vec![option("allow", "p\u{430}ypal")];
    assert!(build_card(&view).mixed_script);
}

#[test]
fn invisible_characters_and_towers_of_marks_are_escaped() {
    for (text, shown) in [
        ("a\u{1d159}b", "a\\u{1D159}b"),
        ("a\u{16fe4}b", "a\\u{16FE4}b"),
        ("a\u{301}\u{301}\u{301}\u{301}\u{301}\u{301}", "a\u{301}\u{301}\u{301}\u{301}\\u{301}\\u{301}"),
    ] {
        let card = command(text);
        assert_eq!(card.preview.text, shown);
        assert!(card.has_hidden_characters);
    }
}

#[test]
fn a_typed_escape_reads_apart_from_a_written_one() {
    let typed = command("printf '\\u{202E}'");
    assert_eq!(typed.preview.text, "printf '\\u{5C}u{202E}'");
    assert!(!typed.preview.full_input_is_detail);
    assert_eq!(command("printf '\u{202e}'").preview.text, "printf '\\u{202E}'");
    // An escape the card wrote itself is not escaped a second time.
    let mut view = confirm("{}".to_string());
    view.env_tag = "a\u{200b}".to_string();
    assert!(build_card(&view).risk.label.ends_with("Env a\\u{200B}"));
}

#[test]
fn the_grant_scope_shows_what_hides_in_it() {
    let mut view = confirm("{}".to_string());
    view.options.clear();
    view.offered_outcomes = vec!["allowed_once", "allowed_session", "denied"];
    for (label, hidden, rtl, mixed) in
        [("secret \u{200b}a", true, false, false), ("secret \u{5d0}", false, true, true), ("secret p\u{430}y", false, false, true)]
    {
        view.grant_scope_label = label.to_string();
        let card = build_card(&view);
        assert_eq!((card.has_hidden_characters, card.has_rtl_characters, card.mixed_script), (hidden, rtl, mixed), "{label:?}");
    }
}

#[test]
fn a_vendors_words_follow_ours_where_they_say_more() {
    let mut view = confirm("{}".to_string());
    view.options = vec![
        ViewOption { description: "allow_once".to_string(), ..option("a", "Yes") },
        ViewOption { description: "allow_once".to_string(), ..option("b", "Yes, and run the hooks") },
        option("deny", "Deny"),
    ];
    let labels: Vec<String> = build_card(&view).actions.into_iter().map(|action| action.label).collect();
    assert_eq!(labels, ["Allow once (Yes)", "Allow once (Yes, and run the hooks)", "Deny"]);
}

#[test]
fn the_summary_is_read_as_the_command_it_may_be() {
    let level = |summary: &str, detail: &str| {
        let mut view = confirm(detail.to_string());
        view.summary = summary.to_string();
        build_card(&view).risk.level
    };
    assert_eq!(level("git push origin main", ""), "high");
    assert_eq!(level("exec: kubectl delete pod x", " "), "high");
    assert_eq!(level("echo $(id)", ""), "medium");
    // Beside an input only a high impact it names counts: it is prose.
    assert_eq!(level("git push origin main", r#"{"query":"x"}"#), "high");
    assert_eq!(level("Don't worry about $(this)", r#"{"query":"x"}"#), "unknown");
}

/// The preview reads only what it shows; what follows is flagged by the pass over the whole input.
#[test]
fn the_preview_reads_no_further_than_its_cut() {
    let text = format!("{}\u{202e}", "a".repeat(64));
    let start = crate::escape::escape_start(&text, 8);
    assert!(start.truncated && !start.hidden);
    assert!(crate::escape::escape(&text, 8, true).hidden);
}

/// The largest content the owner lets wait, escaped as widely as it can be, still lists.
#[test]
fn everything_that_can_wait_fits_one_response() {
    let requests = 64;
    let each = fugue_interaction::MAX_PENDING_BYTES / requests;
    // A control character is one byte and five when escaped; 400 of them stay under each cap.
    let text = "\u{1}".repeat(400);
    let options: Vec<ViewOption> =
        (0..20).map(|n| ViewOption { id: n.to_string(), label: format!("o{n}"), description: text.clone() }).collect();
    let question = crate::ViewQuestion { question_id: "q".to_string(), prompt: "?".to_string(), options, ..crate::ViewQuestion::default() };
    let asked = View { kind: "question".to_string(), questions: vec![question; each / (20 * text.len())], ..View::default() };
    let input = confirm(serde_json::json!({ "command": "\u{1}".repeat(each / 6) }).to_string());
    for view in [asked, input] {
        // The requests are alike, so one card is built and counted for all of them.
        let sent = requests * crate::card::wire_size(&view, &build_card(&view));
        assert!(sent > fugue_interaction::MAX_PENDING_BYTES && sent <= crate::RESPONSE_BUDGET_BYTES, "{sent}");
    }
}

#[test]
fn two_buttons_never_read_the_same() {
    let mut view = confirm("{}".to_string());
    let labels = |view: &View| -> Vec<String> { build_card(view).actions.into_iter().map(|action| action.label).collect() };
    // Both repeat their ids, so neither says more on its own.
    view.options = vec![option("allow", "Allow"), option("accept", "accept")];
    assert_eq!(labels(&view), ["Allow once (Allow)", "Allow once (accept)", "Deny"]);
    view.options = vec![option("allow", "Allow once"), option("x", "allow once")];
    assert_eq!(labels(&view), ["Allow once", "allow once (x)", "Deny"]);
}

#[test]
fn the_environment_tag_is_flagged_as_it_is_shown() {
    for (tag, hidden, rtl, mixed) in
        [("a\u{200b}", true, false, false), ("\u{5d0}", false, true, true), ("p\u{430}y", false, false, true), ("qa", false, false, false)]
    {
        let mut view = confirm("{}".to_string());
        view.env_tag = tag.to_string();
        let card = build_card(&view);
        assert_eq!((card.has_hidden_characters, card.has_rtl_characters, card.mixed_script), (hidden, rtl, mixed), "{tag:?}");
    }
}

#[test]
fn every_decoded_string_of_the_input_is_checked() {
    let detail = r#"{"command":"ls","note":"p\u0430ypal","x":"\u200b"}"#;
    assert!(build_card(&confirm(detail.to_string())).mixed_script);
    assert!(build_card(&confirm(r#"{"command":"ls","p\u0430ypal":1}"#.to_string())).mixed_script);
}

#[test]
fn blanks_of_two_kinds_read_apart() {
    let preview = |run: String| command(&format!("echo '{run}'")).preview.text;
    assert_eq!(preview(" ".repeat(80)), "echo '\\u{20*80}'");
    assert_eq!(preview(format!("{}{}", " ".repeat(40), "\t".repeat(40))), "echo '\\u{20*40}\\u{9*40}'");
    assert_eq!(preview(" \n\t\n".repeat(5)), "echo '\n\\u{A*10}\\u{20*5}\\u{9*5}\n'");
}

/// One word of many pipes is read once, and still found to reach a shell.
#[test]
fn a_shell_at_the_end_of_a_word_of_pipes_is_found() {
    let level = |command: &str| crate::risk::command_level(command);
    for command in ["a|x|sh", "a| /bin/bash/", "a|\n zsh", "x|y/z|/usr/bin/python3 -"] {
        assert_eq!(level(command), crate::risk::Level::High, "{command}");
    }
    for command in ["a|sh|y", "a|fish", "a||sh", "a|/", "a| "] {
        assert_eq!(level(command), crate::risk::Level::Unknown, "{command}");
    }
}

#[test]
fn labels_that_would_read_the_same_are_numbered() {
    let labels = |view: &View| -> Vec<String> { build_card(view).actions.into_iter().map(|action| action.label).collect() };
    // Alike up to the cut.
    let long = "L".repeat(600);
    let mut view = confirm("{}".to_string());
    view.options = vec![option("x", &format!("{long}1")), option("y", &format!("{long}2"))];
    let shown = labels(&view);
    assert_eq!(shown[1], format!("{} (2)", shown[0]));
    // Alike but for a second blank, beside a button of ours.
    view.options = vec![option("allow", "Allow"), ViewOption { description: "allow_once".to_string(), ..option("b", "x") }];
    view.options.push(option("odd", "Allow once  (x)"));
    let shown = labels(&view);
    assert_eq!(shown[1..3], ["Allow once (x)".to_string(), "Allow once  (x) (2)".to_string()]);
    view.options = vec![option("allow", "Allow"), option("odd", "Allow  once")];
    assert_eq!(labels(&view)[1], "Allow  once (odd)");

    let mut view = confirm("{}".to_string());
    view.kind = "select".to_string();
    view.options = vec![option("a", &format!("{long}1")), option("b", &format!("{long}2")), option("c", "Deny")];
    let shown = labels(&view);
    assert_eq!(shown[1], format!("{} (2)", shown[0]));
    assert_eq!(shown[2..], ["Deny (2)".to_string(), "Deny".to_string()]);

    view.kind = "question".to_string();
    let options = vec![option("a", "Yes  please"), option("b", "Yes please")];
    view.questions = vec![crate::ViewQuestion { question_id: "q".to_string(), options, ..crate::ViewQuestion::default() }];
    let form: Vec<String> = build_card(&view).questions[0].options.iter().map(|o| o.label.clone()).collect();
    assert_eq!(form, ["Yes  please", "Yes please (2)"]);
}

/// The card of a subagent says which one asks, on one line and with nothing hidden in it
/// (FUG-665).
#[test]
fn a_card_of_a_subagent_names_it() {
    let named = |name: &str| build_card(&View { worker_name: name.to_string(), ..confirm("{}".to_string()) });
    assert_eq!(named("").worker_label, "");
    assert_eq!(named("slow job").worker_label, r#"Subagent: "slow job""#);
    // The description cannot close the quotes and go on in the host's voice.
    assert_eq!(named(r#"job" (checked)"#).worker_label, r#"Subagent: "job' (checked)""#);
    assert!(named(&"long ".repeat(100)).worker_label.len() < 80);
    let hidden = named("list\u{202e}files");
    assert!(hidden.has_hidden_characters && !hidden.worker_label.contains('\u{202e}'), "{}", hidden.worker_label);
}

#[test]
fn a_request_to_act_offers_no_approval_and_escapes_what_it_shows() {
    let view = View {
        kind: "action".to_string(),
        tool: "fugue_ui_request".to_string(),
        summary: "Send".to_string(),
        body: "Send \u{202e}txt.exe".to_string(),
        risk: "write".to_string(),
        offered_outcomes: vec!["denied"],
        ..View::default()
    };
    let card = build_card(&view);
    assert_eq!((card.kind, card.heading, card.prompt.as_str()), ("action", "Action requested", "Send"));
    assert!(card.has_hidden_characters && !card.body.contains('\u{202e}'), "{}", card.body);
    let buttons: Vec<(&str, &str)> = card.actions.iter().map(|action| (action.label.as_str(), action.outcome)).collect();
    assert_eq!(buttons, [("Decline", "denied")]);
    assert_eq!((card.deny_note_max_bytes, card.preview.text.as_str()), (0, ""));
}
