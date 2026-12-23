fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    panic!("build error");
}
