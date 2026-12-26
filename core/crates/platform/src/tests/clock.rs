use std::time::{Duration, UNIX_EPOCH};

use crate::clock::{rfc3339, rfc3339_utc};

/// The expected strings are what Go's `time.Unix(s, n).UTC().Format(time.RFC3339Nano)` prints.
#[test]
fn times_are_written_as_the_go_host_writes_them() {
    for (secs, nanos, want) in [
        (0, 0, "1970-01-01T00:00:00Z"),
        (1_700_000_000, 0, "2023-11-14T22:13:20Z"),
        (951_868_799, 0, "2000-02-29T23:59:59Z"),
        (1_700_000_000, 123_456_789, "2023-11-14T22:13:20.123456789Z"),
        (1_700_000_000, 500_000_000, "2023-11-14T22:13:20.5Z"),
        (1_700_000_000, 1_000, "2023-11-14T22:13:20.000001Z"),
        (1_700_000_000, 1, "2023-11-14T22:13:20.000000001Z"),
    ] {
        assert_eq!(rfc3339_utc(UNIX_EPOCH + Duration::new(secs, nanos)), want);
    }
}

/// An instant before 1970, which only the signed form can name.
#[test]
fn a_time_before_1970_is_written_by_its_seconds() {
    assert_eq!(rfc3339(-1, 0), "1969-12-31T23:59:59Z");
    assert_eq!(rfc3339(-86_401, 500_000_000), "1969-12-30T23:59:59.5Z");
}
