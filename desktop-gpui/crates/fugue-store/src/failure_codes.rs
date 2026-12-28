//! What a failure code says about the call that failed, shared by the composer, the approvals and the first read of a
//! transcript (FUG-413, FUG-416, FUG-688).

/// True for a failure a retry of the same call may fix, so the retry keeps its command id and attaches to the
/// original operation if the host did get it. Only `unavailable` and `deadline_exceeded` are: the client says them of a
/// lost connection and a timeout, and the host of a read it did not finish. Any other code is an answer, and the next
/// try is a new call.
pub fn is_transient(code: &str) -> bool {
    matches!(code, "unavailable" | "deadline_exceeded")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_lost_connection_is_transient() {
        assert!(is_transient("unavailable") && is_transient("deadline_exceeded"));
        assert!(
            !is_transient("vendor.capacity") && !is_transient("invalid_argument") && !is_transient("") && !is_transient("host.unavailable")
        );
    }
}
