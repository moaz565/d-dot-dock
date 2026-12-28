use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Locates `rc.exe` from `PATH` or the newest installed Windows 10/11 SDK so the
/// application `.ico` resource embeds cleanly without requiring extra build crates.
fn find_rc_exe() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }

    let kits_root = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if !kits_root.exists() {
        return None;
    }

    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };

    let mut candidates: Vec<PathBuf> = std::fs::read_dir(kits_root)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path().join(arch).join("rc.exe")))
        .filter(|p| p.is_file())
        .collect();
    candidates.sort();
    candidates.pop()
}

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/d-dot-dock.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR missing"));
    let res_path = out_dir.join("d-dot-dock.res");
    let rc_path = Path::new("assets/app.rc");

    let rc_exe = find_rc_exe().expect("Windows SDK rc.exe not found; install Windows SDK");
    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(rc_path)
        .status()
        .expect("Failed to invoke rc.exe");

    assert!(status.success(), "rc.exe failed to compile assets/app.rc");
    println!("cargo:rustc-link-arg-bins={}", res_path.display());
}
