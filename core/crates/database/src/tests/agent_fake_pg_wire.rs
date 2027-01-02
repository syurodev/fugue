//! Wire frame helpers for `agent_fake_pg`.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub(super) async fn finish_startup_auth(s: &mut TcpStream, auth_fail: bool, expect_md5: Option<&str>) -> std::io::Result<bool> {
    if auth_fail {
        send_err_code(s, "28P01", "password authentication failed").await?;
        return Ok(false);
    }
    if let Some(expected_pw) = expect_md5 {
        let salt = [1u8, 2, 3, 4];
        let mut body = Vec::with_capacity(8);
        body.extend_from_slice(&5i32.to_be_bytes());
        body.extend_from_slice(&salt);
        write_frame(s, b'R', &body).await?;
        let tag = s.read_u8().await?;
        let mlen = s.read_i32().await? as usize;
        let mut pbuf = vec![0u8; mlen.saturating_sub(4)];
        s.read_exact(&mut pbuf).await?;
        let got = std::str::from_utf8(pbuf.split(|&b| b == 0).next().unwrap_or(&[])).unwrap_or("");
        let want = postgres_protocol::authentication::md5_hash(b"app", expected_pw.as_bytes(), salt);
        if tag != b'p' || got != want {
            send_err_code(s, "28P01", "password authentication failed").await?;
            return Ok(false);
        }
    }
    write_frame(s, b'R', &0i32.to_be_bytes()).await?;
    Ok(true)
}

pub(super) async fn write_frame(s: &mut TcpStream, tag: u8, body: &[u8]) -> std::io::Result<()> {
    let len = i32::try_from(body.len() + 4).unwrap();
    s.write_u8(tag).await?;
    s.write_all(&len.to_be_bytes()).await?;
    s.write_all(body).await?;
    s.flush().await
}

pub(super) async fn send_param(s: &mut TcpStream, k: &str, v: &str) -> std::io::Result<()> {
    let mut b = Vec::new();
    b.extend_from_slice(k.as_bytes());
    b.push(0);
    b.extend_from_slice(v.as_bytes());
    b.push(0);
    write_frame(s, b'S', &b).await
}

pub(super) async fn send_row_desc_src(s: &mut TcpStream, cols: &[(&str, u32, i16, u32)]) -> std::io::Result<()> {
    let mut b = Vec::new();
    b.extend_from_slice(&i16::try_from(cols.len()).unwrap().to_be_bytes());
    for &(name, table_oid, attr_num, type_oid) in cols {
        b.extend_from_slice(name.as_bytes());
        b.push(0);
        b.extend_from_slice(&table_oid.to_be_bytes());
        b.extend_from_slice(&attr_num.to_be_bytes());
        b.extend_from_slice(&type_oid.to_be_bytes());
        b.extend_from_slice(&(-1i16).to_be_bytes());
        b.extend_from_slice(&(-1i32).to_be_bytes());
        b.extend_from_slice(&0i16.to_be_bytes());
    }
    write_frame(s, b'T', &b).await
}

pub(super) async fn send_row_desc(s: &mut TcpStream, name: &str) -> std::io::Result<()> {
    send_row_desc_src(s, &[(name, 0, 0, 25)]).await
}

pub(super) async fn send_data_row(s: &mut TcpStream, cells: &[Option<String>]) -> std::io::Result<()> {
    let mut b = Vec::new();
    b.extend_from_slice(&i16::try_from(cells.len()).unwrap().to_be_bytes());
    for c in cells {
        match c {
            None => b.extend_from_slice(&(-1i32).to_be_bytes()),
            Some(text) => {
                b.extend_from_slice(&i32::try_from(text.len()).unwrap().to_be_bytes());
                b.extend_from_slice(text.as_bytes());
            }
        }
    }
    write_frame(s, b'D', &b).await
}

pub(super) async fn send_err_code(s: &mut TcpStream, sqlstate: &str, msg: &str) -> std::io::Result<()> {
    let mut b = Vec::new();
    b.push(b'S');
    b.extend_from_slice(b"ERROR\0");
    b.push(b'C');
    b.extend_from_slice(sqlstate.as_bytes());
    b.push(0);
    b.push(b'M');
    b.extend_from_slice(msg.as_bytes());
    b.push(0);
    b.push(0);
    write_frame(s, b'E', &b).await
}

pub(super) async fn send_err(s: &mut TcpStream, msg: &str) -> std::io::Result<()> {
    send_err_code(s, "XX000", msg).await
}

pub(super) async fn send_notice(s: &mut TcpStream, msg: &str) -> std::io::Result<()> {
    let mut b = Vec::new();
    b.push(b'S');
    b.extend_from_slice(b"NOTICE\0");
    b.push(b'M');
    b.extend_from_slice(msg.as_bytes());
    b.push(0);
    b.push(0);
    write_frame(s, b'N', &b).await
}

/// Optional fixture rows for `describe_table` and `table_ddl` queries in fake-PG tests.
pub(super) struct TableFixture {
    pub(super) col_default: String,
    pub(super) index_def: String,
    pub(super) index_col: String,
    pub(super) view_def: String,
    pub(super) is_view: bool,
}

fn pg_array_elem(s: &str) -> String {
    format!("{{\"{}\"}}", s.replace('\\', "\\\\").replace('"', "\\\""))
}

pub(super) async fn describe_table_sql(s: &mut TcpStream, sql: &str) -> std::io::Result<bool> {
    if sql.contains("has_schema_privilege(n.oid, 'USAGE')") && sql.contains("c.reltuples") {
        send_row_desc_src(s, &[("o", 0, 0, 20), ("k", 0, 0, 25), ("r", 0, 0, 701), ("c", 0, 0, 25), ("u", 0, 0, 16)]).await?;
    } else if sql.contains("has_schema_privilege(n.oid, 'USAGE')") && sql.contains("c.relispartition") {
        send_row_desc_src(
            s,
            &[
                ("o", 0, 0, 20),
                ("k", 0, 0, 25),
                ("u", 0, 0, 16),
                ("p", 0, 0, 25),
                ("rls", 0, 0, 16),
                ("frls", 0, 0, 16),
                ("part", 0, 0, 16),
                ("inh", 0, 0, 16),
                ("opts", 0, 0, 25),
            ],
        )
        .await?;
    } else if sql.contains("pg_get_expr(d.adbin, d.adrelid)") && sql.contains("col_description") {
        send_row_desc_src(
            s,
            &[
                ("n", 0, 0, 25),
                ("t", 0, 0, 25),
                ("nu", 0, 0, 16),
                ("d", 0, 0, 25),
                ("hd", 0, 0, 16),
                ("c", 0, 0, 25),
                ("a", 0, 0, 23),
                ("id", 0, 0, 25),
                ("g", 0, 0, 25),
            ],
        )
        .await?;
    } else if sql.contains("pg_get_expr(d.adbin, d.adrelid)") && sql.contains("pg_collation") {
        let cols = [
            ("n", 0, 0, 25),
            ("t", 0, 0, 25),
            ("nu", 0, 0, 16),
            ("d", 0, 0, 25),
            ("hd", 0, 0, 16),
            ("id", 0, 0, 25),
            ("g", 0, 0, 25),
            ("cs", 0, 0, 25),
            ("cn", 0, 0, 25),
            ("ss", 0, 0, 25),
            ("si", 0, 0, 25),
            ("smn", 0, 0, 25),
            ("smx", 0, 0, 25),
            ("sc", 0, 0, 25),
            ("scy", 0, 0, 16),
        ];
        send_row_desc_src(s, &cols).await?;
    } else if sql.contains("pg_get_indexdef(i.indexrelid, k, true)") {
        send_row_desc_src(
            s,
            &[("n", 0, 0, 25), ("u", 0, 0, 16), ("p", 0, 0, 16), ("m", 0, 0, 25), ("d", 0, 0, 25), ("c", 0, 0, 25), ("x", 0, 0, 16)],
        )
        .await?;
    } else if sql.contains("pg_get_viewdef") || sql.contains("pg_get_indexdef(i.indexrelid)") {
        send_row_desc(s, "def").await?;
    } else if sql.contains("contype IN ('p', 'u')") || sql.contains("contype IN ('p', 'u', 'c', 'x', 'f')") {
        send_row_desc_src(s, &[("a", 0, 0, 25), ("b", 0, 0, 25), ("c", 0, 0, 25)]).await?;
    } else if sql.contains("con.contype = 'f'") || sql.contains("dep.deptype = 'a'") {
        send_row_desc(s, "x").await?;
    } else if sql.contains("current_database()") {
        send_row_desc(s, "current_database").await?;
    } else {
        return Ok(false);
    }
    Ok(true)
}

pub(super) async fn execute_table_sql(s: &mut TcpStream, sql: &str, tf: Option<&TableFixture>) -> std::io::Result<bool> {
    let Some(tf) = tf else {
        return Ok(false);
    };
    let kind = if tf.is_view { "v" } else { "r" };
    let owned = |v: &str| Some(v.to_owned());
    if sql.contains("has_schema_privilege(n.oid, 'USAGE')") && sql.contains("c.reltuples") {
        send_data_row(s, &[owned("100"), owned(kind), owned("1"), owned(""), owned("t")]).await?;
        write_frame(s, b'C', b"SELECT 1\0").await?;
    } else if sql.contains("has_schema_privilege(n.oid, 'USAGE')") && sql.contains("c.relispartition") {
        send_data_row(s, &[owned("100"), owned(kind), owned("t"), owned("p"), owned("f"), owned("f"), owned("f"), owned("f"), owned("{}")])
            .await?;
        write_frame(s, b'C', b"SELECT 1\0").await?;
    } else if sql.contains("pg_get_expr(d.adbin, d.adrelid)") && sql.contains("col_description") {
        send_data_row(
            s,
            &[owned("tag"), owned("text"), owned("t"), owned(&tf.col_default), owned("t"), owned(""), owned("1"), owned(""), owned("")],
        )
        .await?;
        write_frame(s, b'C', b"SELECT 1\0").await?;
    } else if sql.contains("pg_get_expr(d.adbin, d.adrelid)") && sql.contains("pg_collation") {
        let row = [
            owned("tag"),
            owned("text"),
            owned("t"),
            owned(&tf.col_default),
            owned("t"),
            owned(""),
            owned(""),
            owned(""),
            owned(""),
            owned(""),
            owned(""),
            owned(""),
            owned(""),
            owned(""),
            owned("f"),
        ];
        send_data_row(s, &row).await?;
        write_frame(s, b'C', b"SELECT 1\0").await?;
    } else if sql.contains("pg_get_indexdef(i.indexrelid, k, true)") {
        let cols = pg_array_elem(&tf.index_col);
        send_data_row(s, &[owned("idx_1"), owned("f"), owned("f"), owned("btree"), owned(&tf.index_def), Some(cols), owned("f")]).await?;
        write_frame(s, b'C', b"SELECT 1\0").await?;
    } else if sql.contains("pg_get_indexdef(i.indexrelid)") {
        if !tf.index_def.is_empty() {
            send_data_row(s, &[owned(&tf.index_def)]).await?;
            write_frame(s, b'C', b"SELECT 1\0").await?;
        } else {
            write_frame(s, b'C', b"SELECT 0\0").await?;
        }
    } else if sql.contains("pg_get_viewdef") {
        send_data_row(s, &[owned(&tf.view_def)]).await?;
        write_frame(s, b'C', b"SELECT 1\0").await?;
    } else if sql.contains("contype IN ('p', 'u')")
        || sql.contains("contype IN ('p', 'u', 'c', 'x', 'f')")
        || sql.contains("con.contype = 'f'")
        || sql.contains("dep.deptype = 'a'")
    {
        write_frame(s, b'C', b"SELECT 0\0").await?;
    } else {
        return Ok(false);
    }
    Ok(true)
}
