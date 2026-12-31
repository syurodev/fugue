//! Auth and query handlers for the in-process fake MySQL/MariaDB server.

use std::sync::{Arc, Mutex};

use super::fake_mysql::{build_err, build_text_result, Conn, MyAuth, MyObserved, MyQuery, DEFAULT_NONCE};

pub(super) async fn handle_auth(
    conn: &mut Conn,
    auth: &MyAuth,
    init_auth: &[u8],
    next_seq: &mut u8,
    obs: &Arc<Mutex<MyObserved>>,
) -> std::io::Result<bool> {
    let ok = [0x00, 0, 0, 2, 0, 0, 0];
    match auth {
        MyAuth::NativeOk => conn.write_pkt(*next_seq, &ok).await?,
        MyAuth::Sha256Tls => {
            obs.lock().unwrap().decrypted_secret = Some(init_auth.strip_suffix(&[0]).unwrap_or(init_auth).to_vec());
            conn.write_pkt(*next_seq, &ok).await?;
        }
        MyAuth::CachingSha2Fast => {
            conn.write_pkt(*next_seq, &[0x01, 0x03]).await?;
            conn.write_pkt(next_seq.wrapping_add(1), &ok).await?;
        }
        MyAuth::CachingSha2Full { send_rsa_key } => {
            conn.write_pkt(*next_seq, &[0x01, 0x04]).await?;
            let (_, resp) = conn.read_pkt().await?;
            if resp == [0x02] {
                obs.lock().unwrap().got_rsa_key_request = true;
                if *send_rsa_key {
                    conn.write_pkt(next_seq.wrapping_add(2), &[0x01, b'B']).await?;
                    let _ = conn.read_pkt().await?;
                    *next_seq = next_seq.wrapping_add(2);
                }
            }
            conn.write_pkt(next_seq.wrapping_add(2), &ok).await?;
        }
        MyAuth::CachingSha2FullRsa(key) => {
            conn.write_pkt(*next_seq, &[0x01, 0x04]).await?;
            let (_, resp) = conn.read_pkt().await?;
            if resp == [0x02] {
                obs.lock().unwrap().got_rsa_key_request = true;
                let mut pkt = vec![0x01];
                pkt.extend_from_slice(&key.pub_pem);
                conn.write_pkt(next_seq.wrapping_add(2), &pkt).await?;
                let (_, ct) = conn.read_pkt().await?;
                obs.lock().unwrap().decrypted_secret = key.decrypt_password(&ct, DEFAULT_NONCE);
            }
            conn.write_pkt(next_seq.wrapping_add(4), &ok).await?;
        }
        MyAuth::Sha256 { send_rsa_key } => {
            if *send_rsa_key {
                obs.lock().unwrap().got_rsa_key_request = true;
                conn.write_pkt(*next_seq, &[0x01, b'B']).await?;
                let _ = conn.read_pkt().await?;
                *next_seq = next_seq.wrapping_add(2);
            }
            conn.write_pkt(*next_seq, &ok).await?;
        }
        MyAuth::Sha256Rsa(key) => {
            obs.lock().unwrap().got_rsa_key_request = true;
            let mut pkt = vec![0x01];
            pkt.extend_from_slice(&key.pub_pem);
            conn.write_pkt(*next_seq, &pkt).await?;
            let (_, ct) = conn.read_pkt().await?;
            obs.lock().unwrap().decrypted_secret = key.decrypt_password(&ct, DEFAULT_NONCE);
            conn.write_pkt(next_seq.wrapping_add(2), &ok).await?;
        }
        MyAuth::HostileRsaPem(pem) => {
            let mut pkt = vec![0x01];
            pkt.extend_from_slice(pem);
            conn.write_pkt(*next_seq, &pkt).await?;
            let _ = conn.read_pkt().await;
            return Ok(false);
        }
        MyAuth::Ed25519 => {
            let mut sw = b"\xFEclient_ed25519\0".to_vec();
            sw.extend_from_slice(&[7u8; 32]);
            conn.write_pkt(*next_seq, &sw).await?;
            let (_, sig) = conn.read_pkt().await?;
            obs.lock().unwrap().saw_auth_payload = !sig.is_empty();
            conn.write_pkt(next_seq.wrapping_add(2), &ok).await?;
        }
        MyAuth::Ed25519BadNonceSwitch => {
            conn.write_pkt(*next_seq, b"\xFEclient_ed25519\0short").await?;
            obs.lock().unwrap().got_after_bad_switch = conn.read_pkt().await.is_ok();
            return Ok(false);
        }
        MyAuth::HostilePlugin(name) => {
            let mut sw = vec![0xFE];
            sw.extend_from_slice(name.as_bytes());
            sw.push(0);
            sw.extend_from_slice(DEFAULT_NONCE);
            conn.write_pkt(*next_seq, &sw).await?;
            obs.lock().unwrap().saw_auth_payload = conn.read_pkt().await.is_ok_and(|(_, r)| !r.is_empty());
            return Ok(false);
        }
        MyAuth::DoubleSwitch => {
            let mut sw = b"\xFEmysql_native_password\0".to_vec();
            sw.extend_from_slice(DEFAULT_NONCE);
            for i in [0u8, 2u8] {
                conn.write_pkt(next_seq.wrapping_add(i), &sw).await?;
                let _ = conn.read_pkt().await?;
            }
            return Ok(false);
        }
        MyAuth::SwitchAfterMoreData => {
            conn.write_pkt(*next_seq, &[0x01, 0x04]).await?;
            let _ = conn.read_pkt().await?;
            conn.write_pkt(next_seq.wrapping_add(2), b"\xFEmysql_native_password\x0012345678901234567890").await?;
            return Ok(false);
        }
        MyAuth::OldAuthSwitch => {
            conn.write_pkt(*next_seq, &[0xFE]).await?;
            return Ok(false);
        }
        MyAuth::OutOfOrderMoreData => {
            conn.write_pkt(*next_seq, &[0x01, 0x04]).await?;
            return Ok(false);
        }
        MyAuth::RepeatedFullAuth => {
            conn.write_pkt(*next_seq, &[0x01, 0x04]).await?;
            let _ = conn.read_pkt().await?;
            conn.write_pkt(next_seq.wrapping_add(2), &[0x01, 0x04]).await?;
            return Ok(false);
        }
        MyAuth::MoreDataAfterFastAuth => {
            conn.write_pkt(*next_seq, &[0x01, 0x03]).await?;
            conn.write_pkt(next_seq.wrapping_add(1), &[0x01, 0x04]).await?;
            return Ok(false);
        }
        MyAuth::ErrOnAuth { errno, msg } => {
            conn.write_pkt(*next_seq, &build_err(*errno, msg)).await?;
            return Ok(false);
        }
        MyAuth::StallOnAuth => {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) async fn handle_queries(
    conn: &mut Conn,
    query: &MyQuery,
    deprecate_eof: bool,
    obs: &Arc<Mutex<MyObserved>>,
    drop_armed: &std::sync::atomic::AtomicBool,
) -> std::io::Result<()> {
    loop {
        let Ok((_, cmd)) = conn.read_pkt().await else { return Ok(()) };
        if cmd.first() == Some(&0x01) {
            obs.lock().unwrap().got_com_quit = true;
            return Ok(());
        }
        let sql = String::from_utf8_lossy(cmd.get(1..).unwrap_or(&[]));
        match query {
            MyQuery::Normal { version } | MyQuery::LongDeprecateEof { version } => {
                let long_eof = matches!(query, MyQuery::LongDeprecateEof { .. });
                let val = if sql.eq_ignore_ascii_case("SELECT 1") { "1" } else { version.as_str() };
                for (i, p) in build_text_result(val, deprecate_eof, long_eof).into_iter().enumerate() {
                    conn.write_pkt((i + 1) as u8, &p).await?;
                }
            }
            MyQuery::List { databases } | MyQuery::DropBeforeReplyOnce { databases } => {
                if drop_armed.swap(false, std::sync::atomic::Ordering::SeqCst) {
                    return Ok(());
                }
                let mut seq = 1u8;
                conn.write_pkt(seq, &[1]).await?;
                seq = seq.wrapping_add(1);
                let col = vec![3, b'd', b'e', b'f', 0, 0, 0, 1, b'v', 0, 0x0c, 45, 0, 128, 0, 0, 0, 0xFD, 0, 0, 0, 0, 0];
                conn.write_pkt(seq, &col).await?;
                seq = seq.wrapping_add(1);
                if !deprecate_eof {
                    conn.write_pkt(seq, &[0xFE, 0, 0, 2, 0]).await?;
                    seq = seq.wrapping_add(1);
                }
                for db in databases {
                    let mut row = Vec::with_capacity(3 + db.len());
                    if db.len() < 0xFB {
                        row.push(db.len() as u8);
                    } else {
                        row.push(0xFC);
                        row.extend_from_slice(&(db.len() as u16).to_le_bytes());
                    }
                    row.extend_from_slice(db);
                    conn.write_pkt(seq, &row).await?;
                    seq = seq.wrapping_add(1);
                }
                conn.write_pkt(seq, &[0xFE, 0, 0, 2, 0]).await?;
            }
            MyQuery::LocalInfile => {
                conn.write_pkt(1, b"\xFB/etc/passwd").await?;
                obs.lock().unwrap().got_packet_after_local_infile = conn.read_pkt().await.is_ok();
                return Ok(());
            }
            MyQuery::Err { errno, msg } => return conn.write_pkt(1, &build_err(*errno, msg)).await,
            MyQuery::Oversized => {
                // Full oversized column def body followed by valid row/EOF so removing the cap lets it pass.
                if sql.eq_ignore_ascii_case("SELECT 1") {
                    conn.write_pkt(1, &[1]).await?;
                    conn.write_big_pkt(2, 1024 * 1024 + 1).await?;
                    conn.write_pkt(3, b"\x011").await?;
                    conn.write_pkt(4, &[0xFE, 0, 0, 2, 0]).await?;
                } else {
                    for (i, p) in build_text_result("8.4.0-big", deprecate_eof, false).into_iter().enumerate() {
                        conn.write_pkt((i + 1) as u8, &p).await?;
                    }
                }
            }
            MyQuery::SplitPacket => {
                if sql.eq_ignore_ascii_case("SELECT 1") {
                    conn.write_pkt(1, &[1]).await?;
                    conn.write_big_pkt(2, 0xFF_FFFF).await?;
                    conn.write_pkt(3, b"\x011").await?;
                    conn.write_pkt(4, &[0xFE, 0, 0, 2, 0]).await?;
                } else {
                    for (i, p) in build_text_result("8.4.0-split", deprecate_eof, false).into_iter().enumerate() {
                        conn.write_pkt((i + 1) as u8, &p).await?;
                    }
                }
            }
            MyQuery::BadSeq => {
                for (i, p) in build_text_result("1", deprecate_eof, false).into_iter().enumerate() {
                    conn.write_pkt(9u8.wrapping_add(i as u8), &p).await?;
                }
            }
        }
    }
}
