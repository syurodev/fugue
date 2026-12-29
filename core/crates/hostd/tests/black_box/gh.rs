//! The `gh` the host runs for itself, at the stop of the host.

use std::process::Command;

use fugue_proto::generated::fugue::workitems::v1 as workitemspb;
use rustix::process::{kill_process, Signal};

use crate::support::Home;
use crate::vendor::{pid_of, runs, until_gone, Reap, Rig};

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

/// A `gh` that leaves a program running which no read of the process table can find under it: it
/// moves to the group of its parent, the host's, and starts the program as a child of that parent
/// (`clone` with `CLONE_PARENT`). So neither a group nor a parent links the two at any moment.
/// Behind a double fork there is a moment in which a read finds them linked, and the stop of the
/// command then ends the program (FUG-680). The numbers are those of `getpgid` and `clone`.
fn detaching_gh() -> String {
    let (getpgid, clone) = if cfg!(target_arch = "aarch64") { (155, 220) } else { (121, 56) };
    format!(
        r#"#!/bin/sh
at=${{0%/bin/gh}}
# The host runs gh several times: one program is enough.
[ ! -e "$at/gh.pid" ] || exit 0
exec /usr/bin/perl -MPOSIX -e '
  my $group = syscall({getpgid}, getppid() + 0);
  POSIX::setpgid(0, $group) or die "group: $!";
  my $pid = syscall({clone}, 0x8000 | 17, 0, 0, 0, 0);
  die "clone: $!" if $pid < 0;
  if ($pid == 0) {{
    POSIX::setsid();
    open STDIN, "<", "/dev/null"; open STDOUT, ">", "/dev/null"; open STDERR, ">", "/dev/null";
    exec "/bin/sleep", "60";
  }}
  open my $file, ">", "$ARGV[0].tmp" or die; print $file "$pid\n"; close $file;
  rename "$ARGV[0].tmp", $ARGV[0] or die;
' "$at/gh.pid"
"#
    )
}

#[test]
fn what_gh_detached_outlives_the_host() {
    let home = Home::new();
    let rig = refreshing(&home, &detaching_gh());
    let detached = pid_of(&home, "gh.pid");
    rig.host.stop();
    let left = runs(detached);
    // This test's own, by way of its host.
    let _ = kill_process(detached, Signal::KILL);
    assert!(left, "the host killed what its own gh left running");
}
