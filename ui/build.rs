use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/appicon.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let ico_path = manifest_dir.join("assets").join("appicon.ico");
    if !ico_path.is_file() {
        panic!("missing Windows icon asset: {}", ico_path.display());
    }

    let rc_path = out_dir.join("appicon.rc");
    let res_path = out_dir.join("appicon.res");
    let ico_escaped = ico_path.to_string_lossy().replace('\\', "\\\\");
    fs::write(&rc_path, format!("1 ICON \"{ico_escaped}\"\n"))
        .expect("failed to write appicon.rc");

    if compile_rc(&rc_path, &res_path) {
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    } else {
        println!(
            "cargo:warning=no Windows resource compiler found (tried zig rc, windres, rc.exe); rumi-ui.exe built without embedded icon"
        );
    }
}

fn try_cmd(program: &str, args: &[&str]) -> bool {
    match Command::new(program).args(args).status() {
        Ok(st) if st.success() => true,
        Ok(st) => {
            println!("cargo:warning={program} failed with {st}");
            false
        }
        Err(_) => false,
    }
}

fn compile_rc(rc_path: &Path, res_path: &Path) -> bool {
    let rc = rc_path.to_string_lossy();
    let res = res_path.to_string_lossy();

    // Zig-First: works uniformly on Linux, macOS, and Windows hosts.
    if try_cmd("zig", &["rc", "/fo", &res, "--", &rc]) {
        return true;
    }
    for windres in ["x86_64-w64-mingw32-windres", "windres"] {
        if try_cmd(windres, &["-O", "coff", "-i", &rc, "-o", &res]) {
            return true;
        }
    }
    if try_cmd("rc.exe", &["/nologo", &format!("/fo{res}"), &rc]) {
        return true;
    }
    false
}
