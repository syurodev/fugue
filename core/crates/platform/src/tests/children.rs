use super::{parse, Own, Stat};

fn line(state: &str, threads: u32) -> String {
    format!("41 (a) b) (c) {state} 7 41 41 0 -1 4194560 0 0 0 0 0 0 0 0 20 0 {threads} 0 1234 0 0")
}

#[test]
fn a_stat_line_is_read_behind_the_command_name() {
    assert_eq!(parse(&line("S", 1)), Some(Stat { ppid: 7, start: 1234, zombie: false }));
    assert!(parse(&line("Z", 1)).unwrap().zombie);
    assert!(!parse(&line("Z", 2)).unwrap().zombie, "only the main thread ended");
    assert_eq!(parse("41 (cat"), None);
}

/// A number that was given out again is not the child that was listed.
#[test]
fn a_listed_child_is_known_by_its_number_and_its_start() {
    let mut own = Own::default();
    own.add(10, 500);
    own.add(11, 0);
    assert!(own.holds(10, 500));
    assert!(!own.holds(10, 501));
    assert!(own.holds(11, 999), "an unknown start keeps the number");
    assert!(!own.holds(12, 500));
    own.prune(|pid| (pid == 10).then_some(501));
    assert!(!own.holds(10, 500), "the number is another process's now");
    assert!(!own.holds(11, 999), "gone");
}
