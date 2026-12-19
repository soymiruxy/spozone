use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/spozone.rc");
    println!("cargo:rerun-if-changed=assets/spozone.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let obj = out_dir.join("spozone_res.o");
    let status = Command::new("windres")
        .args([
            "-I",
            "assets",
            "-i",
            "assets/spozone.rc",
            "-O",
            "coff",
            "-o",
        ])
        .arg(&obj)
        .status()
        .expect("windres failed to execute");
    if !status.success() {
        panic!("windres exited with {status}");
    }
    println!("cargo:rustc-link-arg-bins={}", obj.display());
}
