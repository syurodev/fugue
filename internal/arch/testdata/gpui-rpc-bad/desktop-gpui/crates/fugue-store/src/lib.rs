//! The store.

const SUBSCRIBE: &str = "/fugue.host.v1.HostService/Subscribe";
const NEXT: &str = "/fugue.host.v2.HostService/Subscribe";
const BUILT: String = concat!("/fugue.", "host");
const FORMATTED: String = format!("fugue.vendors.v3.{}", name);
