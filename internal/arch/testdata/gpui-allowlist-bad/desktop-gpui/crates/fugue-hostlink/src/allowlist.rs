//! The allowlist.

pub const HOST_STATUS: &str = "/fugue.host.v1.HostService/HostStatus";
pub const SUBSCRIBE: &str = "/fugue.host.v1.HostService/Subscribe";
pub const SHUTDOWN: &str = "/fugue.host.v1.HostService/Shutdown";
pub const HELLO: &str = "/fugue.host.v1.HostService/Hello";
pub const HOST_EXTRA: &str = "/fugue.host.v1.HostService/Extra";
pub const HOST_PUSH: &str = "/fugue.host.v1.HostService/Push";

pub const ROWS: [Row; 6] = [
    row(HOST_STATUS, CallKind::Unary, 16),
    // The proto streams Subscribe.
    row(SUBSCRIBE, CallKind::Unary, 1024),
    // The proto has no such method.
    row(HOST_EXTRA, CallKind::Unary, 16),
    row(HOST_PUSH, CallKind::ServerStream, 16),
    row(MISSING, CallKind::Unary, 16),
    rows_by_macro!(HELLO)
];
