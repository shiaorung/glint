//! Puts the payload into the setup: the file named by `GLINT_PAYLOAD` when
//! `cargo xtask package` builds it, nothing otherwise (so the workspace builds and
//! tests without one).

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=GLINT_PAYLOAD");
    let out =
        PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("payload.bin");
    match std::env::var_os("GLINT_PAYLOAD") {
        Some(path) => {
            println!("cargo:rerun-if-changed={}", PathBuf::from(&path).display());
            std::fs::copy(&path, &out).expect("GLINT_PAYLOAD names a readable file");
        }
        None => std::fs::write(&out, []).expect("OUT_DIR is writable"),
    }
}
