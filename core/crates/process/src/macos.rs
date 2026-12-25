//! The process table of macOS.

use std::io;
use std::sync::Arc;

use libproc::libproc::kinfo::KinfoProc;
use libproc::libproc::proc_pid::kproc_info_raw;
use libproc::processes::{pids_by_type, ProcFilter};
use rustix::io::Errno;
use rustix::process::{test_kill_process, Pid};

use crate::sweep::{Listed, ListingSweeper, Read, Sweeper};
use crate::table::{Entry, Table, TokenError};

/// `SZOMB` and `P_WEXIT` of XNU: a zombie, or a process tearing itself down after `SIGKILL`,
/// which refuses signals while its state still reads as running.
const SZOMB: i8 = 5;
const P_WEXIT: i32 = 0x2000;

pub(crate) struct Sysctl;

/// The entry of one process, `None` if it cannot be signalled any more.
fn entry(pid: i32, kinfo: &KinfoProc) -> Option<Entry> {
    let proc = &kinfo.kp_proc;
    if proc.p_pid != pid || proc.p_stat == 0 || proc.p_stat == SZOMB || proc.p_flag & P_WEXIT != 0 {
        return None;
    }
    let token = token(kinfo)?;
    Some(Entry { pid, ppid: kinfo.kp_eproc.e_ppid, pgid: kinfo.kp_eproc.e_pgid, token })
}

fn read_entry(pid: i32) -> Result<Option<Entry>, ()> {
    match kproc_info_raw(pid) {
        Ok(kinfo) if kinfo.kp_proc.p_pid == pid => Ok(entry(pid, &kinfo)),
        // The library reports failures as text, so the kernel is asked whether the pid exists.
        _ => match Pid::from_raw(pid).map(test_kill_process) {
            Some(Err(Errno::SRCH)) => Ok(None),
            _ => Err(()),
        },
    }
}

/// The start of pid 1: what started before it belongs to an earlier boot.
pub(crate) fn init_start() -> Option<(i64, i64)> {
    let start = kproc_info_raw(1).ok().filter(|kinfo| kinfo.kp_proc.p_pid == 1)?.kp_proc.p_un;
    Some((start.tv_sec, i64::from(start.tv_usec))).filter(|(secs, _)| *secs > 0)
}

/// The start token of a child of this host that is not reaped yet, exited or not.
pub(crate) fn child_token(pid: i32) -> Option<String> {
    let kinfo = kproc_info_raw(pid).ok().filter(|kinfo| kinfo.kp_proc.p_pid == pid)?;
    token(&kinfo)
}

fn token(kinfo: &KinfoProc) -> Option<String> {
    let start = kinfo.kp_proc.p_un;
    // The spelling of the Go host: seconds, a dot, microseconds without padding.
    (start.tv_sec > 0 || start.tv_usec > 0).then(|| format!("{}.{}", start.tv_sec, start.tv_usec))
}

impl Listed for Sysctl {
    fn list(&self) -> io::Result<Vec<i32>> {
        let pids = pids_by_type(ProcFilter::All)?;
        Ok(pids.into_iter().filter_map(|pid| i32::try_from(pid).ok()).filter(|pid| *pid > 1).collect())
    }

    fn read(&self, pid: i32) -> io::Result<Option<Read>> {
        match read_entry(pid) {
            Ok(entry) => Ok(entry.map(|entry| Read { entry, kernel_thread: false })),
            Err(()) => Err(io::Error::other(format!("sysctl of pid {pid} failed"))),
        }
    }

    fn forks(&self) -> Option<u64> {
        None
    }
}

impl Table for Sysctl {
    fn id(&self) -> String {
        "sysctl".to_owned()
    }

    fn scan(&self) -> io::Result<Vec<Entry>> {
        let mut entries = Vec::new();
        for pid in self.list()? {
            if let Some(read) = Listed::read(self, pid)? {
                entries.push(read.entry);
            }
        }
        Ok(entries)
    }

    fn start_token(&self, pid: i32) -> Result<String, TokenError> {
        if pid <= 1 {
            return Err(TokenError::Unreadable);
        }
        match read_entry(pid) {
            Ok(Some(entry)) => Ok(entry.token),
            Ok(None) => Err(TokenError::NotLive),
            Err(()) => Err(TokenError::Unreadable),
        }
    }

    fn sweeper(self: Arc<Self>) -> Box<dyn Sweeper> {
        Box::new(ListingSweeper::new(self))
    }
}
