// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-4e3a250ff0c6d763

//! Embed author/license/version metadata into the two Windows executables.
//!
//! The `.rc` files are compiled with `windres` only when targeting Windows;
//! Linux builds and tests skip this step entirely. Each binary receives its
//! own resource object so `OriginalFilename` and `FileDescription` are right.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_windres(target: &str) -> String {
    if let Ok(explicit) = env::var("WINDRES") {
        if !explicit.trim().is_empty() {
            return explicit;
        }
    }
    let arch = target.split('-').next().unwrap_or("");
    let mut candidates = Vec::new();
    if !arch.is_empty() {
        candidates.push(format!("{arch}-w64-mingw32-windres"));
    }
    candidates.push(format!("{target}-windres"));
    candidates.push("windres".to_string());
    candidates.push("llvm-windres".to_string());
    for candidate in &candidates {
        if Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return candidate.clone();
        }
    }
    panic!(
        "no windres found for {target} (tried {}); install mingw-w64 binutils or set WINDRES",
        candidates.join(", ")
    );
}

fn compile_rc(windres: &str, rc: &Path, obj: &Path, include_dir: &Path) {
    let status = Command::new(windres)
        .arg("-i")
        .arg(rc)
        .arg("-o")
        .arg(obj)
        .arg("-O")
        .arg("coff")
        .arg(format!("--include-dir={}", include_dir.display()))
        .status()
        .unwrap_or_else(|e| panic!("failed to run {windres}: {e}"));
    assert!(
        status.success(),
        "{windres} failed compiling {}",
        rc.display()
    );
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=resources/restzero.rc");
    println!("cargo:rerun-if-changed=resources/restzerod-win.rc");
    println!("cargo:rerun-if-changed=../assets/branding/restzero.ico");
    println!("cargo:rerun-if-env-changed=WINDRES");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let target = env::var("TARGET").expect("TARGET");
    let windres = find_windres(&target);
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let icon_dir = manifest_dir
        .parent()
        .expect("workspace root")
        .join("assets/branding");

    for bin in ["restzero", "restzerod-win"] {
        let rc = manifest_dir.join(format!("resources/{bin}.rc"));
        let obj = out_dir.join(format!("{bin}.rc.o"));
        compile_rc(&windres, &rc, &obj, &icon_dir);
        println!("cargo:rustc-link-arg-bin={bin}={}", obj.display());
    }
}
