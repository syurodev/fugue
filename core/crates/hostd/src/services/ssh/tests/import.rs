//! `ImportCandidates` over a home directory of the test: what it reads, and what it never does.

use std::os::unix::fs::symlink;
use std::path::Path;

use rustix::fs::{mknodat, FileType, Mode, CWD};

use super::super::import::{read, Candidate, Imported, Issue};
use super::*;

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Home {
    /// An empty home with a `.ssh` directory.
    fn new() -> Self {
        static DIRS: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("fugue-ssh-home-{}-{}", std::process::id(), DIRS.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".ssh")).unwrap();
        Self(dir)
    }

    fn write(&self, relative: &str, text: impl AsRef<[u8]>) {
        let path = self.0.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn link(&self, relative: &str, target: impl AsRef<Path>) {
        symlink(target, self.0.join(relative)).unwrap();
    }

    fn import(&self) -> Imported {
        read(&self.0, "me").unwrap()
    }
}

fn aliases(found: &Imported) -> Vec<&str> {
    found.candidates.iter().map(|c| c.alias.as_str()).collect()
}

fn issues(found: &Imported) -> Vec<(u32, u32, &str)> {
    found.issues.iter().map(|i| (i.file, i.line, i.reason)).collect()
}

fn host(name: &str) -> String {
    format!("Host {name}\n")
}

#[test]
fn six_keywords_are_read_and_nothing_is_run() {
    let home = Home::new();
    let marker = home.0.join("ran");
    let command = format!("touch {}", marker.display());
    let config = format!(
        "# comment\nProxyCommand {command}\nHost prod other *.wild !no\n  HostName=host.test\n  Port 2222\n  port 3\n  User deploy\n  \
         IdentityFile \"~/keys/%u id\"\n  IdentityFile /second\n  ProxyJump me@bastion:22,second\n  ProxyCommand {command}\n  \
         LocalCommand {command}\n  PermitLocalCommand yes\n  IdentityAgent /tmp/x\nMatch exec \"{command}\"\n  HostName evil.test\n\
         Host *\n  User nobody\nHost plain\n  ProxyJump none\n"
    );
    home.write(".ssh/config", config);
    let found = home.import();
    let prod = Candidate {
        alias: "prod".to_owned(),
        host: "host.test".to_owned(),
        port: 2222,
        user: "deploy".to_owned(),
        key_path: format!("{}/keys/me id", home.0.display()),
        proxy_jump: "me@bastion:22".to_owned(),
    };
    assert_eq!(found.candidates[0], prod);
    assert_eq!(aliases(&found), ["prod", "other", "plain"]);
    assert_eq!((found.candidates[2].host.as_str(), found.candidates[2].proxy_jump.as_str()), ("plain", ""));
    // What is left out is said, by line.
    let left_out =
        [(0, 2, "proxy_command_skipped"), (0, 10, "proxy_jump_hops_skipped"), (0, 11, "proxy_command_skipped"), (0, 15, "match_skipped")];
    assert_eq!(issues(&found), left_out);
    assert!(!marker.exists(), "a command of the file ran");
}

#[test]
fn a_hostile_value_refuses_its_host_or_is_dropped() {
    let home = Home::new();
    home.write(
        ".ssh/config",
        "Host -x\nHost a\n HostName -oProxyCommand=x\nHost b\n Port 70000\nHost c\n User -l\nHost d\n IdentityFile rel\n \
         ProxyJump -J\nHost e\u{202e}\n",
    );
    let found = home.import();
    assert_eq!(aliases(&found), ["d"]);
    assert_eq!((found.candidates[0].key_path.as_str(), found.candidates[0].proxy_jump.as_str()), ("", ""));
    let reasons: Vec<_> = found.issues.iter().map(|i| (i.line, i.reason)).collect();
    let want = [(1, "invalid_host"), (2, "invalid_host"), (4, "invalid_port"), (6, "invalid_user")];
    assert_eq!(&reasons[..4], &want);
    assert_eq!(&reasons[4..], &[(8, "invalid_key_path"), (8, "invalid_proxy_jump"), (11, "invalid_name")]);
}

#[test]
fn a_missing_file_is_empty_and_an_unfit_one_is_refused() {
    let home = Home::new();
    assert!(home.import().candidates.is_empty());
    fs::remove_dir(home.0.join(".ssh")).unwrap();
    assert!(home.import().candidates.is_empty());
    home.write(".ssh", "a file");
    refused(read(&home.0, "me"), Code::SSHImportInvalid, "line 0: unreadable");
    fs::remove_file(home.0.join(".ssh")).unwrap();

    home.write(".ssh/config", "x".repeat(256 * 1024 + 1));
    refused(read(&home.0, "me"), Code::SSHImportInvalid, "line 0: file_too_large");
    home.write(".ssh/config", format!("Host a\n# {}\n", "x".repeat(4096)));
    refused(read(&home.0, "me"), Code::SSHImportInvalid, "line 2: line_too_long");
    fs::remove_file(home.0.join(".ssh/config")).unwrap();

    // A pipe does not block the host.
    mknodat(CWD, home.0.join(".ssh/config"), FileType::Fifo, Mode::RUSR | Mode::WUSR, 0).unwrap();
    refused(read(&home.0, "me"), Code::SSHImportInvalid, "line 0: not_regular_file");
    refused(read(Path::new(""), "me"), Code::Unavailable, "the home directory is unknown");
}

#[test]
fn the_main_file_may_link_into_the_home_and_nowhere_else() {
    let home = Home::new();
    home.write("dotfiles/ssh", host("linked"));
    home.link(".ssh/config", home.0.join("dotfiles/ssh"));
    assert_eq!(aliases(&home.import()), ["linked"]);
    fs::remove_file(home.0.join(".ssh/config")).unwrap();
    home.link(".ssh/config", "../dotfiles/ssh");
    assert_eq!(aliases(&home.import()), ["linked"]);

    let outside = Home::new();
    outside.write("secret", host("stolen"));
    fs::remove_file(home.0.join(".ssh/config")).unwrap();
    home.link(".ssh/config", outside.0.join("secret"));
    refused(read(&home.0, "me"), Code::SSHImportInvalid, "line 0: config_outside_home");
}

#[test]
fn includes_stay_inside_the_ssh_directory() {
    let home = Home::new();
    let outside = Home::new();
    outside.write("secret", host("stolen"));
    home.write("dotfiles/ssh", host("stolen-too"));
    home.write(".ssh/conf.d/b", host("b"));
    home.write(".ssh/conf.d/a", host("a"));
    home.write(".ssh/abs", host("abs"));
    home.write(".ssh/tilde", host("tilde"));
    home.link(".ssh/out", outside.0.join("secret"));
    home.link(".ssh/up", "../dotfiles/ssh");
    home.link(".ssh/dir", &outside.0);
    let lines = [
        "Include conf.d/*".to_owned(),
        format!("Include {}/.ssh/abs ~/.ssh/tilde", home.0.display()),
        format!("Include {}/secret", outside.0.display()),
        "Include ../dotfiles/ssh ~/dotfiles/ssh".to_owned(),
        "Include out".to_owned(),
        "Include up".to_owned(),
        "Include dir/secret".to_owned(),
        "Include dir/*".to_owned(),
        "Include a/b/c/d/e/f/g/h/i".to_owned(),
        "Include nothing".to_owned(),
    ];
    home.write(".ssh/config", lines.join("\n"));
    let found = home.import();
    assert_eq!(aliases(&found), ["a", "b", "abs", "tilde"]);
    let want = [
        (0, 3, "include_outside_ssh_dir"),
        (0, 4, "include_outside_ssh_dir"),
        (0, 4, "include_outside_ssh_dir"),
        (0, 5, "include_not_found_or_outside"),
        (0, 6, "include_not_found_or_outside"),
        (0, 7, "include_not_found_or_outside"),
        (0, 8, "include_not_found_or_outside"),
        (0, 9, "include_pattern_too_deep"),
    ];
    assert_eq!(issues(&found), want);
}

#[test]
fn includes_are_bounded() {
    let home = Home::new();
    home.write(".ssh/config", "Include self\nInclude one\n");
    home.link(".ssh/self", "config");
    home.write(".ssh/one", "Include two\n");
    home.write(".ssh/two", "Include three\n");
    home.write(".ssh/three", format!("Include four\n{}", host("three")));
    home.write(".ssh/four", host("four"));
    let found = home.import();
    assert_eq!(aliases(&found), ["three"]);
    assert_eq!(issues(&found), [(0, 1, "include_loop"), (3, 1, "include_too_deep")]);

    let home = Home::new();
    for n in 0..9 {
        home.write(&format!(".ssh/d/{n}"), host(&format!("h{n}")));
    }
    home.write(".ssh/config", "Include d/*\n");
    let found = home.import();
    assert_eq!(found.candidates.len(), 7);
    assert_eq!(issues(&found), [(0, 1, "include_file_limit"), (0, 1, "include_file_limit")]);

    let home = Home::new();
    for n in 0..65 {
        home.write(&format!(".ssh/d/{n}"), "");
    }
    home.write(".ssh/config", "Include d/*\nInclude d/1\n");
    assert_eq!(issues(&home.import()), [(0, 1, "include_match_limit"), (0, 2, "include_match_limit")]);

    // Links that multiply the matches are stopped while the pattern expands.
    let home = Home::new();
    for n in 0..129 {
        home.link(&format!(".ssh/l{n}"), ".");
    }
    home.write(".ssh/d", "");
    home.write(".ssh/config", "Include */*\nInclude d\n");
    assert_eq!(issues(&home.import()), [(0, 1, "include_match_limit"), (0, 2, "include_match_limit")]);

    // Links that list one directory again and again, with nothing to match, spend what all the
    // includes of an import may look at.
    let home = Home::new();
    for n in 0..600 {
        home.link(&format!(".ssh/l{n}"), ".");
    }
    home.write(".ssh/d", "");
    home.write(".ssh/config", "Include */none*\nInclude d\n");
    assert_eq!(issues(&home.import()), [(0, 1, "include_match_limit"), (0, 2, "include_match_limit")]);
}

#[test]
fn a_link_that_loops_does_not_walk_for_ever() {
    let home = Home::new();
    for name in ["a", "b", "c", "d"] {
        home.link(&format!(".ssh/{name}"), ".");
    }
    home.link(".ssh/me", "me");
    // Nothing matches the last part, so only the budget ends these.
    home.write(".ssh/config", format!("{}Include me\n", "Include */*/*/*/*/*/*/none\n".repeat(4)));
    let found = home.import();
    assert!(found.candidates.is_empty());
    let reasons: Vec<_> = found.issues.iter().map(|i| i.reason).collect();
    assert!(reasons.contains(&"include_match_limit"), "{reasons:?}");
    assert_eq!(found.issues.last(), Some(&Issue { file: 0, line: 5, reason: "include_match_limit" }));
}

#[test]
fn the_answer_is_bounded() {
    let home = Home::new();
    let aliases = vec!["a"; 1500].join(" ");
    home.write(".ssh/config", format!("Host {aliases}\n").repeat(4));
    let found = home.import();
    assert_eq!(found.candidates.len(), 4096);
    assert_eq!(issues(&found), [(0, 3, "too_many_hosts")]);

    home.write(".ssh/config", format!("Include {}\n", vec!["/x"; 1000].join(" ")).repeat(5));
    assert_eq!(home.import().issues.len(), 4096);
}
