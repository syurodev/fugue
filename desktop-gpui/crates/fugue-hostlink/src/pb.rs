//! Message types generated from `proto/fugue/**` by `build.rs`.

#![allow(dead_code, reason = "generated for whole proto files; the client calls only the read RPCs")]

pub mod host {
    include!(concat!(env!("OUT_DIR"), "/fugue.host.v1.rs"));
}
pub mod vendors {
    include!(concat!(env!("OUT_DIR"), "/fugue.vendors.v1.rs"));
}
pub mod workspace {
    include!(concat!(env!("OUT_DIR"), "/fugue.workspace.v1.rs"));
}
pub mod transcript {
    include!(concat!(env!("OUT_DIR"), "/fugue.transcript.v1.rs"));
}
