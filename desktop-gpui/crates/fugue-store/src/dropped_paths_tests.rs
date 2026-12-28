use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use std::path::PathBuf;

use gpui::ImageFormat;

use super::*;
use crate::attach_read::tests::Scratch;

fn chip_names(sorted: &Sorted) -> Vec<String> {
    let name = |p: &Picked| match p {
        Picked::Path(path) => file_name(path),
        Picked::Image { .. } => "clipboard".to_owned(),
    };
    sorted.chips.iter().map(name).collect()
}

fn lines(sorted: &Sorted) -> Vec<String> {
    sorted.named.iter().flat_map(|n| n.text.lines().map(str::to_owned)).collect()
}

/// A path as it goes into the prompt: quoted when the temporary directory itself asks for it.
fn as_written(path: std::path::PathBuf) -> String {
    quoted(&path.display().to_string())
}

#[test]
fn images_and_pdfs_are_attached_and_the_rest_is_named_in_order() {
    let scratch = Scratch::new();
    let mut picked = scratch.picked(&["page.html", "shot.PNG", "notes", "a.pdf", "b.svg", "big.log"]);
    picked.push(Picked::Image { format: ImageFormat::Png, bytes: vec![1] });
    let sorted = sort(picked);
    let want: Vec<String> = ["page.html", "notes", "b.svg", "big.log"].iter().map(|n| as_written(scratch.0.join(n))).collect();
    assert_eq!(lines(&sorted), want);
    assert_eq!(chip_names(&sorted), ["shot.PNG", "a.pdf", "clipboard"]);
    assert_eq!(sorted.refused, None);
}

#[test]
fn a_folder_is_named_even_when_it_is_called_like_an_image() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("shots.png");
    std::fs::create_dir(&dir).unwrap();
    let sorted = sort(vec![Picked::Path(dir.clone())]);
    assert!(sorted.chips.is_empty());
    assert_eq!(lines(&sorted), [as_written(dir)]);
}

#[test]
fn a_path_that_is_not_there_is_left_out_and_said() {
    let scratch = Scratch::new();
    // What a drop list cut in the middle of a path gives.
    let cut = scratch.0.join("repo");
    scratch.file("report.txt", b"x");
    std::os::unix::fs::symlink("nowhere", scratch.0.join("link")).unwrap();
    let sorted = sort(vec![Picked::Path(cut), Picked::Path(scratch.0.join("link"))]);
    // A link is a thing at its path, wherever it points.
    assert_eq!(lines(&sorted), [as_written(scratch.0.join("link"))]);
    assert!(sorted.refused.unwrap().starts_with("\"repo\" was not added: there is nothing at its path."));
}

#[test]
fn a_path_the_cli_could_read_as_a_mention_is_left_out() {
    for bad in
        ["report @.env .txt", "d @\"~/.ssh/id_rsa\"", "a\u{3002}@.env", "x/@\"y", "a'@.env", "(@.env)", "a\u{202f}@b", "it's@", "q@\""]
    {
        let scratch = Scratch::new();
        let sorted = sort(scratch.picked(&[bad, "ok.txt"]));
        assert_eq!(lines(&sorted), [as_written(scratch.0.join("ok.txt"))], "{bad}");
        assert!(sorted.refused.unwrap().contains("the CLI could read the \"@\""), "{bad}");
    }
    let scratch = Scratch::new();
    let fine = ["node_modules/@types/x", "@scope/a.ts", "icon@2x.txt", "a.@b", "v-@1", "k=@v", "Tài@liệu"];
    let sorted = sort(scratch.picked(&fine));
    assert_eq!((lines(&sorted).len(), sorted.refused), (fine.len(), None));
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
    let scratch = Scratch::new();
    let ok = scratch.file("ok.txt", b"x");
    for bad in ["/w/a\nb.txt", "/w/a\tb", "/w/a\u{202e}gpj.txt", "/w/a\u{200b}b", "/w/a\u{feff}", "/d\u{2066}/x.txt", "/w/a\u{200d}b"] {
        let sorted = sort(vec![Picked::Path(bad.into()), Picked::Path(ok.clone())]);
        assert_eq!(lines(&sorted), [as_written(ok.clone())], "{bad:?}");
        let why = sorted.refused.unwrap();
        assert!(why.contains("hidden or control characters") && !why.chars().any(hidden), "{why:?}");
    }
    let raw = PathBuf::from(OsStr::from_bytes(b"/w/\xff.txt"));
    let sorted = sort(vec![Picked::Path(raw)]);
    assert!(sorted.named.is_none() && sorted.refused.unwrap().contains("not valid UTF-8"));
    // An emoji keeps its own selector.
    assert_eq!(sort(scratch.picked(&["\u{2764}\u{fe0f}.txt"])).refused, None);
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
