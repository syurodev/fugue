//! Wire frame helpers for `agent_fake_pg`.

use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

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
