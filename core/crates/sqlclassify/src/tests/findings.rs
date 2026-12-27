//! The statements of the security review of the port: each is one the Go host reads more freely.

use crate::{classify, denied, redact, split, Dialect, Kind};

const NEVER: &dyn Fn(&str) -> bool = &|_| false;

fn is_denied(sql: &str, d: Dialect) -> bool {
    denied(sql, d).is_some()
}

#[test]
fn a_denied_name_behind_a_continued_escape_string_is_seen() {
    for name in ["\"pg_read_file\" /*'*/ ('/etc/passwd')", "\"pg_reload_conf\" /*'*/ ()"] {
        let sql = format!("SELECT E'a'\n'\\'' , {name}");
        assert!(is_denied(&sql, Dialect::Postgres), "{sql:?}");
    }
}

#[test]
fn every_way_of_writing_a_unicode_name_is_seen() {
    for sql in [
        "SELECT U&\"pg_reload_conf\" UESCAPE '!' ()",
        "SELECT U&\"pg_notify\" UESCAPE '!' ('c', 'x')",
        "SELECT U&\"!0070g_read_file\" UESCAPE E'!' ('/etc/passwd')",
        "SELECT U&\"!0070g_read_file\" UESCAPE ''\n'!' ('/etc/passwd')",
        "SHOW U&\"data_directory\"",
        "SHOW U&\"all\"",
    ] {
        assert!(is_denied(sql, Dialect::Postgres), "{sql:?}");
    }
}

#[test]
fn every_way_a_mysql_server_may_read_the_quotes_is_seen() {
    for sql in [
        "SELECT \"load_file\"('/etc/passwd')",
        "SELECT \"sleep\"(100)",
        "SELECT * FROM \"mysql\".\"user\"",
        "SELECT * FROM mysql.\"user\"",
        "SELECT '\\' , `load_file` /*'*/ ('/etc/passwd')",
    ] {
        assert!(is_denied(sql, Dialect::MySql), "{sql:?}");
    }
}

#[test]
fn a_write_behind_backslash_n_is_not_a_read() {
    for sql in [
        "SELECT \\NINTO OUTFILE '/tmp/x'",
        "SELECT \\NINTO @v",
        "SELECT 1 FROM t WHERE a <=> \\NFOR UPDATE",
        "SELECT 1 FROM t WHERE a <=> \\NLOCK IN SHARE MODE",
    ] {
        assert_ne!(classify(sql, Dialect::MySql), Kind::Read, "{sql:?}");
    }
}

#[test]
fn an_explain_that_writes_is_not_a_read() {
    for (sql, d) in [
        ("EXPLAIN ANALYZE (SELECT * FROM t FOR UPDATE)", Dialect::Postgres),
        ("EXPLAIN ANALYZE (SELECT * FROM t FOR UPDATE)", Dialect::MySql),
        ("EXPLAIN FORMAT=JSON INTO @table DELETE FROM t", Dialect::MySql),
    ] {
        assert_ne!(classify(sql, d), Kind::Read, "{d:?} {sql:?}");
    }
    assert_eq!(classify("EXPLAIN ANALYZE (SELECT * FROM t FOR UPDATE)", Dialect::MySql), Kind::Write);
    for sql in ["DESC ANALYZE (SELECT 1 FOR UPDATE)", "DESCRIBE FORMAT=JSON INTO @v SELECT 1"] {
        assert_eq!(classify(sql, Dialect::MySql), Kind::Unknown, "{sql:?}");
    }
    assert_eq!(classify("EXPLAIN SELECT REPLACE(a, 'x', 'y') FROM t", Dialect::MySql), Kind::Read);
}

#[test]
fn names_a_server_may_take_for_denied_ones_are_denied() {
    for sql in [
        "SELECT ſleep(5)",
        "SELECT load_fíle('x')",
        "SELECT load_fi\u{301}le('x')",
        "SELECT ſléép(5)",
        "SELECT lóád_fíle('x')",
        "SELECT geť_lóčk('a',1)",
    ] {
        assert!(is_denied(sql, Dialect::MySql), "{sql:?}");
    }
    assert!(!is_denied("SELECT café FROM thé", Dialect::MySql));
    assert!(is_denied("SELECT * FROM information_schema.user_mapping_options", Dialect::Postgres));
    // `sql_mode=MSSQL` quotes with brackets: such a text proves nothing.
    assert_ne!(classify("SELECT [ ' ] INTO @v # '", Dialect::MySql), Kind::Read);
}

#[test]
fn only_the_statements_a_run_takes_are_read() {
    let sql = "a;".repeat(1 << 19);
    for d in [Dialect::Postgres, Dialect::MySql] {
        let statements = split(&sql, d);
        assert_eq!(statements.len(), 1001, "{d:?}");
        assert_eq!(statements.last().map(|s| s.kind), Some(Kind::Unknown));
    }
    let sql = format!("{}DELETE FROM t; SELECT pg_sleep(1)", "SELECT 1;".repeat(1000));
    assert_eq!(split(&sql, Dialect::Postgres).last().map(|s| s.kind), Some(Kind::Unknown));
    assert!(!redact(&format!("{}SET PASSWORD = 'hunter2'", "SELECT 1;".repeat(1000)), Dialect::MySql, NEVER).contains("hunter2"));
}

/// No statement here leaves the password readable, in either dialect.
#[test]
fn no_way_of_writing_a_password_keeps_it() {
    let statements = [
        "-- ALTER ROLE u PASSWORD 'hunter2'",
        "SELECT 1 -- hunter2",
        "/* postgres://u:hunter2@h/db */ SELECT 1",
        "DO $$ BEGIN ALTER ROLE u PASSWORD 'hunter2'; END $$",
        "PREPARE s FROM 'ALTER USER u IDENTIFIED BY \"hunter2\"'",
        "SET password = crypt('hunter2', gen_salt('bf'))",
        "SET password = MD5('hunter2')",
        "SET password = BINARY 'hunter2'",
        "SET password = 'a' + 'hunter2'",
        "SELECT * FROM users WHERE md5('hunter2') = password",
        "SELECT * FROM users u WHERE crypt('hunter2', salt) = u.password",
        "SELECT * FROM users WHERE 'hunter2' <> password",
        "SELECT * FROM users WHERE 'hunter2' LIKE password",
        "SELECT 'hunter2' AS password",
        "SELECT 'hunter2' password FROM t",
        "SELECT * FROM users WHERE password IS DISTINCT FROM 'hunter2'",
        "SELECT * FROM users WHERE password IS NOT DISTINCT FROM 'hunter2'",
        "SELECT * FROM users WHERE md5('hunter2') IS DISTINCT FROM password",
        "UPDATE users SET password = source.prefix || 'hunter2' FROM source",
        "UPDATE users SET password = password('a') || 'hunter2'",
        "UPDATE users SET password = ? || 'hunter2'",
        "UPDATE users SET password = $1 || 'hunter2'",
        "UPDATE users SET password = $1||'hunter2'",
        "UPDATE users SET password = @p || 'hunter2'",
        "UPDATE users SET password = 1 || 'hunter2'",
        "UPDATE users SET password = NULL || 'hunter2'",
        "UPDATE users SET password = 'a' COLLATE \"C\" || 'hunter2'",
        "SELECT password(x) || 'hunter2'",
        "SET password = _utf8mb4 'hunter2'",
        "SELECT dblink('host=h password=' || 'hunter2', 'SELECT 1')",
        "SELECT f(password => 'hunter2')",
        "SET password := 'hunter2'",
        "ALTER ROLE u PASSWORD \"hunter2\"",
        "ALTER USER u IDENTIFIED BY `hunter2`",
        "ALTER USER u IDENTIFIED BY hunter2",
        "ALTER ROLE u PASSWORD 'hun'hunter2;2 more'",
        "SELECT 'host=h passwd=hunter2",
        "SELECT 'host=h passwd=hunter2'",
        "SELECT 1 /*! , 'hunter2' */",
        "UPDATE users SET pwd = sha2('hunter2', 256)",
        "INSERT INTO users (name, password) VALUES ('a', 'hunter2')",
        "INSERT INTO users (name, password) VALUES ('a', md5('hunter2'))",
        "SELECT * FROM users WHERE password LIKE 'hunter2%'",
        "SELECT * FROM users WHERE password NOT IN ('hunter2')",
        "SELECT * FROM users u WHERE 'hunter2' = u.password",
        "SELECT crypt('hunter2', u.password) FROM users u",
        "UPDATE t SET \"password\" = 'hunter2'",
        "SELECT E''\n'\\' , U&\"passwor!0064\" UESCAPE '!' 'hunter2' --'",
    ];
    for sql in statements {
        for d in [Dialect::Postgres, Dialect::MySql] {
            let out = redact(sql, d, NEVER);
            assert!(!out.contains("hunter2"), "{d:?} {sql:?} gave {out:?}");
        }
    }
}

/// What is understood keeps its shape: only the literal goes.
#[test]
fn ordinary_statements_about_passwords_stay_readable() {
    for (sql, kept) in [
        ("ALTER ROLE u PASSWORD 'hunter2' VALID UNTIL 'infinity'", "ALTER ROLE u PASSWORD '«redacted»' VALID UNTIL 'infinity'"),
        ("SELECT password FROM users WHERE id = 1", "SELECT password FROM users WHERE id = 1"),
        ("SELECT id FROM users WHERE password IS NOT NULL", "SELECT id FROM users WHERE password IS NOT NULL"),
        ("UPDATE users SET password = ? WHERE id = 'a'", "UPDATE users SET password = ? WHERE id = 'a'"),
        (
            "CREATE USER u IDENTIFIED WITH mysql_native_password BY 'hunter2'",
            "CREATE USER u IDENTIFIED WITH mysql_native_password BY '«redacted»'",
        ),
        ("SELECT 1 -- daily", "SELECT 1 /* «redacted» */"),
        ("SELECT hash AS password FROM t", "SELECT hash AS password FROM t"),
        ("SELECT id FROM t WHERE name = 'a' AND password IS NULL", "SELECT id FROM t WHERE name = 'a' AND password IS NULL"),
        ("UPDATE u SET password = s.hash, x = 'a' FROM s", "UPDATE u SET password = s.hash, x = 'a' FROM s"),
        ("UPDATE u SET password = @p WHERE id = 1", "UPDATE u SET password = @p WHERE id = 1"),
        ("SELECT * FROM u WHERE password = ? AND id = 'a'", "SELECT * FROM u WHERE password = ? AND id = 'a'"),
        ("/*!40101 SET SQL_MODE=0 */", "/*!40101 SET SQL_MODE=0 */"),
    ] {
        assert_eq!(redact(sql, Dialect::MySql, NEVER), kept, "{sql:?}");
    }
}

/// What is not read is refused to the agent and not kept.
#[test]
fn what_follows_the_last_statement_read_is_denied_and_withheld() {
    let sql = format!("{}SELECT pg_read_file('hunter2') -- hunter2", "SELECT 1;".repeat(1000));
    for d in [Dialect::Postgres, Dialect::MySql] {
        assert_eq!(denied(&sql, d).as_deref(), Some("UNSCANNED"), "{d:?}");
        let kept = redact(&sql, d, NEVER);
        assert!(!kept.contains("hunter2") && kept.ends_with("-- statement withheld: it may hold a password"), "{d:?}");
    }
    let all_read = "SELECT 1;".repeat(1000);
    assert_eq!(denied(&all_read, Dialect::Postgres), None);
}
