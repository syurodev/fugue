//! Unix domain socket peer credentials verified by `fugue-rpc`.

/// OS-authenticated identity of the connecting Unix socket peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PeerCred {
    /// Effective user ID of the peer process.
    pub uid: u32,
    /// Effective group ID of the peer process.
    pub gid: u32,
    /// Process ID of the peer when supplied by the kernel.
    pub pid: Option<i32>,
}

impl PeerCred {
    /// Creates a new peer credential record.
    pub const fn new(uid: u32, gid: u32, pid: Option<i32>) -> Self {
        Self { uid, gid, pid }
    }

    /// Reports whether the peer belongs to the expected user ID.
    pub const fn matches_uid(&self, expected_uid: u32) -> bool {
        self.uid == expected_uid
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_cred_matches_uid() {
        let cred = PeerCred::new(1000, 1000, Some(42));
        assert!(cred.matches_uid(1000));
        assert!(!cred.matches_uid(1001));
        assert_eq!(cred.pid, Some(42));
    }
}
