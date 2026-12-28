//! The orders and the activity filter of a workspace's list (FUG-693). Every order is a string per
//! row that sorts the list newest or first last: the greater, the higher it stands, so that one
//! floor and one comparison serve all of them.

use std::fmt::Write;

use fugue_interaction::fold_title;
use fugue_proto::generated::fugue::vendors::v1 as pb;

use super::rows::{cursor, Row};

/// The most bytes of a title's key that order it: with the creation it stays under the limit of a
/// floor. Titles that agree this far stand by their creation.
const NAME_KEY_BYTES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Order {
    Created,
    Activity,
    Name,
}

/// What the request asks for; a value this host does not know is the default.
pub(super) fn of(request: &pb::ListSessionTreeRequest) -> Order {
    match request.sort.as_known() {
        Some(pb::SessionSort::SESSION_SORT_ACTIVITY) => Order::Activity,
        Some(pb::SessionSort::SESSION_SORT_NAME) => Order::Name,
        _ => Order::Created,
    }
}

/// The oldest activity the filter lets through: the client's bound (the start of the person's day),
/// else that many days before the host's clock. `None` with no filter.
pub(super) fn since(request: &pb::ListSessionTreeRequest, now: jiff::Timestamp) -> Option<jiff::Timestamp> {
    if request.active_since_unix_ms > 0 {
        return jiff::Timestamp::from_millisecond(request.active_since_unix_ms).ok();
    }
    let days = i64::from(request.active_within_days);
    let ago = jiff::SignedDuration::from_secs(days.saturating_mul(86400));
    (days > 0).then(|| now.checked_sub(ago).unwrap_or(jiff::Timestamp::MIN))
}

/// A title as people sort it: no case, no accents, and a run of digits by its value. No byte is 0.
fn name_key(title: &str) -> Vec<u8> {
    let folded = fold_title(title);
    let mut key = Vec::with_capacity(folded.len());
    let mut chars = folded.chars().filter(|c| *c != '\0').peekable();
    while let Some(c) = chars.next() {
        if !c.is_ascii_digit() {
            key.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            continue;
        }
        let mut digits = String::from(c);
        while let Some(next) = chars.next_if(char::is_ascii_digit) {
            digits.push(next);
        }
        let value = digits.trim_start_matches('0');
        // Where a digit sorts, then how long the number is, then the number.
        key.push(b'0');
        key.push(u8::try_from(value.len()).unwrap_or(u8::MAX - 1).saturating_add(1));
        key.extend_from_slice(value.as_bytes());
    }
    key.truncate(NAME_KEY_BYTES);
    key
}

/// The place of a row under `order`. Rows come in with their place by creation.
fn place(order: Order, row: &Row) -> String {
    match order {
        Order::Created => row.cursor.clone(),
        Order::Activity => cursor(row.active, &row.cursor),
        Order::Name => {
            // Turned round, the end included, so that the first name is the greatest string.
            let key = name_key(&row.wire.title).into_iter().chain([0]);
            let mut turned = String::with_capacity(2 * (NAME_KEY_BYTES + 1) + 1 + row.cursor.len());
            for byte in key {
                // A write to a `String` cannot fail.
                let _ = write!(turned, "{:02x}", u8::MAX - byte);
            }
            turned.push('/');
            turned.push_str(&row.cursor);
            turned
        }
    }
}

/// Gives every row its place under `order` and puts them in it.
pub(super) fn sort(order: Order, rows: &mut [Row]) {
    if order == Order::Created {
        return;
    }
    for row in rows.iter_mut() {
        row.cursor = place(order, row);
    }
    rows.sort_by(|a, b| b.cursor.cmp(&a.cursor));
}
