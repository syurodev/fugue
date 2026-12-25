//! Signals. Every one goes to a process group the host made, or to a process whose identity is
//! verified while it is held.

use rustix::io::Errno;
use rustix::process::{kill_process, kill_process_group, test_kill_process_group, Pid, Signal};

pub(crate) use rustix::process::Signal as Sig;

/// A process or group id that may be signalled: never 0, 1 or a negative value.
fn target(pid: i32) -> Option<Pid> {
    if pid <= 1 {
        return None;
    }
    Pid::from_raw(pid)
}

/// Any answer but "no such process", including "not permitted", counts as members present.
pub(crate) fn group_has_members(pgid: i32) -> bool {
    target(pgid).is_some_and(|pgid| test_kill_process_group(pgid) != Err(Errno::SRCH))
}

fn settle(sent: Result<(), Errno>) -> Result<(), Errno> {
    match sent {
        Err(Errno::SRCH) => Ok(()),
        other => other,
    }
}

/// Signals a group. The caller knows it is one the host made: its leader is unreaped, or it has
/// members now.
pub(crate) fn signal_group(pgid: i32, signal: Signal) -> Result<(), Errno> {
    target(pgid).map_or(Ok(()), |pgid| settle(kill_process_group(pgid, signal)))
}

/// Signals a child the host has not reaped yet, whose pid cannot have been reused.
pub(crate) fn signal_own_child(pid: i32, signal: Signal) -> Result<(), Errno> {
    target(pid).map_or(Ok(()), |pid| settle(kill_process(pid, signal)))
}

/// Signals `pid` only if `verify` says it is the process meant. On Linux the process is pinned by
/// a pidfd before it is verified, so a pid reused in between is never hit.
pub(crate) fn signal_verified(pid: i32, signal: Signal, verify: impl FnOnce() -> bool) -> Result<(), Errno> {
    let Some(pid) = target(pid) else { return Ok(()) };
    #[cfg(target_os = "linux")]
    {
        use rustix::process::{pidfd_open, pidfd_send_signal, PidfdFlags};
        match pidfd_open(pid, PidfdFlags::empty()) {
            Ok(pinned) => return if verify() { settle(pidfd_send_signal(&pinned, signal)) } else { Ok(()) },
            Err(Errno::SRCH) => return Ok(()),
            // No pidfd (old kernel, no descriptor left): a tree must still be stoppable.
            Err(_) => {}
        }
    }
    if verify() {
        settle(kill_process(pid, signal))
    } else {
        Ok(())
    }
}
