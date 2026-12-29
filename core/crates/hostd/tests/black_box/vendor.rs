//! A host with an unlocked vault, a workspace of one root and the scripted `claude` on its `PATH`.

use std::fs;
use std::os::unix::fs::DirBuilderExt;

use fugue_proto::generated::fugue::vault::v1 as vaultpb;
use fugue_proto::generated::fugue::vendors::v1 as vendorpb;
use fugue_proto::generated::fugue::workspace::v1 as workspacepb;
use rustix::process::{kill_process, test_kill_process, Pid, Signal};

use crate::support::{until, Home, Host};
use crate::wire::{Conn, Refusal};

const PASSWORD: &str = "master-pw";
const VAULT: &str = "/fugue.vault.v1.VaultService/";
pub(crate) const WORKSPACES: &str = "/fugue.workspace.v1.WorkspaceService/";
pub(crate) const VENDORS: &str = "/fugue.vendors.v1.VendorService/";

pub(crate) fn unlock(app: &mut Conn) {
    let request = vaultpb::UnlockRequest { passphrase: PASSWORD.into(), ..Default::default() };
    let _: vaultpb::UnlockResponse = app.call(&format!("{VAULT}Unlock"), &request).unwrap();
}

/// A serving host with the scripted vendor, and the id of its one workspace.
pub(crate) struct Rig {
    pub(crate) host: Host,
    pub(crate) app: Conn,
    pub(crate) workspace: String,
}

impl Rig {
    /// Puts the scripted vendor in `home`.
    pub(crate) fn prepare(home: &Home) {
        home.script("claude", include_str!("fake-claude.sh"));
        fs::DirBuilder::new().mode(0o700).create(home.path("repo")).unwrap();
    }

    /// Sets up the vault and the workspace of a host that was just started on a new home.
    pub(crate) fn over(home: &Home, host: Host) -> Self {
        publish_socket(home, &host);
        let mut app = host.app();
        let setup = vaultpb::SetupRequest { passphrase: PASSWORD.into(), ..Default::default() };
        let _: vaultpb::SetupResponse = app.call(&format!("{VAULT}Setup"), &setup).unwrap();
        let request = workspacepb::CreateWorkspaceRequest { name: "black-box".to_owned(), ..Default::default() };
        let made: workspacepb::CreateWorkspaceResponse = app.call(&format!("{WORKSPACES}CreateWorkspace"), &request).unwrap();
        let request = workspacepb::AddRootRequest {
            id: made.workspace.id.clone(),
            name: "repo".to_owned(),
            path: home.path("repo").to_string_lossy().into_owned(),
            access: "rw".to_owned(),
            expected_hash: made.workspace.config_hash.clone(),
            ..Default::default()
        };
        let _: workspacepb::AddRootResponse = app.call(&format!("{WORKSPACES}AddRoot"), &request).unwrap();
        Self { host, app, workspace: made.workspace.id.clone() }
    }

    pub(crate) fn new(home: &Home) -> Self {
        Self::prepare(home);
        Self::over(home, home.serve())
    }

    /// The same home served again, its vault unlocked.
    pub(crate) fn again(home: &Home, workspace: String) -> Self {
        let host = home.serve();
        publish_socket(home, &host);
        let mut app = host.app();
        unlock(&mut app);
        Self { host, app, workspace }
    }

    pub(crate) fn try_start(&mut self, command: &str) -> Result<String, Refusal> {
        let request = vendorpb::StartSessionRequest {
            command_id: command.to_owned(),
            vendor: vendorpb::Vendor::VENDOR_CLAUDE.into(),
            workspace_id: self.workspace.clone(),
            ..Default::default()
        };
        let started: vendorpb::StartSessionResponse = self.app.call(&format!("{VENDORS}StartSession"), &request)?;
        Ok(started.session.session_id.clone())
    }

    pub(crate) fn start(&mut self) -> String {
        let id = self.try_start("start").unwrap();
        self.until_state(&id, "ready");
        id
    }

    pub(crate) fn send(&mut self, session: &str, command: &str, text: &str) -> Result<(), Refusal> {
        let request = vendorpb::SendRequest {
            command_id: command.to_owned(),
            session_id: session.to_owned(),
            text: text.to_owned(),
            ..Default::default()
        };
        self.app.call::<_, vendorpb::SendResponse>(&format!("{VENDORS}Send"), &request).map(drop)
    }

    pub(crate) fn session(&mut self, id: &str) -> vendorpb::VendorSession {
        let listed: vendorpb::ListSessionsResponse =
            self.app.call(&format!("{VENDORS}ListSessions"), &vendorpb::ListSessionsRequest::default()).unwrap();
        listed.sessions.iter().find(|s| s.session_id == id).cloned().unwrap_or_else(|| panic!("no session {id}"))
    }

    pub(crate) fn until_state(&mut self, id: &str, state: &str) {
        let mut last = String::new();
        let start = std::time::Instant::now();
        while last != state {
            assert!(start.elapsed() < crate::wire::DEADLINE, "the session is {last:?}, not {state:?}: {}", self.host.proc.stderr());
            std::thread::sleep(std::time::Duration::from_millis(10));
            last = self.session(id).state;
        }
    }
}

pub(crate) fn publish_socket(home: &Home, host: &Host) {
    fs::write(home.path("socket"), host.socket.to_string_lossy().as_bytes()).unwrap();
}

/// What the scripted vendor published as `name`, once it has.
pub(crate) fn published(home: &Home, name: &str) -> String {
    let path = home.path(name);
    until(&format!("the vendor publishes {name}"), || path.exists());
    fs::read_to_string(path).unwrap().trim_end().to_owned()
}

pub(crate) fn pid_of(home: &Home, name: &str) -> Pid {
    Pid::from_raw(published(home, name).parse().unwrap()).unwrap()
}

pub(crate) fn alive(pid: Pid) -> bool {
    test_kill_process(pid).is_ok()
}

pub(crate) fn until_gone(what: &str, pid: Pid) {
    until(&format!("{what} is gone"), || !alive(pid));
}

/// Ends what a failed test left of a process that does not end by itself soon.
pub(crate) struct Reap(pub(crate) Pid);

impl Drop for Reap {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let _ = kill_process(self.0, Signal::KILL);
        }
    }
}

/// Whether `pid` is a process that has not ended: one that waits to be reaped has.
pub(crate) fn runs(pid: Pid) -> bool {
    let stat = fs::read_to_string(format!("/proc/{}/stat", pid.as_raw_nonzero())).unwrap_or_default();
    stat.rsplit_once(") ").is_some_and(|(_, rest)| !rest.starts_with('Z'))
}
