//! MySQL/MariaDB initial handshake, SSLRequest, and guarded authentication state machine.

use fugue_platform::errcode::Code;
use mysql_common::auth::plugins::caching_sha2_password::scramble_sha256;
use mysql_common::auth::plugins::client_ed25519::ClientEd25519;
use mysql_common::auth::plugins::mysql_native_password::scramble_native;
use mysql_common::auth::plugins::{ChallengeResponsePlugin, Context};
use mysql_common::constants::{CapabilityFlags, UTF8MB4_GENERAL_CI};
use mysql_common::crypto;
use zeroize::Zeroizing;

use crate::model::{Auth, Connection, SslMode};
use crate::mysql::packet::{classify_err_packet, PacketIo};
use crate::testconn::TestStep;
use crate::transport::WireErr;
use crate::validate::is_loopback_host;

const MAX_PACKET_SIZE_FIELD: u32 = 64 * 1024 * 1024;
const AUTH_NEEDS_TLS_MSG: &str = "this server's authentication needs SSL mode require or stronger";
const CACHING_SHA2_REQUEST_KEY: u8 = 0x02;
const CACHING_SHA2_FAST_AUTH: u8 = 0x03;
const CACHING_SHA2_FULL_AUTH: u8 = 0x04;
const SHA256_REQUEST_KEY: u8 = 0x01;
const NONCE_LEN: usize = 20;

const PLUGIN_NATIVE: &str = "mysql_native_password";
const PLUGIN_CACHING_SHA2: &str = "caching_sha2_password";
const PLUGIN_SHA256: &str = "sha256_password";
const PLUGIN_ED25519: &str = "client_ed25519";

/// Parsed fields of a MySQL v10 initial handshake greeting.
pub(crate) struct Greeting {
    pub(crate) server_caps: CapabilityFlags,
    pub(crate) nonce: Vec<u8>,
    pub(crate) plugin: String,
}

impl Greeting {
    pub(crate) fn parse(payload: &[u8], step: TestStep, password: &[u8]) -> Result<Self, WireErr> {
        if payload.first() == Some(&0xFF) {
            return Err(classify_err_packet(payload, step, password));
        }
        let Some(&10) = payload.first() else {
            return Err(WireErr::new(step, Code::DatabaseUnreachable));
        };
        let rest = &payload[1..];
        let Some(ver_end) = rest.iter().position(|&b| b == 0) else {
            return Err(WireErr::new(step, Code::DatabaseUnreachable));
        };
        let after_ver = rest.get(ver_end + 1..).ok_or_else(|| WireErr::new(step, Code::DatabaseUnreachable))?;
        // connection_id(4) + auth_part_1(8) + filler(1) + caps_lo(2) = 15 bytes minimum.
        if after_ver.len() < 15 {
            return Err(WireErr::new(step, Code::DatabaseUnreachable));
        }
        let mut nonce = after_ver[4..12].to_vec();
        let caps_lo = u16::from_le_bytes([after_ver[13], after_ver[14]]);
        let after_caps_lo = &after_ver[15..];
        // charset(1) + status(2) + caps_hi(2) + auth_data_len(1) + reserved(10) = 16 bytes.
        let (caps_hi, auth_data_len, tail) = if after_caps_lo.len() >= 16 {
            let hi = u16::from_le_bytes([after_caps_lo[3], after_caps_lo[4]]);
            (hi, after_caps_lo[5] as usize, &after_caps_lo[16..])
        } else {
            (0, 0, &[][..])
        };
        let server_caps = CapabilityFlags::from_bits_truncate(u32::from(caps_lo) | (u32::from(caps_hi) << 16));
        let mut pos = tail;
        if server_caps.contains(CapabilityFlags::CLIENT_SECURE_CONNECTION) && !pos.is_empty() {
            let part2_len = auth_data_len.saturating_sub(8).max(13).min(pos.len());
            let part2 = &pos[..part2_len];
            let trimmed = part2.strip_suffix(&[0]).unwrap_or(part2);
            nonce.extend_from_slice(trimmed);
            pos = &pos[part2_len..];
        }
        let plugin = if server_caps.contains(CapabilityFlags::CLIENT_PLUGIN_AUTH) && !pos.is_empty() {
            let name_bytes = pos.split(|&b| b == 0).next().unwrap_or(&[]);
            String::from_utf8_lossy(name_bytes).into_owned()
        } else {
            PLUGIN_NATIVE.to_owned()
        };
        Ok(Self { server_caps, nonce, plugin })
    }
}

/// Builds the fixed client capability mask. Never sets `LOCAL_FILES`, `MULTI_STATEMENTS`,
/// `MULTI_RESULTS`, `PS_MULTI_RESULTS`, `COMPRESS` or `ZSTD_COMPRESSION_ALGORITHM`.
pub(crate) fn client_caps(greeting: &Greeting, c: &Connection) -> (CapabilityFlags, bool) {
    let mut caps = CapabilityFlags::CLIENT_LONG_PASSWORD
        | CapabilityFlags::CLIENT_PROTOCOL_41
        | CapabilityFlags::CLIENT_TRANSACTIONS
        | CapabilityFlags::CLIENT_SECURE_CONNECTION
        | CapabilityFlags::CLIENT_PLUGIN_AUTH
        | CapabilityFlags::CLIENT_PLUGIN_AUTH_LENENC_CLIENT_DATA;
    let deprecate_eof = greeting.server_caps.contains(CapabilityFlags::CLIENT_DEPRECATE_EOF);
    if deprecate_eof {
        caps |= CapabilityFlags::CLIENT_DEPRECATE_EOF;
    }
    if !c.settings.database.is_empty() {
        caps |= CapabilityFlags::CLIENT_CONNECT_WITH_DB;
    }
    if c.ssl_mode != SslMode::Disable {
        caps |= CapabilityFlags::CLIENT_SSL;
    }
    (caps, deprecate_eof)
}

/// Writes the 32-byte `SSLRequest` packet containing NO username and NO auth data.
pub(crate) async fn send_ssl_request(io: &mut PacketIo, caps: CapabilityFlags) -> Result<(), WireErr> {
    let mut buf = Vec::with_capacity(32);
    buf.extend_from_slice(&caps.bits().to_le_bytes());
    buf.extend_from_slice(&MAX_PACKET_SIZE_FIELD.to_le_bytes());
    buf.push(UTF8MB4_GENERAL_CI as u8);
    buf.extend_from_slice(&[0u8; 23]);
    io.write_packet(&buf, TestStep::Ssl).await
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PluginKind {
    Native,
    CachingSha2,
    Sha256,
    Ed25519,
}

impl PluginKind {
    fn parse(name: &str) -> Result<Self, WireErr> {
        match name {
            PLUGIN_NATIVE => Ok(Self::Native),
            PLUGIN_CACHING_SHA2 => Ok(Self::CachingSha2),
            PLUGIN_SHA256 => Ok(Self::Sha256),
            PLUGIN_ED25519 => Ok(Self::Ed25519),
            _ => Err(WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed)),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Native => PLUGIN_NATIVE,
            Self::CachingSha2 => PLUGIN_CACHING_SHA2,
            Self::Sha256 => PLUGIN_SHA256,
            Self::Ed25519 => PLUGIN_ED25519,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AuthState {
    Start,
    AwaitingKey,
    Done,
}

fn nonce_20(data: &[u8]) -> Result<&[u8; NONCE_LEN], WireErr> {
    let trimmed = if data.len() == NONCE_LEN + 1 && data[NONCE_LEN] == 0 { &data[..NONCE_LEN] } else { data };
    trimmed.try_into().map_err(|_| WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed))
}

fn auth_needs_tls() -> WireErr {
    WireErr::with_server_message(TestStep::Auth, Code::DatabaseAuthFailed, AUTH_NEEDS_TLS_MSG.to_owned())
}

fn encrypt_with_rsa_key(password: &[u8], nonce: &[u8], key_pem: &[u8]) -> Result<Vec<u8>, WireErr> {
    if nonce.is_empty() {
        return Err(WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed));
    }
    let mut plain = Zeroizing::new(Vec::with_capacity(password.len() + 1));
    plain.extend_from_slice(password);
    plain.push(0x00);
    for (i, byte) in plain.iter_mut().enumerate() {
        *byte ^= nonce[i % nonce.len()];
    }
    crypto::encrypt(&plain, key_pem).map_err(|_| WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed))
}

struct Ed25519Ctx<'a> {
    password: &'a [u8],
    is_tls: bool,
}

impl Context for Ed25519Ctx<'_> {
    fn pass(&self) -> &[u8] {
        self.password
    }
    fn is_ipc_transport(&self) -> bool {
        false
    }
    fn is_tls_transport(&self) -> bool {
        self.is_tls
    }
    fn scramble(&self) -> &[u8] {
        &[]
    }
    fn server_key_pem(&self) -> Option<&[u8]> {
        None
    }
}

fn initial_response(
    kind: PluginKind,
    nonce: &[u8],
    password: &[u8],
    is_tls: bool,
    direct_loopback: bool,
) -> Result<(Zeroizing<Vec<u8>>, AuthState), WireErr> {
    match kind {
        PluginKind::Native => {
            if password.is_empty() {
                return Ok((Zeroizing::new(Vec::new()), AuthState::Done));
            }
            let n = nonce_20(nonce)?;
            let out = scramble_native(n, password).map(|a| a.to_vec()).unwrap_or_default();
            Ok((Zeroizing::new(out), AuthState::Done))
        }
        PluginKind::CachingSha2 => {
            if password.is_empty() {
                return Ok((Zeroizing::new(Vec::new()), AuthState::Done));
            }
            let n = nonce_20(nonce)?;
            let out = scramble_sha256(n, password).map(|a| a.to_vec()).unwrap_or_default();
            Ok((Zeroizing::new(out), AuthState::Start))
        }
        PluginKind::Sha256 => {
            if password.is_empty() {
                return Ok((Zeroizing::new(vec![0x00]), AuthState::Done));
            }
            if is_tls {
                let mut plain = Zeroizing::new(Vec::with_capacity(password.len() + 1));
                plain.extend_from_slice(password);
                plain.push(0x00);
                return Ok((plain, AuthState::Done));
            }
            if direct_loopback {
                return Ok((Zeroizing::new(vec![SHA256_REQUEST_KEY]), AuthState::AwaitingKey));
            }
            Err(auth_needs_tls())
        }
        PluginKind::Ed25519 => {
            if nonce.len() != 32 {
                // MariaDB sends the 32-byte nonce in an AuthSwitchRequest.
                return Ok((Zeroizing::new(Vec::new()), AuthState::Done));
            }
            let resp = ClientEd25519::default()
                .run(Ed25519Ctx { password, is_tls }, nonce)
                .map_err(|_| WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
            Ok((Zeroizing::new(resp.data().unwrap_or(&[]).to_vec()), AuthState::Done))
        }
    }
}

fn write_lenenc_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    if bytes.len() < 251 {
        out.push(bytes.len() as u8);
    } else {
        out.push(0xFC);
        out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
    }
    out.extend_from_slice(bytes);
}

async fn send_handshake_response(
    io: &mut PacketIo,
    caps: CapabilityFlags,
    c: &Connection,
    plugin: PluginKind,
    auth_resp: &[u8],
) -> Result<(), WireErr> {
    let mut buf = Zeroizing::new(Vec::with_capacity(128 + auth_resp.len()));
    buf.extend_from_slice(&caps.bits().to_le_bytes());
    buf.extend_from_slice(&MAX_PACKET_SIZE_FIELD.to_le_bytes());
    buf.push(UTF8MB4_GENERAL_CI as u8);
    buf.extend_from_slice(&[0u8; 23]);
    buf.extend_from_slice(c.settings.user.as_bytes());
    buf.push(0x00);
    write_lenenc_bytes(&mut buf, auth_resp);
    if !c.settings.database.is_empty() {
        buf.extend_from_slice(c.settings.database.as_bytes());
        buf.push(0x00);
    }
    buf.extend_from_slice(plugin.as_str().as_bytes());
    buf.push(0x00);
    io.write_packet(&buf, TestStep::Auth).await
}

fn parse_auth_switch(payload: &[u8]) -> Result<(PluginKind, &[u8]), WireErr> {
    // A 1-byte 0xFE packet is an old-auth-switch (pre-4.1), which is refused.
    if payload.len() <= 1 || payload[0] != 0xFE {
        return Err(WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed));
    }
    let rest = &payload[1..];
    let Some(nul) = rest.iter().position(|&b| b == 0) else {
        return Err(WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed));
    };
    let name = std::str::from_utf8(&rest[..nul]).map_err(|_| WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed))?;
    let kind = PluginKind::parse(name)?;
    Ok((kind, &rest[nul + 1..]))
}

/// Completes handshake response, at most one auth switch, and any permitted `AuthMoreData` step.
pub(crate) async fn handshake_and_auth(
    io: &mut PacketIo,
    greeting: &Greeting,
    caps: CapabilityFlags,
    c: &Connection,
    password: &[u8],
) -> Result<(), WireErr> {
    let effective_pw = if c.auth == Auth::None { &[][..] } else { password };
    let direct_loopback = c.settings.ssh_config_id.is_empty() && is_loopback_host(&c.settings.host);
    let mut plugin = PluginKind::parse(&greeting.plugin)?;
    let mut nonce = greeting.nonce.clone();
    let (init_resp, mut state) = initial_response(plugin, &nonce, effective_pw, io.is_tls(), direct_loopback)?;
    send_handshake_response(io, caps, c, plugin, &init_resp).await?;

    let mut switched = false;
    loop {
        let pkt = io.read_packet(TestStep::Auth).await?;
        match pkt.first().copied() {
            Some(0x00) => return Ok(()),
            Some(0xFF) => return Err(classify_err_packet(&pkt, TestStep::Auth, effective_pw)),
            Some(0xFE) => {
                if switched {
                    return Err(WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed));
                }
                switched = true;
                let (next_plugin, next_nonce) = parse_auth_switch(&pkt)?;
                plugin = next_plugin;
                nonce = next_nonce.to_vec();
                let (resp, next_state) = initial_response(plugin, &nonce, effective_pw, io.is_tls(), direct_loopback)?;
                state = next_state;
                io.write_packet(&resp, TestStep::Auth).await?;
            }
            Some(0x01) => {
                let data = &pkt[1..];
                state = handle_auth_more(io, plugin, state, data, &nonce, effective_pw, direct_loopback).await?;
            }
            _ => return Err(WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed)),
        }
    }
}

async fn handle_auth_more(
    io: &mut PacketIo,
    plugin: PluginKind,
    state: AuthState,
    data: &[u8],
    nonce: &[u8],
    password: &[u8],
    direct_loopback: bool,
) -> Result<AuthState, WireErr> {
    match (plugin, state) {
        (PluginKind::CachingSha2, AuthState::Start) if data == [CACHING_SHA2_FAST_AUTH] => Ok(AuthState::Done),
        (PluginKind::CachingSha2, AuthState::Start) if data == [CACHING_SHA2_FULL_AUTH] => {
            if io.is_tls() {
                let mut plain = Zeroizing::new(Vec::with_capacity(password.len() + 1));
                plain.extend_from_slice(password);
                plain.push(0x00);
                io.write_packet(&plain, TestStep::Auth).await?;
                Ok(AuthState::Done)
            } else if direct_loopback {
                io.write_packet(&[CACHING_SHA2_REQUEST_KEY], TestStep::Auth).await?;
                Ok(AuthState::AwaitingKey)
            } else {
                Err(auth_needs_tls())
            }
        }
        (PluginKind::CachingSha2 | PluginKind::Sha256, AuthState::AwaitingKey) => {
            let n = nonce_20(nonce)?;
            let enc = encrypt_with_rsa_key(password, n, data)?;
            io.write_packet(&enc, TestStep::Auth).await?;
            Ok(AuthState::Done)
        }
        _ => Err(WireErr::new(TestStep::Auth, Code::DatabaseAuthFailed)),
    }
}
