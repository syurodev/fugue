//! Whether a process belongs to what an earlier leader left in its group (FUG-655). Without a
//! scope, a command of a vendor can outlive a host that was killed: the next host may not signal
//! it, and can still tell it apart by the group it was started in.

use rustix::process::{getpgid, Pid};

use fugue_platform::errcode::{code_of, Error};

use crate::proof::Identity;
use crate::signal::group_has_members;
use crate::table::Table;

/// Whether `peer` is in the process group of the recorded leader. `None`: the group has no member
/// left, or its number is another process's now, so the record says nothing any more.
///
/// A process that left the group (`setsid`, its own group) is not found here.
pub fn in_recorded_group(recorded: &Identity, peer: i32) -> Result<Option<bool>, Error> {
    #[cfg(target_os = "macos")]
    let table = crate::macos::Sysctl;
    #[cfg(not(target_os = "macos"))]
    let table = crate::procfs::Procfs::new(crate::paths::Paths::default().proc_root());
    in_group(&table, recorded, peer)
}

pub(crate) fn in_group(table: &dyn Table, recorded: &Identity, peer: i32) -> Result<Option<bool>, Error> {
    let leader = recorded.pid;
    if leader <= 1 || !group_has_members(leader) {
        return Ok(None);
    }
    // A pid is not reused while its old group has members: a new holder means that group ended.
    // One that cannot be read keeps the record.
    if matches!(table.start_token(leader), Ok(now) if now != recorded.start_token) {
        return Ok(None);
    }
    let Some(pid) = Pid::from_raw(peer) else { return Ok(Some(false)) };
    let group = getpgid(Some(pid)).map_err(|err| {
        let cause = std::io::Error::from(err);
        Error::wrap(code_of(&cause), "read the process group of a peer", cause)
    })?;
    Ok(Some(group.as_raw_nonzero().get() == leader))
}
