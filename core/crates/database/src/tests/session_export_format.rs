//! Format, formula-injection, decimal quoting, and byte-limit tests for result exports.

use crate::export::{is_decimal, neutralize, ExportFormatter, MAX_EXPORT_BYTES};
use crate::pg::value::{DbValue, DbValueKind, ResultColumn};
use crate::ExportFormat;

fn col(name: &str) -> ResultColumn {
    ResultColumn::basic(name.to_owned(), "text".to_owned())
}

fn val_null() -> DbValue {
    DbValue::null()
}

fn val_bool(b: bool) -> DbValue {
    DbValue::bool(b)
}

fn val_int(n: i64) -> DbValue {
    DbValue::int(n)
}

fn val_text(kind: DbValueKind, s: &str) -> DbValue {
    DbValue { kind, bool_value: false, int_value: 0, text: s.to_owned(), length: s.len() as i64, truncated: false }
}

fn render(format: ExportFormat, omit_header: bool, table: &[&str], cols: &[ResultColumn], rows: &[Vec<DbValue>]) -> String {
    let mut fmt = ExportFormatter::new(format, omit_header, table.iter().map(|s| (*s).to_owned()).collect());
    fmt.header(cols).unwrap();
    for row in rows {
        fmt.row(row).unwrap();
    }
    fmt.footer().unwrap();
    assert_eq!(fmt.rows(), rows.len() as i64);
    let out = fmt.drain_remaining().unwrap_or_default();
    assert_eq!(fmt.bytes(), out.len() as i64);
    String::from_utf8(out).unwrap()
}

#[test]
fn csv_and_tsv_formula_injection_and_quoting() {
    let cols = [col("=x"), col("note")];
    let rows = vec![
        vec![val_int(-5), val_text(DbValueKind::Text, "=1+1")],
        vec![val_text(DbValueKind::Decimal, "-3.50"), val_text(DbValueKind::Text, "-5")],
        vec![val_text(DbValueKind::Float, "-Infinity"), val_text(DbValueKind::Text, "+84")],
        vec![val_text(DbValueKind::Text, " =1"), val_text(DbValueKind::Text, "@x")],
        vec![val_text(DbValueKind::Text, "a=1"), val_text(DbValueKind::Text, "a,\"b\"\nc")],
        vec![val_text(DbValueKind::Text, "\tlead"), val_text(DbValueKind::Text, "\rcr")],
        vec![val_null(), val_text(DbValueKind::Text, "\\.")],
    ];
    let csv = render(ExportFormat::Csv, false, &[], &cols, &rows);
    let want_csv = "'=x,note\n\
        -5,'=1+1\n\
        -3.50,'-5\n\
        '-Infinity,'+84\n\
        \" =1\",'@x\n\
        a=1,\"a,\"\"b\"\"\nc\"\n\
        '\tlead,\"'\rcr\"\n\
        ,\"\\.\"\n";
    assert_eq!(csv, want_csv);

    let tsv = render(ExportFormat::Tsv, false, &[], &cols, &rows);
    let want_tsv = "'=x\tnote\n\
        -5\t'=1+1\n\
        -3.50\t'-5\n\
        '-Infinity\t'+84\n\
        \x20=1\t'@x\n\
        a=1\ta,\"b\"\\nc\n\
        '\\tlead\t'\\rcr\n\
        \t\\\\.\n";
    assert_eq!(tsv, want_tsv);

    let csv_no_hdr = render(ExportFormat::Csv, true, &[], &cols, &rows[..1]);
    assert_eq!(csv_no_hdr, "-5,'=1+1\n");
    let tsv_no_hdr = render(ExportFormat::Tsv, true, &[], &cols, &rows[..1]);
    assert_eq!(tsv_no_hdr, "-5\t'=1+1\n");
}

#[test]
fn formula_neutralize_exact_lists() {
    assert_eq!(neutralize(DbValueKind::Text, "=1+1"), "'=1+1");
    assert_eq!(neutralize(DbValueKind::Text, "-5"), "'-5");
    assert_eq!(neutralize(DbValueKind::Text, "+84"), "'+84");
    assert_eq!(neutralize(DbValueKind::Text, "@x"), "'@x");
    assert_eq!(neutralize(DbValueKind::Float, "-Infinity"), "'-Infinity");
    assert_eq!(neutralize(DbValueKind::Text, "=x"), "'=x");

    assert_eq!(neutralize(DbValueKind::Int, "-5"), "-5");
    assert_eq!(neutralize(DbValueKind::Decimal, "-3.50"), "-3.50");
    assert_eq!(neutralize(DbValueKind::Text, " =1"), " =1");
    assert_eq!(neutralize(DbValueKind::Text, "a=1"), "a=1");
}

#[test]
fn json_markdown_and_sql_formats_and_no_formula_prefix() {
    let long_hex = "ab".repeat(80);
    let cols = [col("id"), col("id"), col("=x")];
    let rows = vec![
        vec![val_int(-5), val_bool(true), val_text(DbValueKind::Text, "=1+1 | \"q\"\n<b>&`[]!")],
        vec![val_text(DbValueKind::BigInt, "9007199254740993"), val_null(), val_text(DbValueKind::Text, "back\\slash")],
        vec![val_text(DbValueKind::Binary, &long_hex), val_text(DbValueKind::Decimal, "-3.50"), val_text(DbValueKind::Float, "-Infinity")],
        vec![val_text(DbValueKind::Text, "+84"), val_text(DbValueKind::Text, "@x"), val_text(DbValueKind::Decimal, "NaN")],
        vec![val_text(DbValueKind::Text, "it's"), val_text(DbValueKind::Json, "{\"a\":1}"), val_text(DbValueKind::Text, "-5")],
    ];

    let json = render(ExportFormat::Json, false, &[], &cols, &rows);
    let want_json = format!(
        "[\n\
        {{\"id\":-5,\"id_2\":true,\"=x\":\"=1+1 | \\\"q\\\"\\n<b>&`[]!\"}},\n\
        {{\"id\":\"9007199254740993\",\"id_2\":null,\"=x\":\"back\\\\slash\"}},\n\
        {{\"id\":\"{long_hex}\",\"id_2\":\"-3.50\",\"=x\":\"-Infinity\"}},\n\
        {{\"id\":\"+84\",\"id_2\":\"@x\",\"=x\":\"NaN\"}},\n\
        {{\"id\":\"it's\",\"id_2\":\"{{\\\"a\\\":1}}\",\"=x\":\"-5\"}}\n\
        ]\n"
    );
    assert_eq!(json, want_json);

    let empty_json = render(ExportFormat::Json, false, &[], &[col("a")], &[]);
    assert_eq!(empty_json, "[]\n");

    let md = render(ExportFormat::Markdown, false, &[], &cols, &rows);
    let want_md = format!(
        "| id | id | =x |\n\
        | --- | --- | --- |\n\
        | -5 | true | =1+1 \\| \"q\"<br>&lt;b>&amp;\\`\\[\\]\\! |\n\
        | 9007199254740993 | NULL | back\\\\slash |\n\
        | {long_hex} | -3.50 | -Infinity |\n\
        | +84 | @x | NaN |\n\
        | it's | {{\"a\":1}} | -5 |\n"
    );
    assert_eq!(md, want_md);

    let sql = render(ExportFormat::Sql, false, &["public", "t\"x"], &cols, &rows);
    let want_sql = format!(
        "INSERT INTO \"public\".\"t\"\"x\" (\"id\", \"id\", \"=x\") VALUES (-5, TRUE, '=1+1 | \"q\"\n<b>&`[]!');\n\
        INSERT INTO \"public\".\"t\"\"x\" (\"id\", \"id\", \"=x\") VALUES (9007199254740993, NULL, E'back\\\\slash');\n\
        INSERT INTO \"public\".\"t\"\"x\" (\"id\", \"id\", \"=x\") VALUES (decode('{long_hex}', 'hex'), -3.50, '-Infinity');\n\
        INSERT INTO \"public\".\"t\"\"x\" (\"id\", \"id\", \"=x\") VALUES ('+84', '@x', 'NaN');\n\
        INSERT INTO \"public\".\"t\"\"x\" (\"id\", \"id\", \"=x\") VALUES ('it''s', '{{\"a\":1}}', '-5');\n"
    );
    assert_eq!(sql, want_sql);
}

#[test]
fn is_decimal_accepts_only_plain_decimals() {
    for ok in ["0", "-5", "+3.50", ".5", "1e10", "-2.5E-3"] {
        assert!(is_decimal(ok), "expected decimal: {ok}");
    }
    for bad in ["", "-", "+", ".", "NaN", "Infinity", "-Infinity", "0x10", "1_0", "1e", " 1", "1 "] {
        assert!(!is_decimal(bad), "expected non-decimal: {bad}");
    }
}

#[test]
fn formatter_rejects_output_over_four_gib() {
    assert_eq!(MAX_EXPORT_BYTES, 4 << 30);
    let mut fmt = ExportFormatter::with_limit(ExportFormat::Csv, true, Vec::new(), 10);
    fmt.row(&[val_text(DbValueKind::Text, "12345")]).unwrap();
    let err = fmt.row(&[val_text(DbValueKind::Text, "12345")]).unwrap_err();
    assert_eq!(err.code(), fugue_platform::errcode::Code::DatabaseExportTooLarge);
}
