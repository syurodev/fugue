//! Minimal SCRAM-SHA-256 / SCRAM-SHA-256-PLUS server handshake for `fake_pg`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncWrite};

use super::fake_pg::{read_frontend_msg, send_error, write_frame, Observed};
use crate::tls::cert_hash::tls_server_end_point;

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let ipad: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    let opad: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    let mut inner = Sha256::new();
    inner.update(&ipad);
    inner.update(data);
    let inner_hash = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(&opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

fn pbkdf2_sha256(password: &[u8], salt: &[u8], iters: u32) -> [u8; 32] {
    let mut block = salt.to_vec();
    block.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha256(password, &block);
    let mut out = u;
    for _ in 1..iters {
        u = hmac_sha256(password, &u);
        for (o, b) in out.iter_mut().zip(u.iter()) {
            *o ^= *b;
        }
    }
    out
}

pub(super) async fn do_scram<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    password: &str,
    offer_plus: bool,
    bad_server_sig: bool,
    leaf_der: Option<&[u8]>,
    obs: &Arc<Mutex<Observed>>,
) -> std::io::Result<bool> {
    let mut sasl = 10i32.to_be_bytes().to_vec();
    if offer_plus {
        sasl.extend_from_slice(b"SCRAM-SHA-256-PLUS\0");
    }
    sasl.extend_from_slice(b"SCRAM-SHA-256\0\0");
    write_frame(s, b'R', &sasl).await?;

    let (tag, body) = read_frontend_msg(s).await?;
    if tag != b'p' {
        return Ok(false);
    }
    obs.lock().unwrap().got_password_message = true;
    let nul = body.iter().position(|&b| b == 0).unwrap();
    let mech = String::from_utf8_lossy(&body[..nul]).into_owned();
    obs.lock().unwrap().chosen_sasl_mech = Some(mech.clone());
    let client_first = String::from_utf8_lossy(&body[nul + 5..]).into_owned();
    let gs2_end = client_first.find(',').and_then(|i| client_first[i + 1..].find(',').map(|j| i + 1 + j + 1)).unwrap();
    let gs2_header = &client_first[..gs2_end];
    let client_first_bare = &client_first[gs2_end..];
    let c_nonce = client_first_bare.split(',').find_map(|p| p.strip_prefix("r=")).unwrap();
    let nonce = format!("{c_nonce}srvnonce");
    let salt = b"fixedsal";
    let iters = 4096u32;
    let server_first = format!("r={nonce},s={},i={iters}", B64.encode(salt));

    let mut cont = 11i32.to_be_bytes().to_vec();
    cont.extend_from_slice(server_first.as_bytes());
    write_frame(s, b'R', &cont).await?;

    let (tag2, body2) = read_frontend_msg(s).await?;
    if tag2 != b'p' {
        return Ok(false);
    }
    let client_final = String::from_utf8_lossy(&body2).into_owned();
    let kv: HashMap<&str, &str> = client_final.split(',').filter_map(|p| p.split_once('=')).collect();
    let mut expected_cb = gs2_header.as_bytes().to_vec();
    if mech == "SCRAM-SHA-256-PLUS" {
        if let Some(der) = leaf_der {
            expected_cb.extend_from_slice(&tls_server_end_point(der));
        }
    }
    let c_part = format!("c={}", B64.encode(&expected_cb));
    let client_final_without_proof = format!("{c_part},r={nonce}");
    let auth_msg = format!("{client_first_bare},{server_first},{client_final_without_proof}");
    let salted = pbkdf2_sha256(password.as_bytes(), salt, iters);
    let client_key = hmac_sha256(&salted, b"Client Key");
    let stored_key = Sha256::digest(client_key);
    let client_sig = hmac_sha256(&stored_key, auth_msg.as_bytes());
    let expected_proof: Vec<u8> = client_key.iter().zip(client_sig.iter()).map(|(a, b)| a ^ b).collect();
    if kv.get("p") != Some(&B64.encode(&expected_proof).as_str()) {
        send_error(s, "28P01", "password authentication failed").await?;
        return Ok(false);
    }
    let server_key = hmac_sha256(&salted, b"Server Key");
    let mut server_sig = hmac_sha256(&server_key, auth_msg.as_bytes());
    if bad_server_sig {
        server_sig[0] ^= 0xff;
    }
    let mut fin = 12i32.to_be_bytes().to_vec();
    fin.extend_from_slice(format!("v={}", B64.encode(server_sig)).as_bytes());
    write_frame(s, b'R', &fin).await?;
    Ok(true)
}
