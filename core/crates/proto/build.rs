//! Purpose: Build script compiling the Host API v1 protobuf contracts into Rust types via protox and connectrpc-build.
//! Owner: Fugue core maintainers (FUG-567).
//! Callers: Cargo build pipeline for `fugue-proto` only.

use std::path::PathBuf;

use prost::Message;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let proto_root = manifest_dir.join("../../../proto");
    let proto_files = [
        "fugue/host/v1/host.proto",
        "fugue/host/v1/hello.proto",
        "fugue/host/v1/status.proto",
        "fugue/host/v1/event.proto",
        "fugue/host/v1/shutdown.proto",
        "fugue/host/v1/error_detail.proto",
        "fugue/sessiontools/v1/sessiontools.proto",
    ];

    for rel in &proto_files {
        println!("cargo:rerun-if-changed={}", proto_root.join(rel).display());
    }

    let fds = protox::compile(proto_files, [&proto_root])?;
    let out_dir = PathBuf::from(std::env::var("OUT_DIR")?);
    let fds_path = out_dir.join("host.fds");
    std::fs::write(&fds_path, fds.encode_to_vec())?;

    connectrpc_build::Config::new()
        .files(&proto_files)
        .includes(&[proto_root])
        .descriptor_set(&fds_path)
        .include_file("_connectrpc.rs")
        .compile()?;

    Ok(())
}
