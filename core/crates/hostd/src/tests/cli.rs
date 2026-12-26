use super::*;

fn command(args: &[&str]) -> Option<Command> {
    parse(args.iter().map(OsString::from))
}

#[test]
fn only_the_listed_command_lines_are_taken() {
    assert_eq!(command(&["serve"]), Some(Command::Serve { app_idle_grace: false }));
    assert_eq!(command(&["serve", "--app-idle-grace"]), Some(Command::Serve { app_idle_grace: true }));
    assert_eq!(command(&["restore-backup", "one"]), Some(Command::RestoreBackup { name: Some("one".to_owned()) }));
    for refused in [
        &[][..],
        &["--app-idle-grace"],
        &["serve", "--app-idle-grace=1s"],
        &["serve", "--app-idle-grace", "extra"],
        &["serve", "serve"],
        &["restore-backup", "one", "two"],
        &["mcp-bridge"],
        &["--help"],
    ] {
        assert_eq!(command(refused), None, "{refused:?}");
    }
}

#[test]
fn a_failure_that_is_not_the_directory_or_its_schema_exits_one() {
    assert_eq!(startup_exit_code(&Error::new(Code::FailedPrecondition, "other")), 1);
}

#[test]
fn the_list_and_the_restore_say_what_to_type_next() {
    let made = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_793_613_600);
    let backup = Backup { name: "pre-rust-000001-a".to_owned(), made, bytes: (3 << 20) + 1 };
    assert_eq!(listed(&backup), format!("pre-rust-000001-a  {}  4 MB", rfc3339_utc(made)));

    let said = restored(std::path::Path::new("/d"), "pre-rust-000001-a", Some("replaced-000001-by-restore"));
    assert!(said.contains("in /d/backups/replaced-000001-by-restore"), "{said}");
    assert!(said.ends_with("fugue-hostd restore-backup replaced-000001-by-restore"), "{said}");
}

#[test]
fn the_list_says_that_a_restore_has_not_ended() {
    let dir = std::env::temp_dir().join(format!("fgc-list-{}", std::process::id()));
    let replacing = dir.join(BACKUPS_DIR).join(".replacing");
    std::fs::create_dir_all(&replacing).unwrap();
    assert_eq!(listing(&dir).unwrap(), "");

    std::fs::write(replacing.join("fugue.db"), "kept").unwrap();

    let said = listing(&dir).unwrap();
    assert!(said.starts_with("a restore has not ended"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}
