// Windows only: put the RustyTube icon inside rustytube.exe.
fn main() {
    println!("cargo:rerun-if-changed=packaging/windows/rustytube.rc");
    println!("cargo:rerun-if-changed=packaging/windows/rustytube.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("rustytube-res.o");
    let ok = std::process::Command::new("x86_64-w64-mingw32-windres")
        .args(["packaging/windows/rustytube.rc", "-O", "coff", "-o"])
        .arg(&out)
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        println!("cargo:rustc-link-arg-bins={}", out.display());
    } else {
        println!("cargo:warning=windres not found: rustytube.exe will have no icon");
    }
}
