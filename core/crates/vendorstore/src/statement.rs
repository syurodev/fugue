//! The statements of the append path, prepared once per connection and reused.

use fugue_storage::rusqlite::{Connection, Params, Result, Row};

/// Above the number of distinct statements run through here, so that none evicts another.
pub(crate) const CACHED_STATEMENTS: usize = 64;

pub(crate) fn execute(conn: &Connection, sql: &str, params: impl Params) -> Result<usize> {
    conn.prepare_cached(sql)?.execute(params)
}

pub(crate) fn query_row<T>(conn: &Connection, sql: &str, params: impl Params, read: impl FnOnce(&Row<'_>) -> Result<T>) -> Result<T> {
    conn.prepare_cached(sql)?.query_row(params, read)
}
