//! `ListVendorModels` and `ListCommands`, and whose lists a session and a draft are shown.

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{Init, LoginState, Model, Observation, SlashCommand};
use fugue_vendorstore::Session;

use super::composer::Check;
use super::*;

const EXTRA: &str = "work";

fn model(id: &str) -> Model {
    Model { id: id.to_owned(), label: id.to_owned(), is_default: false, efforts: Vec::new(), efforts_known: false }
}

async fn configured() -> Host {
    let vendor = Arc::new(Vendor::default());
    *vendor.configured.lock().unwrap() = (true, vec![EXTRA.to_owned()]);
    *vendor.models.lock().unwrap() = vec![model("first")];
    Host::over(Data::new().await, vendor).await
}

async fn ids(host: &Host, account: &str, refresh: bool) -> (Vec<String>, String, bool) {
    let listed = host.service.vendor_models(account, refresh).await.unwrap();
    (listed.models.into_iter().map(|model| model.id).collect(), listed.unavailable_reason, listed.refreshing)
}

#[tokio::test(flavor = "multi_thread")]
async fn each_account_has_its_own_listing_from_its_own_home() {
    let host = configured().await;
    *host.vendor.login.lock().unwrap() = LoginState::LoggedIn;
    assert_eq!(ids(&host, "", false).await.0, ["first"]);
    *host.vendor.models.lock().unwrap() = vec![model("second")];
    // Kept for the default account, under both its names; not served to the other one.
    assert_eq!(ids(&host, "default", false).await.0, ["first"]);
    assert_eq!(ids(&host, EXTRA, false).await.0, ["second"]);
    let home = host.data.dir.join("data/vendor-homes/claude/work").to_string_lossy().into_owned();
    assert_eq!(*host.vendor.listed_homes.lock().unwrap(), [String::new(), home]);
    // A refresh answers with what is kept and lists again behind it.
    host.vendor.listing_gate.hold();
    assert_eq!(ids(&host, "", true).await, (vec!["first".to_owned()], String::new(), true));
    host.vendor.listing_gate.entered.notified().await;
    host.vendor.listing_gate.release();
    let listed = async {
        while ids(&host, "", false).await.0 != ["second"] {
            tokio::task::yield_now().await;
        }
    };
    assert!(tokio::time::timeout(Duration::from_secs(30), listed).await.is_ok());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_listing_is_refused_for_an_unknown_account_and_while_locked() {
    let host = configured().await;
    let refused = host.service.vendor_models("missing", false).await.unwrap_err();
    assert_eq!((refused.code, refused.message()), (Code::NotFound, "the vendor account is not registered"));
    // Kept before the lock: nothing of it is answered after.
    assert_eq!(ids(&host, "", false).await.0, ["first"]);
    host.data.vault.lock();
    for refresh in [false, true] {
        assert_eq!(host.service.vendor_models("", refresh).await.unwrap_err().code, Code::VendorVaultLocked);
    }
    assert_eq!(host.service.vendor_models(EXTRA, false).await.unwrap_err().code, Code::VendorVaultLocked);
    assert_eq!(host.vendor.listed_homes.lock().unwrap().len(), 1);
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    host.stop().await;
}

/// An account the user configured but did not accept is listed by nobody.
#[tokio::test(flavor = "multi_thread")]
async fn the_models_of_an_account_that_was_not_accepted_are_not_listed() {
    let host = configured().await;
    host.vendor.configured.lock().unwrap().0 = false;
    for refresh in [false, true] {
        let refused = host.service.vendor_models(EXTRA, refresh).await.unwrap_err();
        assert_eq!((refused.code, refused.message()), (Code::NotFound, "the vendor account is not registered"));
    }
    assert!(host.vendor.listed_homes.lock().unwrap().is_empty());
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vault_locked_while_the_vendor_lists_names_no_model() {
    let host = configured().await;
    host.vendor.listing_gate.hold();
    let service = Arc::clone(&host.service);
    let listing = tokio::spawn(async move { service.vendor_models("", false).await });
    host.vendor.listing_gate.entered.notified().await;
    host.data.vault.lock();
    host.vendor.listing_gate.release();
    assert_eq!(listing.await.unwrap().unwrap_err().code, Code::VendorVaultLocked);
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_listing_says_why_it_has_no_models_and_names_no_secret() {
    let host = configured().await;
    *host.vendor.models.lock().unwrap() = vec![model("kept"), model(SECRET)];
    let (listed, ..) = ids(&host, "", false).await;
    assert!(listed.contains(&"kept".to_owned()) && !listed.iter().any(|id| id.contains(SECRET)), "{listed:?}");
    *host.vendor.login.lock().unwrap() = LoginState::LoggedOut;
    assert_eq!(ids(&host, EXTRA, false).await.1, "logged_out");
    *host.vendor.login.lock().unwrap() = LoginState::LoggedIn;
    host.vendor.listing_fails.store(true, Ordering::SeqCst);
    let refreshed = async {
        while ids(&host, EXTRA, true).await.1 != "failed" {
            tokio::task::yield_now().await;
        }
    };
    assert!(tokio::time::timeout(Duration::from_secs(30), refreshed).await.is_ok());
    assert!(!host.log().contains("secret-model-name"));
    host.stop().await;
}

#[tokio::test]
async fn a_first_listing_that_takes_too_long_is_canceled_for_the_caller_only() {
    let host = configured().await;
    host.vendor.listing_gate.hold();
    let service = Arc::clone(&host.service);
    let waiting = tokio::spawn(async move { service.vendor_models("", false).await });
    host.vendor.listing_gate.entered.notified().await;
    let time = freeze_time();
    tokio::time::advance(Duration::from_secs(60)).await;
    let refused = waiting.await.unwrap().unwrap_err();
    assert_eq!((refused.code, refused.message()), (Code::Canceled, "the vendor model listing is still running"));
    drop(time);
    tokio::time::resume();
    host.vendor.listing_gate.release();
    assert_eq!(ids(&host, "", false).await.0, ["first"]);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_are_listed_for_a_live_session_only() {
    let host = configured().await;
    let session = host.session().await;
    let command = |name: &str| SlashCommand { name: name.to_owned(), description: format!("uses {SECRET}") };
    *host.vendor.commands.lock().unwrap() = vec![command("review")];
    let listed = host.service.list_commands(&session).await.unwrap();
    let names: Vec<&str> = listed.groups.iter().map(|group| group.name.as_str()).collect();
    assert_eq!(names, ["vendor", "fugue"]);
    assert_eq!(listed.groups[0].vendor_commands[0].name, "review");
    assert!(!listed.groups[0].vendor_commands[0].description.contains(SECRET));
    let fugue: Vec<(&str, &str, bool)> =
        listed.groups[1].fugue_commands.iter().map(|c| (c.name.as_str(), c.owner.as_str(), c.available)).collect();
    assert_eq!(fugue, [("/fugue:team", "F11.2", false), ("/fugue:solo", "F11.2", false), ("/fugue:account", "F9.10", false)]);
    // A lock drops the values to mask with: no vendor command leaves.
    host.data.vault.lock();
    assert!(host.service.list_commands(&session).await.unwrap().groups[0].vendor_commands.is_empty());
    host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    assert!(host.service.close_command("close-1", &session).await.unwrap());
    for missing in [session.as_str(), "nothing", ""] {
        let refused = host.service.list_commands(missing).await.unwrap_err();
        assert_eq!(refused.code, Code::VendorSessionNotFound, "{missing}");
    }
    host.stop().await;
}

/// A draft starts on the machine's own login, so it is not shown what another account is offered.
#[tokio::test(flavor = "multi_thread")]
async fn a_draft_is_not_shown_the_commands_of_another_account() {
    let host = seeded_work().await;
    resume_work(&host).await;
    let listed = vec![SlashCommand { name: "work-only".to_owned(), description: String::new() }];
    host.vendor.commands.lock().unwrap().clone_from(&listed);
    let last = host.journal("s-work").await.last().map_or(0, |event| event.sequence);
    host.vendor.emit(Observation { init: Some(Init { slash_commands: listed, ..Init::default() }), ..Observation::default() });
    host.until("s-work", |event| event.sequence > last && event.kind == "VendorSessionStateChanged").await;
    let draft = fugue_proto::generated::fugue::vendors::v1::GetCommandMenuRequest {
        workspace_id: host.data.workspace.clone(),
        root_name: "repo".to_owned(),
        ..Default::default()
    };
    let menu = host.service.command_menu(draft).await.unwrap();
    assert!(!menu.groups.iter().flat_map(|group| &group.rows).any(|row| row.name.contains("work-only")));
    host.stop().await;
}

/// What a session is shown and allowed comes from the listing of its own account.
#[tokio::test(flavor = "multi_thread")]
async fn composer_state_and_the_controls_read_the_listing_of_the_sessions_account() {
    let host = seeded_work().await;
    let home = host.data.dir.join("data/vendor-homes/claude/work").to_string_lossy().into_owned();
    let offering = |id: &str, is_default: bool, efforts: &[&str]| Model {
        efforts: efforts.iter().map(|effort| (*effort).to_owned()).collect(),
        efforts_known: true,
        is_default,
        ..model(id)
    };
    *host.vendor.models.lock().unwrap() = vec![offering("big", true, &["low"]), offering("small", false, &["low"])];
    let work = vec![offering("big", true, &["high"]), offering("small", false, &["max"])];
    host.vendor.models_of.lock().unwrap().insert(home, work);
    resume_work(&host).await;
    // The effort change.
    let refused = host.service.set_effort_command("e1", "s-work", "low").await.unwrap_err();
    assert_eq!(refused.code, Code::VendorInvalidEffort);
    assert_eq!(host.service.set_effort_command("e2", "s-work", "high").await.unwrap().effort, "high");
    // Composer state.
    let state = host.service.composer_state(&Check::default(), "s-work", None).await.unwrap();
    let offered: Vec<&str> = state.effort_options.iter().map(|option| option.id.as_str()).collect();
    assert_eq!(offered, ["", "high"]);
    // The model change: this account's small model does not offer the level.
    assert_eq!(host.service.set_model_command("m1", "s-work", "small").await.unwrap().effort, "");
    host.stop().await;
}

/// A home that cannot be looked at holds no composer read.
#[tokio::test(flavor = "multi_thread")]
async fn composer_state_waits_for_no_file_of_an_account() {
    let host = seeded_work().await;
    resume_work(&host).await;
    let held = host.service.hold_homes();
    for _ in 0..3 {
        let check = Check::default();
        let read = tokio::time::timeout(Duration::from_secs(5), host.service.composer_state(&check, "s-work", None));
        assert!(read.await.is_ok_and(|state| state.is_ok()), "the read waited for the home");
    }
    drop(held);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_listing_that_panicked_runs_again() {
    let host = configured().await;
    host.vendor.listing_panics.store(true, Ordering::SeqCst);
    assert_eq!(host.service.vendor_models("", false).await.unwrap_err().code, Code::Canceled);
    assert_eq!(ids(&host, "", false).await.0, ["first"]);
    host.stop().await;
}

/// An extra account whose CLI would list on a key has no sign-in of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_borrowed_sign_in_lists_no_model_for_an_extra_account() {
    let host = configured().await;
    *host.vendor.login.lock().unwrap() = LoginState::LoggedIn;
    host.vendor.borrowed.store(true, Ordering::SeqCst);
    assert_eq!(ids(&host, EXTRA, false).await, (Vec::new(), "logged_out".to_owned(), false));
    assert!(host.vendor.listed_homes.lock().unwrap().is_empty());
    // The machine's own login is whatever signs the CLI in.
    assert_eq!(ids(&host, "", false).await.0, ["first"]);
    host.stop().await;
}

/// A host with a stopped session `s-work` of the extra account.
async fn seeded_work() -> Host {
    let data = Data::new().await;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let records = VendorStore::new(Arc::clone(&data.store), data.vault.clone(), clock, Arc::new(OsRandom), Config::default()).unwrap();
    let session = Session {
        id: "s-work".to_owned(),
        vendor: "claude".to_owned(),
        account_id: EXTRA.to_owned(),
        role: "assistant".to_owned(),
        state: "starting".to_owned(),
        workspace_id: data.workspace.clone(),
        workspace_root: "repo".to_owned(),
        resume_handle: HANDLE.to_owned(),
        ..Session::default()
    };
    records.create_session(session).await.unwrap();
    let vendor = Arc::new(Vendor::default());
    *vendor.configured.lock().unwrap() = (true, vec![EXTRA.to_owned()]);
    *vendor.login.lock().unwrap() = LoginState::LoggedIn;
    *vendor.models.lock().unwrap() = vec![model("first")];
    Host::over(data, vendor).await
}

async fn resume_work(host: &Host) {
    let target = ops::Target { workspace_id: String::new(), root_name: String::new(), profile: start::Profile::default() };
    host.service.resume_command("resume-work", "s-work", target).await.unwrap();
}

/// Composer reads behind a home that hangs leave one look waiting, not one each.
// One thread: a look that was started has run once every task had its turn.
#[tokio::test]
async fn composer_reads_leave_one_look_for_an_account_that_hangs() {
    let host = seeded_work().await;
    resume_work(&host).await;
    let held = host.service.hold_homes();
    let reads = host.vendor.settings_reads.load(Ordering::SeqCst);
    for _ in 0..20 {
        host.service.composer_state(&Check::default(), "s-work", None).await.unwrap();
    }
    run_others().await;
    assert_eq!(host.vendor.settings_reads.load(Ordering::SeqCst) - reads, 1);
    drop(held);
    host.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_during_a_forced_refresh_says_another_listing_is_on_its_way() {
    let host = configured().await;
    assert!(!ids(&host, "", false).await.2);
    host.vendor.listing_gate.hold();
    assert!(ids(&host, "", true).await.2);
    host.vendor.listing_gate.entered.notified().await;
    assert_eq!(ids(&host, "", false).await, (vec!["first".to_owned()], String::new(), true));
    host.vendor.listing_gate.release();
    host.stop().await;
}

/// The masking of a long list yields on its way. A vault that locks there leaves nothing named,
/// also not what was masked before the lock.
// One thread: the test polls the masking itself and locks while it stands.
#[tokio::test]
async fn a_vault_locked_while_a_list_is_masked_names_nothing_of_it() {
    let host = configured().await;
    let command = |n: usize| SlashCommand { name: format!("command-{n}"), description: "does".to_owned() };
    let commands: Vec<_> = (0..300).map(command).collect();
    let models: Vec<_> = (0..300).map(|n| model(&format!("model-{n}"))).collect();
    for listed_models in [false, true] {
        // The protected values of this unlock are read first, so that the yield is not that read.
        assert_eq!(host.service.shown(commands.clone()).await.len(), 300);
        let (service, commands, models) = (Arc::clone(&host.service), commands.clone(), models.clone());
        let mut masking = Box::pin(async move {
            match listed_models {
                true => service.releasable(models).await.len(),
                false => service.shown(commands).await.len(),
            }
        });
        // A fresh budget, so that the masking is well into the list when it first yields.
        tokio::task::yield_now().await;
        assert!(futures::poll!(&mut masking).is_pending(), "the masking never yielded");
        host.data.vault.lock();
        assert_eq!(masking.await, 0, "listed_models={listed_models}");
        host.data.vault.unlock(Secret::new(PASSWORD.as_bytes().to_vec())).await.unwrap();
    }
    host.stop().await;
}
