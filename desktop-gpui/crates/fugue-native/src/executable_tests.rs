//! Tests of the host executable checks (FUG-398).

use std::collections::HashMap;

use super::*;

const ME: u32 = 1000;
const MY_GROUP: u32 = 1000;

struct Fake {
    files: HashMap<PathBuf, FileStat>,
    group: Option<u32>,
    darwin: bool,
}

impl Fake {
    fn new() -> Self {
        let mut files = HashMap::new();
        for d in ["/", "/home", "/home/me", "/home/me/app"] {
            files.insert(
                PathBuf::from(d),
                FileStat { uid: if d == "/" || d == "/home" { 0 } else { ME }, gid: MY_GROUP, mode: S_IFDIR | 0o755 },
            );
        }
        files.insert(PathBuf::from("/home/me/app/fugue"), FileStat { uid: ME, gid: MY_GROUP, mode: S_IFREG | 0o755 });
        Self { files, group: Some(MY_GROUP), darwin: false }
    }
    fn set(&mut self, path: &str, uid: u32, gid: u32, mode: u32) {
        self.files.insert(PathBuf::from(path), FileStat { uid, gid, mode });
    }
}

impl TrustEnv for Fake {
    fn supported(&self) -> bool {
        true
    }
    fn uid(&self) -> u32 {
        ME
    }
    fn darwin(&self) -> bool {
        self.darwin
    }
    fn trusted_group(&self) -> Option<u32> {
        self.group
    }
    fn lstat(&self, path: &Path) -> io::Result<FileStat> {
        self.files.get(path).copied().ok_or_else(|| io::ErrorKind::NotFound.into())
    }
    fn realpath(&self, path: &Path) -> io::Result<PathBuf> {
        Ok(path.to_path_buf())
    }
}

fn check(env: &Fake) -> Result<(), StartError> {
    validate_with(Path::new("/home/me/app/fugue"), env)
}

#[test]
fn a_private_binary_in_a_private_tree_passes() {
    assert_eq!(check(&Fake::new()), Ok(()));
}

#[test]
fn a_missing_binary_fails() {
    let mut env = Fake::new();
    env.files.remove(Path::new("/home/me/app/fugue"));
    assert_eq!(check(&env), Err(StartError::MissingExecutable(PathBuf::from("/home/me/app/fugue"))));
}

#[test]
fn a_symlinked_binary_or_directory_fails() {
    let mut env = Fake::new();
    env.set("/home/me/app/fugue", ME, MY_GROUP, S_IFLNK | 0o777);
    assert!(check(&env).is_err());
    let mut env = Fake::new();
    env.set("/home/me/app", ME, MY_GROUP, S_IFLNK | 0o755);
    assert!(check(&env).is_err());
}

#[test]
fn another_owner_fails_but_root_passes() {
    let mut env = Fake::new();
    env.set("/home/me/app/fugue", 2000, MY_GROUP, S_IFREG | 0o755);
    assert!(check(&env).is_err());
    env.set("/home/me/app/fugue", 0, 0, S_IFREG | 0o755);
    assert_eq!(check(&env), Ok(()));
}

#[test]
fn a_binary_that_is_not_a_regular_executable_fails() {
    let mut env = Fake::new();
    env.set("/home/me/app/fugue", ME, MY_GROUP, S_IFREG | 0o644);
    assert!(check(&env).is_err());
    env.set("/home/me/app/fugue", ME, MY_GROUP, S_IFDIR | 0o755);
    assert!(check(&env).is_err());
}

#[test]
fn world_writable_binary_or_directory_fails_with_the_fix() {
    let mut env = Fake::new();
    env.set("/home/me/app/fugue", ME, MY_GROUP, S_IFREG | 0o757);
    let Err(StartError::UnsafeExecutable(text)) = check(&env) else { panic!("expected a refusal") };
    assert!(text.contains("chmod 755"), "{text}");
    let mut env = Fake::new();
    env.set("/home/me/app", ME, MY_GROUP, S_IFDIR | 0o777);
    assert!(check(&env).is_err());
}

#[test]
fn group_write_is_safe_only_on_the_users_private_group() {
    let mut env = Fake::new();
    env.set("/home/me/app/fugue", ME, MY_GROUP, S_IFREG | 0o775);
    assert_eq!(check(&env), Ok(()), "own private group");
    env.group = None;
    assert!(check(&env).is_err(), "no private group");
    env.group = Some(MY_GROUP);
    env.set("/home/me/app/fugue", ME, 50, S_IFREG | 0o775);
    assert!(check(&env).is_err(), "someone else's group");
}

#[test]
fn a_writable_ancestor_needs_the_sticky_bit() {
    let mut env = Fake::new();
    env.set("/home", 0, 0, S_IFDIR | 0o777);
    assert!(check(&env).is_err());
    env.set("/home", 0, 0, S_IFDIR | 0o777 | MODE_STICKY);
    assert_eq!(check(&env), Ok(()));
}

#[test]
fn an_ancestor_of_another_user_fails() {
    let mut env = Fake::new();
    env.set("/home/me", 2000, MY_GROUP, S_IFDIR | 0o755);
    assert!(check(&env).is_err());
}

#[test]
fn the_darwin_admin_group_is_trusted_on_ancestors_only() {
    let mut env = Fake::new();
    env.darwin = true;
    env.set("/home", 0, 80, S_IFDIR | 0o775);
    assert_eq!(check(&env), Ok(()));
    env.darwin = false;
    assert!(check(&env).is_err());
    let mut env = Fake::new();
    env.darwin = true;
    env.set("/home/me/app", 0, 80, S_IFDIR | 0o775);
    assert!(check(&env).is_err(), "the binary's own directory gets no admin exemption");
}

#[test]
fn a_relative_path_is_refused() {
    assert!(validate_with(Path::new("bin/fugue"), &Fake::new()).is_err());
}

#[test]
fn the_private_group_rule_reads_the_member_list() {
    let me = "me:x:1000:";
    assert_eq!(trusted_group_from(me, "me", 1000), Some(1000));
    assert_eq!(trusted_group_from("me:x:1000:me", "me", 1000), Some(1000));
    assert_eq!(trusted_group_from("me:x:1000: me ,,", "me", 1000), Some(1000));
    assert_eq!(trusted_group_from("me:x:1000:me,bob", "me", 1000), None);
    assert_eq!(trusted_group_from("staff:x:1000:", "me", 1000), None);
    assert_eq!(trusted_group_from(me, "me", 1001), None);
    assert_eq!(trusted_group_from("# c\n\nother:x:5:\nme:x:1000:me", "me", 1000), Some(1000));
}

#[test]
fn a_user_name_is_found_by_uid() {
    let text = "root:x:0:0:root:/root:/bin/bash\nme:x:1000:1000::/home/me:/bin/zsh\n";
    assert_eq!(username_from_passwd(text, 1000).as_deref(), Some("me"));
    assert_eq!(username_from_passwd(text, 7), None);
}

#[test]
fn the_host_binary_is_next_to_the_app_or_in_the_repo_for_a_cargo_run() {
    let dev = Path::new("/repo/bin/fugue");
    let cargo = HostLocation { exe_dir: Path::new("/repo/target/release"), name: "fugue", dev_binary: Some(dev) };
    assert_eq!(resolve_host_binary(&cargo), dev);
    let packaged = HostLocation { exe_dir: Path::new("/opt/Fugue"), name: "fugue-hostd", dev_binary: Some(dev) };
    assert_eq!(resolve_host_binary(&packaged), Path::new("/opt/Fugue/fugue-hostd"));
    let none = HostLocation { exe_dir: Path::new("/repo/target/release"), name: "fugue", dev_binary: None };
    assert_eq!(resolve_host_binary(&none), Path::new("/repo/target/release/fugue"));
}

#[test]
fn the_host_choice_is_rust_unless_go_is_named_and_a_typo_starts_nothing() {
    let name = |value: Option<&str>| host_name(value.map(std::ffi::OsStr::new));
    assert_eq!([name(None), name(Some("")), name(Some("rust"))], [Ok("fugue-hostd"), Ok("fugue-hostd"), Ok("fugue-hostd")]);
    assert_eq!(name(Some("go")), Ok("fugue"));
    for typo in ["Rust", "rust ", "fugue-hostd", "Go"] {
        assert!(matches!(name(Some(typo)), Err(StartError::Spawn(why)) if why.contains(HOST_IMPL_ENV)), "{typo}");
    }
    let rust = |value: Option<&str>| chooses_rust(value.map(std::ffi::OsStr::new));
    assert_eq!([rust(None), rust(Some("go")), rust(Some("Rust")), rust(Some("rust"))], [true, false, false, true]);
}
