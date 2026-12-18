//! The allowlist.

pub const HOST_STATUS: &str = "/fugue.host.v1.HostService/HostStatus";
pub const SUBSCRIBE: &str = "/fugue.host.v1.HostService/Subscribe";
pub const SHUTDOWN: &str = "/fugue.host.v1.HostService/Shutdown";
pub const HELLO: &str = "/fugue.host.v1.HostService/Hello";
pub const HOST_EXTRA: &str = "/fugue.host.v1.HostService/Extra";

pub const ROWS: [Row; 5] = [
    row(HOST_STATUS, CallKind::Unary, 16),
    // Electron lists Subscribe as a stream.
    row(SUBSCRIBE, CallKind::Unary, 1024),
    // Not in Electron's table at all.
    row(HOST_EXTRA, CallKind::Unary, 16),
    row(MISSING, CallKind::Unary, 16),
    rows_by_macro!(HELLO)
];
