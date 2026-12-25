//! Rebuilds the crate when a migration is added or changed: `include_dir!` does not tell cargo
//! which directory it read.

fn main() {
    println!("cargo:rerun-if-changed=../../../internal/storage/migrations");
    println!("cargo:rerun-if-changed=build.rs");
}
