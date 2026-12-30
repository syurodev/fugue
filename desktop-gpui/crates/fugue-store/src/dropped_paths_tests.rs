use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use std::path::PathBuf;

use fugue_hostlink::PathRef;
use gpui::ImageFormat;

use super::*;
use crate::attach_read::tests::Scratch;

/// One gesture as it was looked at: what is attached, the references and the first path left out.
struct Sorted {
    chips: Vec<String>,
    refs: Vec<PathRef>,
    refused: Option<String>,
}

fn sort(picked: Vec<Picked>) -> Sorted {
    let mut sorted = Sorted { chips: Vec::new(), refs: Vec::new(), refused: None };
    for file in look(picked).files {
        match file {
            Ok(Offered { source: FileSource::Named(r), .. }) => sorted.refs.push(r),
            Ok(o) => sorted.chips.push(o.name),
            Err(why) => {
                sorted.refused.get_or_insert(why);
            }
        }
    }
    sorted
}

fn lines(sorted: &Sorted) -> Vec<String> {
    sorted.refs.iter().map(|r| r.line.clone()).collect()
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
    assert_eq!(sorted.chips, ["shot.PNG", "a.pdf", "image.png"]);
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
    assert!(sorted.refs[0].folder && sorted.refs[0].size == 0);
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
    for bad in ["/w/a\nb.txt", "/w/a\tb", "/w/a\u{202e}gpj.txt", "/w/a\u{200b}b", "/w/a\u{feff}", "/d\u{2066}/x.txt"] {
        let sorted = sort(vec![Picked::Path(bad.into()), Picked::Path(ok.clone())]);
        assert_eq!(lines(&sorted), [as_written(ok.clone())], "{bad:?}");
        let why = sorted.refused.unwrap();
        assert!(why.contains("hidden or control characters") && !why.chars().any(hidden), "{why:?}");
    }
    let raw = PathBuf::from(OsStr::from_bytes(b"/w/\xff.txt"));
    let sorted = sort(vec![Picked::Path(raw)]);
    assert!(sorted.refs.is_empty() && sorted.refused.unwrap().contains("not valid UTF-8"));
    // An emoji keeps its own selector, and a Persian name or a joined emoji its joiner.
    let kept = ["\u{2764}\u{fe0f}.txt", "می\u{200c}خواهم.txt", "\u{1f468}\u{200d}\u{1f4bb}.md"];
    let sorted = sort(scratch.picked(&kept));
    assert_eq!((sorted.refs.len(), sorted.refused), (3, None));
}

#[test]
fn a_reference_has_the_path_as_it_is_the_size_of_a_file_and_no_content() {
    let scratch = Scratch::new();
    let file = scratch.file("CoreBS developer portal.md", b"12345");
    let looked = look(vec![Picked::Path(file.clone())]);
    let Some(Ok(Offered { name, size, source: FileSource::Named(r), .. })) = looked.files.into_iter().next() else {
        panic!("not named");
    };
    assert_eq!((name.as_str(), size, r.size, r.folder), ("CoreBS developer portal.md", 5, 5, false));
    assert_eq!(r.path, file.display().to_string());
}

#[test]
fn a_path_that_is_not_absolute_is_refused() {
    let sorted = sort(vec![Picked::Path("notes.md".into())]);
    assert!(sorted.refs.is_empty() && sorted.refused.unwrap().contains("no full path"));
}

#[test]
fn a_name_the_host_would_refuse_is_left_out_at_the_drop_and_a_name_of_spaces_goes_as_it_is() {
    let scratch = Scratch::new();
    let sorted = sort(scratch.picked(&["build@"]));
    assert!(sorted.refs.is_empty());
    assert!(sorted.refused.unwrap().starts_with("\"build@\" was not added"));
    scratch.file("   ", b"x");
    let looked = look(vec![Picked::Path(scratch.0.join("   "))]).files.remove(0).unwrap();
    assert_eq!(looked.name, "   ");
}
