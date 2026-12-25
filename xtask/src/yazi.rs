//! `cargo xtask yazi`: builds the yazi helix's explorer runs, at the version helix pins, and
//! installs it in helix's data folder (`~/.local/share/helix/yazi/bin`), where helix looks
//! first. helix never uses another yazi unless that one is missing or the config names one.

use std::path::Path;
use std::process::Command;

use crate::path::project_root;
use crate::DynError;

/// The yazi release helix comes with, and its commit: a moved tag isn't built.
pub const VERSION: &str = "v26.9.1";
pub const COMMIT: &str = "8dd895c695a5950330c2623eb43debf323b60654";
const REPOSITORY: &str = "https://github.com/sxyazi/yazi";
/// yazi needs a newer Rust than helix pins; `YAZI_TOOLCHAIN` names another one.
const TOOLCHAIN: &str = "stable";

fn run(command: &mut Command) -> Result<(), DynError> {
    let status = command.status()?;
    if !status.success() {
        return Err(format!("{command:?} failed: {status}").into());
    }
    Ok(())
}

fn head(src: &Path) -> Option<String> {
    let output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(src)
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub fn yazi(args: impl Iterator<Item = String>) -> Result<(), DynError> {
    let install = !args.into_iter().any(|arg| arg == "--no-install");
    let dir = project_root().join("target/yazi");
    let src = dir.join("src");

    // yazi refuses to be built from cargo's own checkouts: a clone of its own.
    if head(&src).as_deref() != Some(COMMIT) {
        if src.exists() {
            std::fs::remove_dir_all(&src)?;
        }
        std::fs::create_dir_all(&dir)?;
        println!("Cloning yazi {VERSION}");
        run(Command::new("git")
            .args([
                "clone", "--quiet", "--depth", "1", "--branch", VERSION, REPOSITORY,
            ])
            .arg(&src))?;
        let got = head(&src).unwrap_or_default();
        if got != COMMIT {
            return Err(format!("yazi {VERSION} is {got}, not the pinned {COMMIT}").into());
        }
    }

    let toolchain = std::env::var("YAZI_TOOLCHAIN").unwrap_or_else(|_| TOOLCHAIN.to_string());
    println!("Building yazi {VERSION} with Rust {toolchain}");
    run(Command::new("cargo")
        .arg(format!("+{toolchain}"))
        .args([
            "build",
            "--release",
            "--locked",
            "-p",
            "yazi-fm",
            "-p",
            "yazi-cli",
        ])
        .current_dir(&src)
        // Not helix's toolchain and flags, which `cargo xtask` passes on.
        .env_remove("RUSTUP_TOOLCHAIN")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("CARGO_TARGET_DIR"))?;

    let mut targets = vec![dir.join("bin")];
    if install {
        targets.push(helix_loader::data_dir().join("yazi/bin"));
    }
    for bin in targets {
        std::fs::create_dir_all(&bin)?;
        for name in ["yazi", "ya"] {
            // Through a new file: a running yazi keeps its old one.
            let new = bin.join(format!("{name}.new"));
            std::fs::copy(src.join("target/release").join(name), &new)?;
            std::fs::rename(&new, bin.join(name))?;
        }
        println!("yazi {VERSION} is in {}", bin.display());
    }
    Ok(())
}
