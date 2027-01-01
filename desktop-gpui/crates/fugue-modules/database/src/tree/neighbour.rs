//! Where the selection goes when the connection it was on is deleted (FUG-529).

/// The connection after `gone` in `before` (the order the rows had) that is still there, else the one before it.
pub(crate) fn neighbour<'a>(before: &[&'a str], gone: &str, stays: impl Fn(&str) -> bool) -> Option<&'a str> {
    let at = before.iter().position(|id| *id == gone)?;
    let after = before[at + 1..].iter();
    after.chain(before[..at].iter().rev()).find(|id| **id != gone && stays(id)).copied()
}

#[cfg(test)]
mod tests {
    use super::neighbour;

    #[test]
    fn the_next_connection_takes_over_and_else_the_one_before() {
        let before = ["a", "b", "c", "d"];
        assert_eq!(neighbour(&before, "b", |_| true), Some("c"));
        assert_eq!(neighbour(&before, "d", |_| true), Some("c"));
        assert_eq!(neighbour(&before, "b", |id| id == "a"), Some("a"));
        assert_eq!(neighbour(&before, "b", |_| false), None);
        assert_eq!(neighbour(&before, "x", |_| true), None);
    }
}
