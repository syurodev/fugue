//! Unit tests for DB-14 formatting, FK arrow rules, sorting, and the ES-E01 50,000-row measurement (FUG-531).

use std::time::Instant;

use fugue_store::{DbColumn, DbForeignKey, DbIdent, DbObjectKind, DbResultColumn, DbRow, DbTableDescription, DbValue, DbValueKind};
use ui_kit::{CellTone, GridSource};

use super::format::{build_fk_jump, cell_can_jump, describe_column_index, format_cell, format_count, is_numeric_type};
use super::TableGridSource;

fn val(kind: DbValueKind, text: &str) -> DbValue {
    DbValue { kind, text: text.to_owned(), ..Default::default() }
}

fn sample_fk_desc() -> DbTableDescription {
    DbTableDescription {
        schema: DbIdent::of("public".to_owned()),
        name: DbIdent::of("orders".to_owned()),
        kind: DbObjectKind::Table,
        columns: vec![
            DbColumn { name: DbIdent::of("id".to_owned()), col_type: "bigint".to_owned(), ..Default::default() },
            DbColumn { name: DbIdent::of("customer_id".to_owned()), col_type: "bigint".to_owned(), ..Default::default() },
            DbColumn { name: DbIdent::of("note".to_owned()), col_type: "text".to_owned(), ..Default::default() },
        ],
        foreign_keys: vec![DbForeignKey {
            name: "orders_customer_fk".to_owned(),
            outgoing: true,
            schema: DbIdent::of("public".to_owned()),
            table: DbIdent::of("orders".to_owned()),
            columns: vec![DbIdent::of("customer_id".to_owned())],
            ref_schema: DbIdent::of("public".to_owned()),
            ref_table: DbIdent::of("customers".to_owned()),
            ref_columns: vec![DbIdent::of("id".to_owned())],
            ..Default::default()
        }],
        estimated_rows: 1200,
        ..Default::default()
    }
}

#[test]
fn null_differs_from_empty_and_types_format_per_db14() {
    let v_null = val(DbValueKind::Null, "");
    let null_cell = format_cell(&v_null, false);
    assert_eq!(null_cell.tone, CellTone::Null);
    assert_eq!(null_cell.text.as_ref(), "");

    let v_empty = val(DbValueKind::Text, "");
    let empty_cell = format_cell(&v_empty, false);
    assert_eq!(empty_cell.tone, CellTone::Empty);
    assert_eq!(empty_cell.text.as_ref(), "");

    let v_num = DbValue { kind: DbValueKind::Int, int_value: 42, ..Default::default() };
    let num = format_cell(&v_num, false);
    assert_eq!(num.tone, CellTone::Number);
    assert_eq!(num.text.as_ref(), "42");

    let v_bin = DbValue { kind: DbValueKind::Binary, text: "deadbeef".to_owned(), length: 128, ..Default::default() };
    let bin = format_cell(&v_bin, false);
    assert_eq!(bin.tone, CellTone::Muted);
    assert_eq!(bin.text.as_ref(), "0xdeadbeef (128 B)");

    let v_cut = DbValue { kind: DbValueKind::Text, text: "abc".to_owned(), truncated: true, length: 99999, ..Default::default() };
    let cut = format_cell(&v_cut, false);
    assert_eq!(cut.tone, CellTone::Normal);
    assert!(cut.cut);

    assert!(is_numeric_type("numeric(10,2)"));
    assert!(is_numeric_type("BIGINT"));
    assert!(!is_numeric_type("text"));
    assert_eq!(format_count(1234567), "1,234,567");
}

#[test]
fn outgoing_fk_arrow_hidden_when_null_or_cut_and_builds_jump() {
    let desc = sample_fk_desc();
    let cols = vec![
        DbResultColumn { name: "id".to_owned(), type_name: "bigint".to_owned(), ..Default::default() },
        DbResultColumn { name: "customer_id".to_owned(), type_name: "bigint".to_owned(), ..Default::default() },
        DbResultColumn { name: "note".to_owned(), type_name: "text".to_owned(), ..Default::default() },
    ];
    let ok_row = DbRow {
        cells: vec![
            DbValue { kind: DbValueKind::Int, int_value: 10, ..Default::default() },
            DbValue { kind: DbValueKind::Int, int_value: 99, ..Default::default() },
            val(DbValueKind::Text, "hi"),
        ],
    };
    assert!(cell_can_jump(Some(&desc), &ok_row, 1, &cols));
    assert!(!cell_can_jump(Some(&desc), &ok_row, 0, &cols));
    let Some((fk, jump)) = build_fk_jump(&desc, &ok_row, 1, &cols) else { panic!("expected fk jump") };
    assert_eq!(fk.ref_table.name, "customers");
    assert_eq!(jump.foreign_key, "orders_customer_fk");
    assert_eq!(jump.values.len(), 1);
    assert_eq!(jump.values[0].int_value, 99);

    let null_row = DbRow { cells: vec![ok_row.cells[0].clone(), val(DbValueKind::Null, ""), val(DbValueKind::Text, "")] };
    assert!(!cell_can_jump(Some(&desc), &null_row, 1, &cols));

    let cut_row = DbRow {
        cells: vec![
            ok_row.cells[0].clone(),
            DbValue { kind: DbValueKind::Text, text: "99".to_owned(), truncated: true, ..Default::default() },
            val(DbValueKind::Text, ""),
        ],
    };
    assert!(!cell_can_jump(Some(&desc), &cut_row, 1, &cols));
    assert_eq!(describe_column_index(Some(&desc), &cols[1]), Some(1));
}

#[test]
fn es_e01_50000_rows_by_30_columns_scroll_sample() {
    const ROWS: usize = 50_000;
    const COLS: usize = 30;
    let columns: Vec<DbResultColumn> = (0..COLS)
        .map(|c| DbResultColumn {
            name: format!("col_{c}"),
            type_name: if c % 3 == 0 { "bigint".to_owned() } else { "text".to_owned() },
            ..Default::default()
        })
        .collect();
    let rows: Vec<DbRow> = (0..ROWS)
        .map(|r| DbRow {
            cells: (0..COLS)
                .map(|c| {
                    if c % 3 == 0 {
                        DbValue { kind: DbValueKind::Int, int_value: (r * COLS + c) as i64, ..Default::default() }
                    } else {
                        DbValue { kind: DbValueKind::Text, text: "sample".to_owned(), ..Default::default() }
                    }
                })
                .collect(),
        })
        .collect();
    let t_load = Instant::now();
    let mut source = TableGridSource::default();
    source.set_test_data(columns, rows, None);
    let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;

    let t_scroll = Instant::now();
    let mut touched = 0usize;
    for start in (0..ROWS).step_by(500) {
        for r in start..(start + 30).min(ROWS) {
            for c in 0..12 {
                let cell = source.cell(r, c);
                touched += cell.text.len();
            }
        }
    }
    let scroll_ms = t_scroll.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(source.rows(), ROWS);
    assert_eq!(source.columns(), COLS);
    assert!(touched > 0);
    eprintln!("ES-E01 macOS sample: load={load_ms:.2}ms, 100-viewport-scroll={scroll_ms:.2}ms, cols={COLS}, rows={ROWS}");
}
