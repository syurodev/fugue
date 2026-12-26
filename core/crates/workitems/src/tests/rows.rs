//! Every row of the eight tables, a sealed column as its bytes and its plaintext.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use fugue_storage::rusqlite::types::Value as Sql;
use fugue_storage::rusqlite::{params_from_iter, Connection};
use fugue_vault::{RecordBinding, Vault};
use serde_json::{json, Map, Value};

use super::Fixture;

/// Table, columns, order, and the record type of its sealed column.
const TABLES: [(&str, &str, &str, &str); 8] = [
    (
        "work_items",
        "item_id, kind, external_key, external_site, board_key, workspace_id, status_category, archived_at, revision, created_at, updated_at, sealed",
        "item_id",
        "workitems.item",
    ),
    ("work_item_roots", "item_id, root_name", "item_id, root_name", ""),
    ("work_item_snapshots", "item_id, source, status_name, status_category, fetched_at, sealed", "item_id", "workitems.snapshot"),
    ("work_item_links", "link_id, item_id, target_kind, target_ref, source, state, first_at, last_at", "link_id", ""),
    ("work_item_steps", "step_id, item_id, position, done, sealed", "step_id", "workitems.step"),
    ("work_item_notes", "item_id, revision, sealed", "item_id", "workitems.note"),
    ("work_item_boards", "workspace_id, key_prefix, next_number, revision", "workspace_id", ""),
    ("work_item_events", "seq, item_id, workspace_id, kind, at", "seq", ""),
];

fn read(conn: &Connection, vault: &Vault) -> Value {
    let mut out = Map::new();
    for (table, columns, order, record_type) in TABLES {
        let names: Vec<&str> = columns.split(", ").collect();
        let mut statement = conn.prepare(&format!("SELECT {columns} FROM {table} ORDER BY {order}")).unwrap();
        let rows = statement.query_map([], |row| (0..names.len()).map(|at| row.get::<_, Sql>(at)).collect::<Result<Vec<_>, _>>()).unwrap();
        let mut list = Vec::new();
        for row in rows {
            let row = row.unwrap();
            let id = match row.first() {
                Some(Sql::Text(id)) => id.clone(),
                _ => String::new(),
            };
            let values = row.into_iter().zip(&names).map(|(value, name)| match value {
                Sql::Null => Value::Null,
                Sql::Integer(number) => json!(number),
                Sql::Real(number) => json!(number),
                Sql::Text(text) => json!(text),
                Sql::Blob(sealed) => {
                    assert_eq!(*name, "sealed");
                    let plain = match sealed.is_empty() {
                        true => String::new(),
                        false => {
                            let binding = RecordBinding { record_type, record_id: &id, key_id: "v1" };
                            String::from_utf8(vault.open_record(binding, &sealed).unwrap().reveal().clone()).unwrap()
                        }
                    };
                    json!({"sealed": STANDARD.encode(sealed), "plain": plain})
                }
            });
            list.push(Value::Array(values.collect()));
        }
        out.insert(table.to_owned(), Value::Array(list));
    }
    Value::Object(out)
}

fn write(conn: &Connection, rows: &Value) {
    for (table, columns, _, _) in TABLES {
        let marks = vec!["?"; columns.split(", ").count()].join(", ");
        let insert = format!("INSERT INTO {table} ({columns}) VALUES ({marks})");
        for row in rows[table].as_array().unwrap() {
            let values = row.as_array().unwrap().iter().map(|value| match value {
                Value::Null => Sql::Null,
                Value::Number(number) => Sql::Integer(number.as_i64().unwrap()),
                Value::String(text) => Sql::Text(text.clone()),
                Value::Object(sealed) => Sql::Blob(STANDARD.decode(sealed["sealed"].as_str().unwrap()).unwrap()),
                other => panic!("unexpected cell {other}"),
            });
            conn.execute(&insert, params_from_iter(values)).unwrap();
        }
    }
}

impl Fixture {
    /// The rows of the eight tables; the vault must be unlocked if any is sealed.
    pub(crate) async fn rows(&self) -> Value {
        let vault = self.vault.clone();
        self.store.call(move |conn| Ok(read(conn, &vault))).await.unwrap()
    }

    pub(crate) async fn load_rows(&self, rows: Value) {
        self.store
            .call(move |conn| {
                write(conn, &rows);
                Ok(())
            })
            .await
            .unwrap();
    }
}

/// The rows without the sealed bytes, which differ from one run to the next.
pub(crate) fn without_sealed_bytes(rows: &Value) -> Value {
    let mut rows = rows.clone();
    for table in rows.as_object_mut().unwrap().values_mut() {
        for row in table.as_array_mut().unwrap() {
            for cell in row.as_array_mut().unwrap() {
                if let Some(sealed) = cell.as_object_mut() {
                    sealed.retain(|key, _| key == "plain");
                }
            }
        }
    }
    rows
}
