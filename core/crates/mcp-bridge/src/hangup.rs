//! Whether the vendor has closed the input, seen without reading it: the reader asks this while it may
//! not take another line.

use rustix::event::{poll, PollFd, PollFlags, Timespec};

const NOW: Timespec = Timespec { tv_sec: 0, tv_nsec: 0 };

/// True once the other end of stdin is closed, however much is still unread. A file is never closed.
pub fn stdin_closed() -> bool {
    let stdin = std::io::stdin();
    #[cfg(target_os = "linux")]
    let closed = PollFlags::HUP | PollFlags::RDHUP;
    #[cfg(not(target_os = "linux"))]
    let closed = PollFlags::HUP;
    let mut fds = [PollFd::new(&stdin, PollFlags::IN | closed)];
    poll(&mut fds, Some(&NOW)).is_ok() && fds[0].revents().intersects(closed)
}
