//! The `gh` the host runs for itself, at the stop of the host.

use std::process::Command;

use fugue_proto::generated::fugue::workitems::v1 as workitemspb;
use rustix::process::{kill_process, Pid, Signal};

use crate::support::Home;
use crate::vendor::{alive, pid_of, until_gone, Rig};

const WORKITEMS: &str = "/fugue.workitems.v1.WorkItemService/";

/// A repository on a branch with a commit, which is what a refresh asks `gh` about.
fn repository(home: &Home) {
    let steps: [&[&str]; 3] = [
        &["init", "-q"],
        &["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-q", "--allow-empty", "-m", "one"],
        &["checkout", "-q", "-b", "feat/ACME-20"],
    ];
    for step in steps {
        let mut git = Command::new("/usr/bin/git");
        git.env_clear().env("HOME", home.path("home")).arg("-C").arg(home.path("repo")).args(step);
        assert!(git.status().unwrap().success());
    }
}

/// A serving host that was just asked to refresh a work item, with `script` as its `gh`.
fn refreshing(home: &Home, script: &str) -> Rig {
    Rig::prepare(home);
    repository(home);
    home.script("gh", script);
    let mut rig = Rig::over(home, home.serve());
    let request = workitemspb::CreateLocalWorkItemRequest {
        command_id: "create".to_owned(),
        workspace_id: rig.workspace.clone(),
        title: "stop".to_owned(),
        ..Default::default()
    };
    let made: workitemspb::CreateLocalWorkItemResponse = rig.app.call(&format!("{WORKITEMS}CreateLocalWorkItem"), &request).unwrap();
    let request = workitemspb::RefreshWorkItemsRequest { item_ids: vec![made.item.item_id.clone()], ..Default::default() };
    let _: workitemspb::RefreshWorkItemsResponse = rig.app.call(&format!("{WORKITEMS}RefreshWorkItems"), &request).unwrap();
    rig
}

/// Ends what a failed run left of its own `gh`.
struct Reap(Pid);

impl Drop for Reap {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let _ = kill_process(self.0, Signal::KILL);
        }
    }
}

#[test]
fn a_stop_leaves_no_gh_and_nothing_it_waits_for() {
    let home = Home::new();
    let rig =
        refreshing(&home, "#!/bin/sh\nat=${0%/bin/gh}\nsleep 60 &\necho $! > \"$at/gh.tmp\" && mv \"$at/gh.tmp\" \"$at/gh.pid\"\nwait\n");
    let child = pid_of(&home, "gh.pid");
    let _reap = Reap(child);
    rig.host.stop();
    until_gone("the child of gh", child);
}

#[test]
fn what_gh_detached_outlives_the_host() {
    let home = Home::new();
    let rig = refreshing(
        &home,
        "#!/bin/sh\nat=${0%/bin/gh}\nsetsid sh -c 'sleep 60 </dev/null >/dev/null 2>&1 & echo $! > \"$0.tmp\" && mv \"$0.tmp\" \"$0\"' \"$at/gh.pid\"\nexit 0\n",
    );
    let detached = pid_of(&home, "gh.pid");
    rig.host.stop();
    let left = alive(detached);
    // This test's own, by way of its host.
    let _ = kill_process(detached, Signal::KILL);
    assert!(left, "the host killed what its own gh left running");
}
