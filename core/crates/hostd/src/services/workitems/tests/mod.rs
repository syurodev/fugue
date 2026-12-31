//! Pull requests and the observer over a served host: a fake `gh`, a made-up repository and
//! sessions the test writes. No network, no login and no real `gh`.

mod accounts;
mod accounts_kept;
mod accounts_review;
mod again;
mod later;
mod lock;
mod observer;
mod pulls;
mod pulls_candidates;
mod pulls_changed;
mod pulls_epoch;
mod pulls_review;
mod pulls_rules;
mod pulls_waiting;
mod refresh;
mod rules;
mod runner;

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use fugue_platform::clock::{Clock, FakeClock};
use fugue_workitems::{CreateLocalInput, LinkInput, LinkSource, LinkState, LinkTargetKind, WorkItem};
use fugue_workspace::Root;

use super::{assemble, gh, WorkItemHost};
use crate::services::served::{until, Client, Host, Setup};

pub(super) const CONFIG: &str = r#"[tasks]
key_prefix = "PAY"

[workitems.jira]
sites = ["acme.atlassian.net"]
projects = ["ENG"]
fields = ["Sprint"]

[[workitems.jira.mcp_tools]]
match = "mcp__*atlassian*__getJiraIssue"
key_input = "issueIdOrKey"
"#;

/// A host with an unlocked vault, one workspace with the root `app` and a fake `gh`.
pub(super) struct Rig {
    pub(super) host: Host,
    pub(super) app: Client,
    pub(super) workspace: String,
    pub(super) repo: PathBuf,
}

pub(super) fn write(path: &Path, text: &str) {
    let mut file = fs::OpenOptions::new().create(true).truncate(true).write(true).mode(0o600).open(path).unwrap();
    file.write_all(text.as_bytes()).unwrap();
}

/// A directory with a branch checked out, and the fake `gh`'s own directory when `github`.
pub(super) fn repository(path: &Path, github: bool) {
    let mut directory = fs::DirBuilder::new();
    directory.mode(0o700).recursive(true);
    directory.create(path.join(".git")).unwrap();
    write(&path.join(".git/HEAD"), "ref: refs/heads/main\n");
    if github {
        directory.create(path.join(".fake-gh")).unwrap();
    }
}

impl Rig {
    pub(super) async fn new() -> Self {
        let host = Host::start(Setup { keyring: true, gh: true, ..Setup::default() }).await;
        let app = host.app().await;
        host.unlock(&app).await;
        let workspace = app.create_workspace("Payment Rework").await.id;
        // Beside what the first workspace made.
        write(&host.path("home/Fugue/config.toml"), CONFIG);
        let repo = host.path("repo");
        repository(&repo, true);
        let rig = Self { host, app, workspace, repo };
        rig.add_root("app", &rig.repo.clone()).await;
        rig
    }

    pub(super) async fn add_root(&self, name: &str, path: &Path) {
        let workspaces = &self.host.core.workspaces;
        let hash = workspaces.loaded_now(&self.workspace).await.unwrap().config_hash;
        let root = Root { name: name.to_owned(), path: path.to_str().unwrap().to_owned(), access: "rw".to_owned() };
        workspaces.add_item_root(&self.workspace, hash, root).await.unwrap();
    }

    /// The service over this host with its own clock and time limit for `gh`, so that a test
    /// says how old things are.
    pub(super) fn service(&self, gh_wait: Duration, more: &[(&str, &str)]) -> (WorkItemHost, Arc<FakeClock>) {
        let clock = Arc::new(FakeClock::new(UNIX_EPOCH + Duration::from_secs(1_793_613_600)));
        (self.service_with(gh::Limits::waiting(gh_wait), more, clock.clone()), clock)
    }

    /// The same, with each limit of `gh` and the clock named.
    pub(super) fn service_with(&self, limits: gh::Limits, more: &[(&str, &str)], clock: Arc<dyn Clock>) -> WorkItemHost {
        let mut env: Vec<(OsString, OsString)> =
            [("PATH", "bin"), ("HOME", "home")].map(|(name, at)| (name.into(), self.host.path(at).into_os_string())).into();
        for (name, value) in more {
            env.retain(|(known, _)| known != name);
            env.push((name.into(), value.into()));
        }
        assemble(&self.host.core, &env, clock, limits)
    }

    /// What the fake `gh` answers from.
    pub(super) fn answers(&self, name: &str, text: &str) {
        write(&self.repo.join(".fake-gh").join(name), text);
    }

    /// The next `gh` of `what`, as `pr-view` or `any`, waits until it is released.
    pub(super) fn hold(&self, what: &str) {
        self.answers(&format!("hold-{what}"), "");
    }

    pub(super) fn release(&self, what: &str) {
        self.answers(&format!("release-{what}"), "");
    }

    pub(super) fn forget(&self, name: &str) {
        fs::remove_file(self.repo.join(".fake-gh").join(name)).unwrap();
    }

    /// The calls the fake `gh` got, without the list of fields.
    pub(super) fn calls(&self) -> Vec<String> {
        let calls = fs::read_to_string(self.repo.join(".fake-gh/calls")).unwrap_or_default();
        calls.lines().map(|line| line.split(" --json=").next().unwrap_or(line).to_owned()).collect()
    }

    pub(super) async fn item(&self, work: &WorkItemHost, title: &str) -> WorkItem {
        let input = CreateLocalInput {
            workspace_id: self.workspace.clone(),
            key_prefix_override: "PAY".to_owned(),
            title: title.to_owned(),
            ..CreateLocalInput::default()
        };
        work.items.create_local_item(input).await.unwrap()
    }

    pub(super) async fn stop(self) {
        self.host.stop().await;
    }
}

pub(super) async fn link_branch(work: &WorkItemHost, item: &str, reference: &str) {
    let link = LinkInput {
        item_id: item.to_owned(),
        target_kind: LinkTargetKind::Branch,
        target_ref: reference.to_owned(),
        source: LinkSource::Manual,
        state: LinkState::Linked,
    };
    work.items.link_item(link).await.unwrap();
}

/// Refreshes `ids` and waits until they are read; answers what was scheduled.
pub(super) async fn refresh(work: &WorkItemHost, ids: &[&str]) -> Vec<String> {
    let out = work.prs.schedule(ids.iter().map(|id| (*id).to_owned()).collect()).unwrap();
    until("the refresh", || work.prs.idle()).await;
    out.scheduled
}

/// How often the journal heard of new pull requests of an item.
pub(super) async fn told(work: &WorkItemHost, item: &str) -> usize {
    let changes = work.items.changes_since(0).await.unwrap();
    changes.iter().filter(|change| change.item_id == item && change.kind == "work_item_pr_updated").count()
}

pub(super) const WAIT: Duration = gh::WAIT;

/// A request as `gh` lists it.
pub(super) fn listed(number: u32, head: &str, title: &str) -> String {
    format!(
        r#"{{"number":{number},"title":"{title}","url":"https://github.com/acme/app/pull/{number}","state":"OPEN","headRefName":"{head}"}}"#
    )
}
