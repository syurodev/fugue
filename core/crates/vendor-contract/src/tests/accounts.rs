use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fugue_platform::clock::FakeClock;
use fugue_platform::errcode::Code;

use crate::*;

fn registry() -> (Accounts, Arc<FakeClock>, SystemTime) {
    let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let clock = Arc::new(FakeClock::new(now));
    let vendors = [AccountVendor { name: CLAUDE.into(), direct_quota: true }, AccountVendor { name: AGY.into(), direct_quota: false }];
    (Accounts::new(clock.clone(), &vendors), clock, now)
}

fn quota(utilization: f64, resets_at: SystemTime, status: &str) -> RateLimit {
    let window = Window { name: "five_hour".into(), utilization, resets_at: Some(resets_at), status: status.into(), ..Window::default() };
    RateLimit { windows: vec![window], complete: false }
}

#[test]
fn extra_accounts_stay_hidden_until_enabled() {
    let (accounts, ..) = registry();
    accounts.register(CLAUDE, "work", AccountHome { config_dir: "/h".into() }).unwrap();
    assert!(accounts.account(CLAUDE, "work").is_none() && accounts.home(CLAUDE, "work").is_none());
    accounts.set_multi_account_enabled(true);
    assert_eq!(accounts.home(CLAUDE, "work").unwrap().config_dir, "/h");
    let code = |id: &str, vendor: &str| accounts.register(vendor, id, AccountHome::default()).unwrap_err().code();
    assert_eq!(code("work", CLAUDE), Code::AlreadyExists);
    assert_eq!(code("work", AGY), Code::FailedPrecondition);
    assert_eq!(code("work", "nope"), Code::InvalidArgument);
    assert_eq!(code("../x", CLAUDE), Code::InvalidArgument);
    assert!(accounts.remove(CLAUDE, "").is_err());
    accounts.remove(CLAUDE, "work").unwrap();
    assert_eq!(accounts.remove(CLAUDE, "work").unwrap_err().code(), Code::NotFound);
}

#[test]
fn state_follows_what_was_observed() {
    let (accounts, clock, now) = registry();
    let changes = Arc::new(AtomicU32::new(0));
    let count = changes.clone();
    accounts.set_on_change(move |_| {
        count.fetch_add(1, Ordering::Relaxed);
    });
    let state = || accounts.account(CLAUDE, "").unwrap().state;
    assert_eq!(state(), AccountState::Unknown);
    accounts.observe_login(CLAUDE, "", accounts.begin_check(), LoginState::LoggedIn);
    assert_eq!(state(), AccountState::Ok);
    accounts.observe_quota(CLAUDE, "", &quota(0.9, now + Duration::from_secs(60), "allowed"));
    assert!(state() == AccountState::Ok && !accounts.quota_allows(CLAUDE));
    accounts.observe_quota(CLAUDE, "", &quota(1.0, now + Duration::from_secs(60), "rejected"));
    assert_eq!(state(), AccountState::Paused);
    assert_eq!(next_quota_reset(&accounts.snapshot(), now), Some(now + Duration::from_secs(60)));
    clock.advance(Duration::from_secs(61));
    assert!(state() == AccountState::Ok && accounts.quota_allows(CLAUDE));
    accounts.observe_failure(CLAUDE, "", FailureClass::Quota);
    assert_eq!(state(), AccountState::Ok);
    accounts.observe_failure(CLAUDE, "", FailureClass::Auth);
    assert_eq!(state(), AccountState::NeedsLogin);
    // A check that could not finish keeps what was known.
    accounts.observe_login(CLAUDE, "", accounts.begin_check(), LoginState::Unknown);
    assert!(state() == AccountState::NeedsLogin && accounts.account(CLAUDE, "").unwrap().check_failed);
    assert!(changes.load(Ordering::Relaxed) >= 5);
}

/// A directory of this test's own, removed at the end.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("fugue-vendor-{name}-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn an_extra_home_links_settings_and_never_credentials_or_symlinks() {
    let temp = Temp::new("home");
    let (data, primary) = (temp.0.join("data"), temp.0.join("primary"));
    std::fs::create_dir_all(primary.join("skills")).unwrap();
    std::fs::create_dir(&data).unwrap();
    std::fs::write(primary.join("settings.json"), "{}").unwrap();
    std::fs::write(primary.join(".credentials.json"), "secret").unwrap();
    std::os::unix::fs::symlink("/etc", primary.join("plugins")).unwrap();
    let home = prepare_extra_home(&data, CLAUDE, "work", Some(&primary)).unwrap();
    let extra = Path::new(&home.config_dir);
    assert!(extra.join("settings.json").is_symlink() && extra.join("skills").is_symlink());
    assert!(!extra.join(".credentials.json").exists() && !extra.join("plugins").exists());
    std::os::unix::fs::symlink(&primary, data.join("vendor-homes").join(CODEX)).unwrap();
    assert_eq!(prepare_extra_home(&data, CODEX, "work", None).unwrap_err().code(), Code::PermissionDenied);
    assert!(prepare_extra_home(Path::new("rel"), CLAUDE, "work", None).is_err());
}

#[test]
fn a_binary_in_the_current_directory_is_refused() {
    let path = std::ffi::OsStr::new("/bin:/usr/bin");
    assert!(resolve_binary("claude", Path::new("sh"), path).unwrap().is_absolute());
    assert_eq!(resolve_binary("claude", Path::new("./sh"), path).unwrap_err().code(), Code::InvalidArgument);
    assert_eq!(resolve_binary("claude", Path::new("no-such-cli"), path).unwrap_err().code(), Code::NotFound);
}

/// Another user cannot be made here, so the owner to expect is what is made up. A link in the
/// place of the directory is neither followed nor changed.
#[test]
fn a_vendor_home_of_another_user_or_behind_a_link_is_refused() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    use crate::account_home::private_dir;

    let temp = Temp::new("owner");
    let owner = std::fs::metadata(&temp.0).unwrap().uid();
    let parent = std::os::fd::OwnedFd::from(std::fs::File::open(&temp.0).unwrap());
    let other = temp.0.join("other");
    std::fs::create_dir(&other).unwrap();
    std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mode = || std::fs::metadata(&other).unwrap().mode() & 0o777;
    let refused = private_dir(&parent, "other", owner.wrapping_add(1)).unwrap_err();
    assert_eq!((refused.code(), mode()), (Code::PermissionDenied, 0o755));
    std::os::unix::fs::symlink(&other, temp.0.join("link")).unwrap();
    let refused = private_dir(&parent, "link", owner).unwrap_err();
    assert_eq!((refused.code(), mode()), (Code::PermissionDenied, 0o755));
    std::fs::write(temp.0.join("file"), "").unwrap();
    assert_eq!(private_dir(&parent, "file", owner).unwrap_err().code(), Code::FailedPrecondition);
    private_dir(&parent, "other", owner).unwrap();
    assert_eq!(mode(), 0o700);
    private_dir(&parent, "made", owner).unwrap();
    assert_eq!(std::fs::metadata(temp.0.join("made")).unwrap().mode() & 0o777, 0o700);
}
