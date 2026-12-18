//! Generates the Host API message types from `proto/fugue/**` with a pure-Rust compiler, so no `protoc`
//! binary is needed. Only the files the client uses are compiled; their imports come along.

use std::path::PathBuf;

const PROTOS: [&str; 6] = [
    "fugue/accounts/v1/accounts.proto",
    "fugue/host/v1/error_detail.proto",
    "fugue/host/v1/host.proto",
    "fugue/vendors/v1/vendors.proto",
    "fugue/transcript/v1/transcript.proto",
    "fugue/workspace/v1/workspace.proto",
];

fn main() {
    // Cargo runs a build script in the package directory; the protos live at the repository root.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../proto");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", root.display());
    let fds = protox::compile(PROTOS, [&root]).unwrap_or_else(|err| panic!("compile the Host API protos: {err}"));
    // The login code request has a hand-written `Debug` that hides the code.
    prost_build::Config::new()
        .skip_debug([".fugue.accounts.v1.SubmitLoginCodeRequest"])
        .compile_fds(fds)
        .unwrap_or_else(|err| panic!("generate Rust from the Host API protos: {err}"));
}
