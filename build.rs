use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=macos/Thumbs.m");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86_64") => "x86_64",
        other => panic!("Unsupported macOS architecture {other:?}"),
    };
    let object = out.join("Thumbs.o");
    let compile = Command::new("xcrun")
        .args([
            "--sdk",
            "macosx",
            "clang",
            "-arch",
            arch,
            "-fobjc-arc",
            "-fblocks",
            "-c",
            "macos/Thumbs.m",
            "-o",
        ])
        .arg(&object)
        .status()
        .expect("Install the Xcode Command Line Tools");
    assert!(compile.success(), "Compiling the AppKit integration failed");
    let archive = Command::new("xcrun")
        .args(["libtool", "-static", "-o"])
        .arg(out.join("libthumbs_native.a"))
        .arg(object)
        .status()
        .unwrap();
    assert!(archive.success(), "Creating the AppKit archive failed");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=thumbs_native");
    println!("cargo:rustc-link-lib=framework=AppKit");
    println!("cargo:rustc-link-lib=framework=Foundation");
}
