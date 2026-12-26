//! The home of an extra account: what stands at it, what it links, and which accounts would share
//! one.

use std::os::unix::fs::{symlink, PermissionsExt};

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{AccountHome, LoginState};

use super::accounts::{configured, home_of, resume, seeded, started_homes, EXTRA};
use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn a_home_that_is_a_link_is_refused() {
    let host = configured(&[("s-work", EXTRA)]).await;
    // As the host left it at its start; a link now stands where the home was.
    let home = home_of(&host, EXTRA);
    let elsewhere = host.data.dir.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::remove_dir_all(&home).unwrap();
    symlink(&elsewhere, &home).unwrap();
    let refused = resume(&host, "resume-1", "s-work").await.unwrap_err();
    assert_eq!(refused.message(), failure::ACCOUNT_HOME);
    assert!(started_homes(&host).is_empty() && host.vendor.probed.lock().unwrap().is_empty());
    host.stop().await;
}

/// The settings of the machine's own vendor home are linked, its credentials never.
#[tokio::test(flavor = "multi_thread")]
async fn an_extra_home_links_the_settings_and_no_credential() {
    let data = Data::new().await;
    let own = data.dir.join("home/.claude");
    fs::create_dir(&own).unwrap();
    for file in ["settings.json", ".credentials.json"] {
        fs::write(own.join(file), "{}").unwrap();
    }
    let vendor = Arc::new(Vendor::default());
    *vendor.configured.lock().unwrap() = (true, vec![EXTRA.to_owned()]);
    let host = Host::over(data, vendor).await;
    let home = PathBuf::from(home_of(&host, EXTRA));
    assert!(fs::symlink_metadata(home.join("settings.json")).unwrap().is_symlink());
    assert!(fs::symlink_metadata(home.join(".credentials.json")).is_err());
    host.stop().await;
}

/// The home that is used is the one the account was registered with.
#[tokio::test(flavor = "multi_thread")]
async fn a_home_other_than_the_registered_one_is_refused() {
    let host = configured(&[("s-work", EXTRA)]).await;
    host.accounts.remove("claude", EXTRA).unwrap();
    let elsewhere = AccountHome { config_dir: host.data.dir.join("elsewhere").to_string_lossy().into_owned() };
    host.accounts.register("claude", EXTRA, elsewhere).unwrap();
    for command in ["resume-1", "resume-2"] {
        assert_eq!(resume(&host, command, "s-work").await.unwrap_err().message(), failure::ACCOUNT_HOME);
    }
    assert!(started_homes(&host).is_empty() && host.vendor.probed.lock().unwrap().is_empty());
    // Said once, with the entry of the configuration that is broken.
    let log = host.log();
    assert_eq!(log.matches("an extra vendor account cannot be used entry=host.extra_accounts.claude account_id=work").count(), 1, "{log}");
    host.stop().await;
}

/// `work` and `Work` are one directory on a file system that ignores letter case.
#[tokio::test(flavor = "multi_thread")]
async fn accounts_that_differ_only_in_letter_case_are_not_used() {
    let data = Data::new().await;
    for (id, account) in [("s-lower", "work"), ("s-upper", "Work"), ("s-own", "default")] {
        seeded(&data, id, account).await;
    }
    let vendor = Arc::new(Vendor::default());
    *vendor.configured.lock().unwrap() = (true, vec!["work".to_owned(), "Work".to_owned()]);
    *vendor.login.lock().unwrap() = LoginState::LoggedIn;
    // The host starts all the same.
    let host = Host::over(data, vendor).await;
    for (command, session) in [("resume-1", "s-lower"), ("resume-2", "s-upper")] {
        assert_eq!(resume(&host, command, session).await.unwrap_err().message(), failure::ACCOUNT_CASE, "{session}");
    }
    assert_eq!(host.service.vendor_models("Work", false).await.unwrap_err().code, Code::FailedPrecondition);
    assert!(started_homes(&host).is_empty() && host.accounts.account("claude", "work").is_none());
    resume(&host, "resume-3", "s-own").await.unwrap();
    host.stop().await;
}

/// A rename that changes only the letter case meets the account the host already set up.
#[tokio::test(flavor = "multi_thread")]
async fn a_rename_in_letter_case_takes_no_home_over() {
    let host = configured(&[("s-upper", "Work")]).await;
    host.vendor.configured.lock().unwrap().1 = vec!["Work".to_owned()];
    assert_eq!(resume(&host, "resume-1", "s-upper").await.unwrap_err().message(), failure::ACCOUNT_CASE);
    assert!(started_homes(&host).is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_home_left_open_is_closed_and_a_linked_credential_file_is_refused() {
    let host = configured(&[("s-work", EXTRA)]).await;
    let home = PathBuf::from(home_of(&host, EXTRA));
    fs::set_permissions(&home, fs::Permissions::from_mode(0o755)).unwrap();
    let others = host.data.dir.join("other-credentials");
    fs::write(&others, "{}").unwrap();
    symlink(&others, home.join(".credentials.json")).unwrap();
    assert_eq!(resume(&host, "resume-1", "s-work").await.unwrap_err().message(), failure::ACCOUNT_HOME);
    // A second name of the file is the same file.
    fs::remove_file(home.join(".credentials.json")).unwrap();
    fs::hard_link(&others, home.join(".credentials.json")).unwrap();
    assert_eq!(resume(&host, "resume-1", "s-work").await.unwrap_err().message(), failure::ACCOUNT_HOME);
    assert!(started_homes(&host).is_empty());
    fs::remove_file(home.join(".credentials.json")).unwrap();
    fs::write(home.join(".credentials.json"), "{}").unwrap();
    resume(&host, "resume-1", "s-work").await.unwrap();
    assert_eq!(fs::metadata(&home).unwrap().permissions().mode() & 0o777, 0o700);
    host.stop().await;
}
