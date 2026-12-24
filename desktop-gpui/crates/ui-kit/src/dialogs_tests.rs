use super::*;

#[test]
fn chosen_cancelled_and_failed_are_told_apart() {
    assert_eq!(answer::<u8, (), ()>(Ok(Ok(Some(1)))), Dialog::Chosen(1));
    assert_eq!(answer::<u8, (), ()>(Ok(Ok(None))), Dialog::Cancelled);
    assert_eq!(answer::<u8, (), ()>(Ok(Err(()))), Dialog::Failed);
    assert_eq!(answer::<u8, (), ()>(Err(())), Dialog::Failed, "the platform dropped the channel");
}

#[test]
fn an_empty_choice_is_a_failure_not_a_cancel() {
    assert_eq!(some_paths(Dialog::Chosen(Vec::new())), Dialog::Failed);
    assert_eq!(some_paths(Dialog::Cancelled), Dialog::Cancelled);
}

#[test]
fn a_kind_offers_files_or_folders_never_both() {
    let file = prompt_options(PickOptions::default());
    assert!(file.files && !file.directories && !file.multiple);
    let folders = prompt_options(PickOptions { kind: PickKind::Folder, multiple: true, accept_label: None });
    assert!(!folders.files && folders.directories && folders.multiple);
}

#[test]
fn a_suggested_name_is_a_bare_file_name() {
    assert_eq!(bare_name("export.csv"), Some("export.csv"));
    for bad in ["", ".", "..", "a/b", "../x", "a\\b", "a\nb", "a\0b"] {
        assert_eq!(bare_name(bad), None, "{bad:?}");
    }
}

#[test]
fn debug_never_shows_the_path() {
    assert_eq!(format!("{:?}", Dialog::Chosen(PathBuf::from("/secret/place"))), "Chosen");
}
