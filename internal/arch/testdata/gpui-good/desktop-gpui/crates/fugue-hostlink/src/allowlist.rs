//! The allowlist.
//!
//! Purpose: the paths the client may call.
//! Owner: the hostlink.
//! Callers: the transport.

pub const HOST_STATUS: &str = "/fugue.host.v1.HostService/HostStatus";
pub const SUBSCRIBE: &str = "/fugue.host.v1.HostService/Subscribe";
pub const LIST_SESSIONS: &str = "/fugue.vendors.v1.VendorService/ListSessions";

/// The caps equal the Electron ones.
pub const ROWS: [Row; 3] = [
    row(HOST_STATUS, CallKind::Unary, 16),
    // Streams carry a topic and a cursor.
    row(SUBSCRIBE, CallKind::ServerStream, 1024),
    row(LIST_SESSIONS, CallKind::Unary, 1 << 20),
];
