//! Properties over generated lines.

#![allow(clippy::disallowed_methods)]

use std::process::Command;

use proptest::prelude::*;

use super::with_options;
use crate::{inspect, is_allowed, split};

/// Text weighted towards the characters a shell treats specially.
fn line() -> impl Strategy<Value = String> {
    let atom = prop_oneof![
        Just("'"),
        Just("\""),
        Just("\\"),
        Just("$"),
        Just("`"),
        Just("("),
        Just(")"),
        Just("{"),
        Just("}"),
        Just("#"),
        Just("<"),
        Just(">"),
        Just("&"),
        Just("|"),
        Just(";"),
        Just("\n"),
        Just(" "),
        Just("="),
        Just("*"),
        Just("~"),
        Just("!"),
        Just("ls"),
        Just("echo"),
        Just("x"),
        Just("-c"),
        Just("sh"),
        Just("if"),
        Just("."),
        Just("/"),
        Just("é"),
    ];
    prop_oneof![proptest::collection::vec(atom, 0..24).prop_map(|atoms| atoms.concat()), "\\PC{0,40}"]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 4096, failure_persistence: None, ..ProptestConfig::default() })]

    /// Whatever comes before it, a push or a removal of the home directory still asks.
    #[test]
    fn nothing_hides_a_later_command(before in line(), separator in prop_oneof![Just(" ; "), Just(" && "), Just(" || "), Just(" \n ")]) {
        with_options(&[], &["ls", "echo", "x", "git", "rm"], |options| {
            for risky in ["git push", "rm -rf ~"] {
                let text = format!("{before}{separator}{risky}");
                prop_assert!(inspect(&text, options).ask, "{text:?}");
                prop_assert!(!is_allowed(&text, options), "{text:?}");
            }
            Ok(())
        })?;
    }

    #[test]
    fn allowed_is_quiet_and_covered(text in line()) {
        with_options(&[], &["ls", "echo"], |options| {
            if is_allowed(&text, options) {
                prop_assert!(!inspect(&text, options).ask);
                let commands = split(&text).unwrap_or_default();
                prop_assert!(!commands.is_empty());
                prop_assert!(commands.iter().all(|c| c.name == "ls" || c.name == "echo"), "{text:?}");
            }
            Ok(())
        })?;
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..ProptestConfig::default() })]

    /// Where the reader accepts the arguments of a command, a real shell reads the same ones. The
    /// alphabet holds no operator, so the shell runs nothing but the function `p`.
    #[test]
    fn words_are_the_ones_a_shell_reads(rest in "[ab '\"\\\\#!^%:,@+=. /\t-]{0,24}") {
        prop_assume!(!(rest.contains('"') && rest.contains('\\')));
        let text = format!("p {rest}");
        let Some(commands) = split(&text) else { return Ok(()) };
        prop_assert_eq!(commands.len(), 1);
        let script = format!("set -f\np() {{ for a in \"$@\"; do printf '%s\\0' \"$a\"; done; }}\n{text}\n");
        let output = Command::new("bash").args(["--norc", "--noprofile", "-c", &script]).env_clear().output();
        let Ok(output) = output else { return Err(TestCaseError::fail("bash did not run")) };
        let printed = String::from_utf8_lossy(&output.stdout).into_owned();
        let shell: Vec<&str> = printed.split_terminator('\0').collect();
        prop_assert_eq!(shell, commands[0].args.iter().map(String::as_str).collect::<Vec<_>>(), "{:?}", text);
    }
}
