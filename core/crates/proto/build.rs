//! Purpose: Build script compiling the Host API v1 protobuf contracts into Rust types via protox and connectrpc-build.
//! Owner: Fugue core maintainers (FUG-567).
//! Callers: Cargo build pipeline for `fugue-proto` only.

use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    // The generator reads it. It says so itself only with its directives on, see below.
    println!("cargo:rerun-if-env-changed=BUFFA_ELEMENT_MEMORY_LIMIT");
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
        "fugue/vault/v1/vault.proto",
        "fugue/vendors/v1/vendors.proto",
        "fugue/vendors/v1/composer.proto",
        "fugue/accounts/v1/accounts.proto",
        "fugue/secrets/v1/secrets.proto",
        "fugue/memory/v1/memory.proto",
        "fugue/transcript/v1/transcript.proto",
        "fugue/workspace/v1/workspace.proto",
        "fugue/appstate/v1/appstate.proto",
        "fugue/interaction/v1/interaction.proto",
        "fugue/workitems/v1/workitems.proto",
        "fugue/pulls/v1/pulls.proto",
        "fugue/database/v1/database.proto",
        "fugue/database/v1/query.proto",
        "fugue/ssh/v1/ssh.proto",
        "fugue/uiactions/v1/uiactions.proto",
    ];

    for rel in &proto_files {
        println!("cargo:rerun-if-changed={}", proto_root.join(rel).display());
    }

    let out_dir = PathBuf::from(std::env::var("OUT_DIR")?);
    let fds_path = out_dir.join("host.fds");
    // Encoded by protox itself: the typed descriptor set drops options it does not know, among them
    // `debug_redact`, and the token would be printed.
    let mut compiler = protox::Compiler::new([&proto_root])?;
    compiler.include_source_info(true).include_imports(true).open_files(proto_files)?;
    std::fs::write(&fds_path, compiler.encode_file_descriptor_set())?;

    connectrpc_build::Config::new()
        .files(&proto_files)
        .includes(&[proto_root])
        .descriptor_set(&fds_path)
        .include_file("_connectrpc.rs")
        // It would have cargo watch the descriptor set written above, which is always newer than
        // this run, and so build this crate and its users again every time (FUG-680). The
        // directives above name what is read.
        .emit_rerun_directives(false)
        .compile()?;

    Ok(())
}
