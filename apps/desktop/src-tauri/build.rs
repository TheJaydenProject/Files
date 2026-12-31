use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    // The elevated helper is this same program, run from the per-user install folder,
    // which programs running as you can write to: its load-time DLLs come from System32
    // only, never from beside the exe, where one could be planted (final review I2).
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    build_stub();
    tauri_build::build();
}

/// Builds the handoff stub (DESIGN §7.11) for files.exe to carry: it's written out only
/// while takeover is on. It's a package of its own, so it builds here, in release, with a
/// target folder of its own (the outer build holds the usual one). A release signs the stub
/// before files.exe is built around it, and names the signed copy in FILES_OPEN_PREBUILT.
fn build_stub() {
    println!("cargo:rerun-if-env-changed=FILES_OPEN_PREBUILT");
    if let Some(prebuilt) = env::var_os("FILES_OPEN_PREBUILT").filter(|path| !path.is_empty()) {
        let exe = PathBuf::from(prebuilt);
        assert!(
            exe.is_file(),
            "FILES_OPEN_PREBUILT names no file: {}",
            exe.display()
        );
        println!("cargo:rerun-if-changed={}", exe.display());
        println!("cargo:rustc-env=FILES_OPEN_EXE={}", exe.display());
        return;
    }
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let workspace = manifest.join("..").join("..").join("..");
    let target = PathBuf::from(env::var("OUT_DIR").expect("cargo sets it")).join("handoff");
    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = Command::new(cargo)
        .current_dir(&workspace)
        .args([
            "build",
            "--release",
            "--locked",
            "-p",
            "files-open",
            "--target-dir",
        ])
        .arg(&target)
        // A plain build, whatever wraps the outer one (clippy, for one).
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .env_remove("RUSTC_WRAPPER")
        .status()
        .expect("cargo runs");
    assert!(
        status.success(),
        "the handoff stub (apps/handoff) didn't build"
    );
    let exe = target.join("release").join("files-open.exe");
    println!("cargo:rustc-env=FILES_OPEN_EXE={}", exe.display());
    for watched in ["apps/handoff/src", "apps/handoff/Cargo.toml"] {
        println!(
            "cargo:rerun-if-changed={}",
            workspace.join(watched).display()
        );
    }
}
