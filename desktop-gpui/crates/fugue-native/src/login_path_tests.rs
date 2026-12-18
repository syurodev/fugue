//! Tests of the login-shell PATH rules and of the shell runner's bounds (FUG-398).

use super::*;

fn deps<'a>(
    out: &'a dyn Fn(&str, &[String]) -> Option<String>,
    exists: &'a dyn Fn(&str) -> bool,
    inherited: Option<&'a str>,
) -> PathDeps<'a> {
    PathDeps { linux: true, shell_env: Some("/bin/zsh"), inherited, home: "/home/me", run_shell: out, dir_exists: exists }
}

/// A shell that answers with whatever sentinels the script names.
fn echoing(path: &'static str) -> impl Fn(&str, &[String]) -> Option<String> {
    move |_, args| {
        let script = args.last()?;
        let open = script.split('"').nth(1)?.split("${PATH}").next()?.to_owned();
        let close = script.split("${PATH}").nth(1)?.trim_end_matches('"').to_owned();
        Some(format!("noise\n{open}{path}{close}\nmore noise"))
    }
}

#[test]
fn the_shell_is_the_users_when_absolute() {
    assert_eq!(pick_shell(Some("/usr/bin/fish"), true), "/usr/bin/fish");
    assert_eq!(pick_shell(Some("zsh"), true), "/bin/sh");
    assert_eq!(pick_shell(Some(""), false), "/bin/zsh");
    assert_eq!(pick_shell(None, true), "/bin/sh");
    assert_eq!(pick_shell(Some("/bin/a\0b"), true), "/bin/sh");
}

#[test]
fn fish_gets_its_own_script() {
    assert!(build_path_script("/usr/bin/fish", "O", "C").contains("string join"));
    assert_eq!(build_path_script("/bin/zsh", "O", "C"), "printf '%s' \"O${PATH}C\"");
}

#[test]
fn the_sentinels_cut_out_the_path() {
    assert_eq!(parse_sentinel_output("junk O/a:/bC tail", "O", "C"), Some("/a:/b"));
    assert_eq!(parse_sentinel_output("junk O/a", "O", "C"), None);
    assert_eq!(parse_sentinel_output("junk", "O", "C"), None);
    assert_eq!(parse_sentinel_output("OC", "O", "C"), Some(""));
}

#[test]
fn a_merge_keeps_the_first_and_drops_unsafe_entries() {
    let lists = vec![
        vec!["/a".to_owned(), "".into(), ".".into(), "rel/dir".into(), "/b\nx".into(), "/c\0".into()],
        vec!["/b".to_owned(), "/a".into(), "/d".into()],
    ];
    assert_eq!(merge_path_lists(&lists), vec!["/a", "/b", "/d"]);
}

#[test]
fn the_login_shell_comes_first_then_inherited_then_known_dirs_that_exist() {
    let shell = echoing("/home/me/.local/bin:/usr/bin");
    let exists = |d: &str| d == "/snap/bin" || d == "/home/me/.local/bin";
    let got = resolve_with(&deps(&shell, &exists, Some("/usr/bin:/bin")));
    assert_eq!(got.as_deref(), Some("/home/me/.local/bin:/usr/bin:/bin:/snap/bin"));
}

#[test]
fn a_failing_shell_falls_back_to_the_inherited_path() {
    let shell = |_: &str, _: &[String]| None;
    let none = |_: &str| false;
    assert_eq!(resolve_with(&deps(&shell, &none, Some("/usr/bin:/bin"))).as_deref(), Some("/usr/bin:/bin"));
    assert_eq!(resolve_with(&deps(&shell, &none, None)), None);
}

#[test]
fn a_shell_that_prints_no_sentinels_is_ignored() {
    let shell = |_: &str, _: &[String]| Some("/evil/bin".to_owned());
    let none = |_: &str| false;
    assert_eq!(resolve_with(&deps(&shell, &none, Some("/bin"))).as_deref(), Some("/bin"));
}

#[test]
fn macos_known_dirs_differ() {
    assert_eq!(well_known_dirs(false, "/Users/me"), vec!["/opt/homebrew/bin", "/usr/local/bin", "/Users/me/.local/bin"]);
}

#[test]
fn the_real_shell_runner_reads_stdout_and_stops_a_runaway() {
    let ok = run_shell("/bin/sh", &["-c".into(), "printf hello".into()]);
    assert_eq!(ok.as_deref(), Some("hello"));
    assert_eq!(run_shell("/bin/sh", &["-c".into(), "exit 3".into()]), None);
    assert_eq!(run_shell("/nonexistent/shell", &[]), None);
    let flood = run_shell("/bin/sh", &["-c".into(), "yes aaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()]);
    assert_eq!(flood, None);
}

#[test]
fn a_background_child_holding_the_pipe_does_not_stall_the_probe() {
    let started = Instant::now();
    let out = run_shell("/bin/sh", &["-c".into(), "sleep 30 & printf done".into()]);
    assert_eq!(out.as_deref(), Some("done"));
    assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
}

#[test]
fn a_shell_that_never_ends_is_stopped_at_the_timeout() {
    let started = Instant::now();
    assert_eq!(run_shell("/bin/sh", &["-c".into(), "sleep 30".into()]), None);
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
}

#[test]
fn invalid_utf8_from_the_shell_is_read_lossily() {
    let out = run_shell("/bin/sh", &["-c".into(), r"printf 'a\377b'".into()]);
    assert_eq!(out.as_deref(), Some("a\u{fffd}b"));
}
