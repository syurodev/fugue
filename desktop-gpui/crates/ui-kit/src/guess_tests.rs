use super::language;

#[test]
fn shell_commands_are_bash() {
    for code in [
        "cd /home/me/app/demo\npython3 demo.py https://example.com",
        "git status",
        "cargo test --locked",
        "# build it first\nmake build\n./run.sh --port 8080",
        "$ npm install\n$ npm run dev",
        "RUST_LOG=debug cargo run",
        "docker run --rm \\\n    -p 80:80 \\\n    demo/image",
        "mkdir demo\ncd demo\ngit init\necho \"hello to the world\" > a.txt",
        "ls",
        "sudo apt-get install ripgrep",
    ] {
        assert_eq!(language(code), Some("bash"), "{code}");
    }
}

#[test]
fn structured_text_is_named() {
    for (code, tag) in [
        ("{\n  \"name\": \"demo\",\n  \"ok\": true\n}", "json"),
        ("[{\"id\": 1}]", "json"),
        ("<?xml version=\"1.0\"?>\n<a/>", "xml"),
        ("<!DOCTYPE html>\n<html></html>", "html"),
        ("<div class=\"x\">\n  <p>Hi</p>\n</div>", "html"),
        ("<h1>Title</h1>", "html"),
        ("<li>one</li>\n<li>two</li>", "html"),
        ("<br />", "html"),
        ("<img src=\"a.png\" />", "html"),
        ("<input type=\"text\" />", "html"),
        ("<label>Name</label>", "html"),
        ("<style>\n  a { color: red }\n</style>", "html"),
        ("<script>\n  run()\n</script>", "html"),
        ("<pre>\n x\n</pre>", "html"),
        ("SELECT id, name\nFROM users\nWHERE id = 1;", "sql"),
        ("select 1 from t;", "sql"),
        ("CREATE TABLE t (\n  id int\n)", "sql"),
        ("server:\n  port: 80\n  hosts:\n    - a\n    - b", "yaml"),
        ("---\nname: demo\nversion: 2", "yaml"),
        ("apiVersion: v1\nkind: Pod\nmetadata:\n  name: demo", "yaml"),
        ("diff --git a/x b/x\nindex 1..2 100644", "diff"),
        ("@@ -1,2 +1,3 @@\n a\n+b", "diff"),
        ("--- a/x\n+++ b/x\n@@ -1 +1 @@", "diff"),
    ] {
        assert_eq!(language(code), Some(tag), "{code}");
    }
}

#[test]
fn what_is_not_plainly_a_language_stays_without_one() {
    for code in [
        "",
        "Make sure the tests pass before you merge.",
        "make sure it works",
        "go to the settings page",
        "find the file and open it",
        "cat is an animal",
        "git is a version control system",
        "source of truth",
        "touch base tomorrow",
        "Select a file from the menu",
        "Update the config and set the port",
        "2026-12-31 10:00:00 INFO server started on port 80",
        "[INFO] Building demo 1.0\n[INFO] BUILD SUCCESS",
        "error: could not compile `demo`\n  --> src/main.rs:3:5",
        "| name | age |\n|------|-----|\n| a    | 1   |",
        "src/\n├── main.rs\n└── lib.rs",
        "src/\n  main.rs\n  lib.rs",
        "$ cargo test\nrunning 3 tests\ntest result: ok",
        "On branch main\nnothing to commit, working tree clean",
        "total 8\ndrwxr-xr-x 2 me me 4096 Dec 31 10:00 demo",
        "Name: demo\nStatus: active",
        "Filesystem:\n  Size: 10G",
        "npm ERR! code ENOENT",
        "Traceback (most recent call last):\n  File \"a.py\", line 1",
        "cd /tmp\nthis removes everything",
        "[1]",
        "1 + 1 = 2",
        "- one\n- two",
        "<T> is a type parameter",
        "<project>\n  <name>demo</name>\n</project>",
        "<Button onClick={save}>Save</Button>",
        "<Button onClick={save} />",
        "<name>demo</name>",
        "python3 is installed",
    ] {
        assert_eq!(language(code), None, "{code}");
    }
}

#[test]
fn only_a_bounded_part_is_read() {
    let long = "ls -la\n".repeat(10_000);
    assert_eq!(language(&long), Some("bash"));
    assert_eq!(language(&format!("{long}not a command at all")), Some("bash"), "what is past the bound is not read");
    let json = format!("{{\"a\": \"{}\"}}", "x".repeat(20_000));
    assert_eq!(language(&json), None, "a document that cannot be read whole is not judged");
}

#[test]
fn what_a_review_saw_named_wrongly_has_no_name() {
    for code in [
        "git push failed again",
        "docker build failed",
        "python 3.12 required",
        "git version 2.43.0",
        "go version go1.22.0 linux/amd64",
        "node 20.11.0\nnpm 10.2.4",
        "make sure config.yaml exists",
        "git push bị lỗi",
        "docker compose chưa chạy",
        "git chưa được cài trong /usr/bin",
        "export * from \"./types\";",
        "node = node.next",
        "go s.serve(listener)",
        "source = \"hashicorp/aws\"",
        "make build    Build all",
        "Update the config, then set the port;",
        "Delete from the list every old entry;",
        "Select tất cả các dòng from bảng;",
        "<https://example.com/>",
    ] {
        assert_eq!(language(code), None, "{code}");
    }
}
