//! The words of the screens for a host start that did not work: "data directory in use" (exit code 8) and "store
//! unsupported" (exit code 9), plus the other ways a start ends. Plain text, no GPUI, so the wording is tested alone.

use fugue_native::{Refusal, StartError};

/// What a failed start says: a title, lines under it, and whether Retry makes sense.
pub struct Words {
    pub title: &'static str,
    pub lines: Vec<String>,
    pub icon: Icon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Lock,
    Database,
    Alert,
}

pub fn words(err: &StartError) -> Words {
    match err {
        StartError::Refused(Refusal::DataDirInUse) => Words {
            title: "The Fugue data directory is in use",
            lines: vec![
                "Another Fugue host or app holds this data directory, and it is not answering.".into(),
                // It may be a host still copying the database before its first start: closing it helps nobody.
                "If it may still be starting, wait, then Retry. Else close it, then Retry. Nothing was changed.".into(),
            ],
            icon: Icon::Lock,
        },
        StartError::Refused(Refusal::StoreUnsupported) => Words {
            title: "This data needs a newer Fugue",
            lines: vec![
                "The data directory was written by a newer version, so this host cannot open it.".into(),
                "Update Fugue and try again. Nothing was changed.".into(),
            ],
            icon: Icon::Database,
        },
        StartError::Refused(Refusal::Exited(code)) => Words {
            title: "The Fugue host stopped",
            lines: vec![
                format!("It exited with code {code} before it was ready."),
                "Its log is in the logs folder of the data directory.".into(),
            ],
            icon: Icon::Alert,
        },
        StartError::Timeout => Words {
            title: "The Fugue host did not start in time",
            lines: vec!["It was started but did not answer in time.".into(), "Its log is in the logs folder of the data directory.".into()],
            icon: Icon::Alert,
        },
        StartError::MissingExecutable(path) => {
            // `task run` builds the Rust host only; the Go host is built on its own.
            let task = if path.file_name().is_some_and(|name| name == "fugue-hostd") {
                "task run"
            } else {
                "task build && SYNX_FUGUE_HOST_IMPL=go task run"
            };
            Words {
                title: "The Fugue host program is missing",
                lines: vec![
                    format!("There is no {}.", path.display()),
                    format!("In a copy of the repository, this builds it and starts Fugue: {task}"),
                ],
                icon: Icon::Alert,
            }
        }
        StartError::UnsafeExecutable(why) => Words {
            title: "The Fugue host program is not safe to run",
            lines: vec![format!("{}.", capitalize(why)), "Nothing was started.".into()],
            icon: Icon::Alert,
        },
        StartError::Untrusted(why) => Words {
            title: "The Fugue data directory is not trusted",
            lines: vec![format!("{}.", capitalize(why)), "Nothing was started.".into()],
            icon: Icon::Alert,
        },
        StartError::Spawn(why) => {
            Words { title: "The Fugue host could not be started", lines: vec![format!("{}.", capitalize(why))], icon: Icon::Alert }
        }
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_8_and_9_have_their_own_screens() {
        let in_use = words(&StartError::Refused(Refusal::DataDirInUse));
        let unsupported = words(&StartError::Refused(Refusal::StoreUnsupported));
        assert_eq!(in_use.icon, Icon::Lock);
        assert_eq!(unsupported.icon, Icon::Database);
        assert_ne!(in_use.title, unsupported.title);
        assert!(in_use.title.contains("in use"));
        assert!(unsupported.title.contains("newer"));
    }

    #[test]
    fn every_failure_has_a_title_and_a_line() {
        let all = [
            StartError::Refused(Refusal::Exited(3)),
            StartError::Timeout,
            StartError::MissingExecutable("/repo/bin/fugue-hostd".into()),
            StartError::UnsafeExecutable("writable by others".into()),
            StartError::Untrusted("x".into()),
            StartError::Spawn("permission denied".into()),
        ];
        for err in all {
            let w = words(&err);
            assert!(!w.title.is_empty() && !w.lines.is_empty(), "{err:?}");
        }
        assert!(words(&StartError::Refused(Refusal::Exited(3))).lines[0].contains('3'));
    }

    #[test]
    fn a_missing_host_names_the_command_that_builds_it() {
        for (path, command) in
            [("/repo/bin/fugue", "task build && SYNX_FUGUE_HOST_IMPL=go task run"), ("/repo/bin/fugue-hostd", ": task run")]
        {
            let lines = words(&StartError::MissingExecutable(path.into())).lines;
            assert!(lines[0].contains(path) && lines[1].ends_with(command), "{lines:?}");
        }
    }

    #[test]
    fn a_held_directory_does_not_only_say_to_close_the_other() {
        let lines = words(&StartError::Refused(Refusal::DataDirInUse)).lines.join(" ");
        assert!(lines.contains("wait, then Retry"), "{lines}");
    }
}
