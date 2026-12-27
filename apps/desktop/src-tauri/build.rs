fn main() {
    // The elevated helper is this same program, run from the per-user install folder,
    // which programs running as you can write to: its load-time DLLs come from System32
    // only, never from beside the exe, where one could be planted (final review I2).
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    tauri_build::build();
}
