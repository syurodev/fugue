//! Every vendor row as text. Payload IDs are random, so each is replaced by its insertion order,
//! and sealed bytes by their length.

use fugue_platform::errcode::Error;
use fugue_storage::rusqlite::{Connection, Params};
use fugue_storage::{db_error, Store};

const TABLES: [&str; 8] = [
    "vendor_sessions",
    "vendor_turns",
    "vendor_events",
    "vendor_transcript_items",
    "vendor_payloads",
    "vendor_session_keys",
    "vendor_purges",
    "vendor_session_changes",
];

fn column(conn: &Connection, query: &str, values: impl Params) -> Result<Vec<String>, Error> {
    let failed = |err| db_error("dump the tables", err);
    let mut statement = conn.prepare(query).map_err(failed)?;
    let rows = statement.query_map(values, |row| row.get(0)).map_err(failed)?;
    rows.collect::<Result<_, _>>().map_err(failed)
}

fn rows(conn: &mut Connection) -> Result<Vec<String>, Error> {
    let ids = column(conn, "SELECT payload_id FROM vendor_payloads ORDER BY rowid", [])?;
    let mut out = Vec::new();
    for table in TABLES {
        let columns = column(conn, "SELECT name FROM pragma_table_info(?) ORDER BY cid", [table])?;
        let fields: Vec<String> = columns
            .iter()
            .map(|name| match name.as_str() {
                "envelope" | "wrapped_key" => format!("'{name}=' || quote(length({name}))"),
                _ => format!("'{name}=' || quote({name})"),
            })
            .collect();
        let query = format!("SELECT {} FROM {table} ORDER BY rowid", fields.join(" || ' ' || "));
        for mut row in column(conn, &query, [])? {
            for (at, id) in ids.iter().enumerate() {
                row = row.replace(id, &format!("payload-{at}"));
            }
            // One line each for the reader of the pipe.
            out.push(format!("{table}: {}", row.replace('\n', "\\n")));
        }
    }
    Ok(out)
}

pub(crate) async fn dump(store: &Store) -> Result<Vec<String>, Error> {
    store.call(rows).await
}
