use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use std::path::PathBuf;

use gpui::ImageFormat;

use super::*;

fn paths(names: &[&str]) -> Vec<Picked> {
    names.iter().map(|n| Picked::Path(PathBuf::from(n))).collect()
}

fn chip_names(sorted: &Sorted) -> Vec<String> {
    let name = |p: &Picked| match p {
        Picked::Path(path) => file_name(path),
        Picked::Image { .. } => "clipboard".to_owned(),
    };
    sorted.chips.iter().map(name).collect()
}

#[test]
fn images_and_pdfs_are_attached_and_the_rest_is_named_in_order() {
    // None of these exists: a path is written without looking at the file.
    let mut picked = paths(&["/w/page.html", "/w/shot.PNG", "/w/notes", "/w/a.pdf", "/w/b.svg", "/w/big.log"]);
    picked.push(Picked::Image { format: ImageFormat::Png, bytes: vec![1] });
    let sorted = sort(picked);
    assert_eq!(sorted.paths.as_deref(), Some("/w/page.html\n/w/notes\n/w/b.svg\n/w/big.log"));
    assert_eq!(chip_names(&sorted), ["shot.PNG", "a.pdf", "clipboard"]);
    assert_eq!(sorted.refused, None);
}

#[test]
fn a_folder_is_named_even_when_it_is_called_like_an_image() {
    let dir = std::env::temp_dir().join(format!("fugue-dropped-{}.png", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sorted = sort(vec![Picked::Path(dir.clone())]);
    std::fs::remove_dir(&dir).unwrap();
    assert!(sorted.chips.is_empty());
    assert_eq!(sorted.paths.as_deref(), dir.to_str());
}

#[test]
fn a_path_is_quoted_only_when_it_could_be_read_as_more_than_one() {
    for (path, want) in [
        ("/home/u/Tài-liệu/a_b+c,d@e%f=g:h~.txt", "/home/u/Tài-liệu/a_b+c,d@e%f=g:h~.txt"),
        ("/w/my file.txt", "'/w/my file.txt'"),
        ("/w/a\u{202f}PM.txt", "'/w/a\u{202f}PM.txt'"),
        ("/w/say \"hi\".txt", "'/w/say \"hi\".txt'"),
        ("/w/$(x);`y`.txt", "'/w/$(x);`y`.txt'"),
        ("/w/it's.txt", "\"/w/it's.txt\""),
        ("/w/it's \"$a\" `b` \\c", "\"/w/it's \\\"\\$a\\\" \\`b\\` \\\\c\""),
    ] {
        assert_eq!(quoted(path), want, "{path}");
    }
}

#[test]
fn a_path_that_would_not_show_as_itself_is_refused_and_the_others_still_go() {
    for bad in ["/w/a\nb.txt", "/w/a\tb", "/w/a\u{202e}gpj.txt", "/w/a\u{200b}b", "/w/a\u{feff}", "/d\u{2066}/x.txt", "/w/a\u{200d}b"] {
        let sorted = sort(paths(&[bad, "/w/ok.txt"]));
        assert_eq!(sorted.paths.as_deref(), Some("/w/ok.txt"), "{bad:?}");
        let why = sorted.refused.unwrap();
        assert!(why.contains("hidden or control characters") && !why.chars().any(hidden), "{why:?}");
    }
    let raw = PathBuf::from(OsStr::from_bytes(b"/w/\xff.txt"));
    let sorted = sort(vec![Picked::Path(raw)]);
    assert!(sorted.paths.is_none() && sorted.refused.unwrap().contains("not valid UTF-8"));
    // An emoji keeps its own selector.
    assert_eq!(sort(paths(&["/w/\u{2764}\u{fe0f}.txt"])).refused, None);
}

#[test]
fn paths_stand_apart_from_the_words_around_them() {
    let at = |value: &str, from, to| spaced_paths(value, from..to, "/p");
    assert_eq!(at("", 0, 0), "/p ");
    assert_eq!(at("read", 4, 4), " /p ");
    assert_eq!(at("read ", 5, 5), "/p ");
    assert_eq!(at("read\nthen", 4, 4), " /p");
    assert_eq!(at("readthis", 4, 4), " /p ");
    // A selection is replaced, so its neighbours are what counts.
    assert_eq!(at("see XX now", 4, 6), "/p");
    assert_eq!(at("xem chỗ", 3, 3), " /p");
}

#[test]
fn late_paths_go_to_their_own_draft_once() {
    let mut late = LatePaths::default();
    late.hold("s1", "/a");
    late.hold("s1", "/b");
    late.hold("draft:w", "/c");
    assert_eq!(late.take("s2"), None);
    assert_eq!(late.take("s1").as_deref(), Some("/a\n/b"));
    assert_eq!(late.take("s1"), None);
    assert_eq!(late.take("draft:w").as_deref(), Some("/c"));
}
