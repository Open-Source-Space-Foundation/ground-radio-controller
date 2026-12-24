//! Copies `memory.x` and the selected 32-byte Ed25519 public key into `OUT_DIR`.
use std::error::Error;
use std::{env, fs, path::PathBuf};

fn selected_board() -> Result<&'static str, Box<dyn Error>> {
    let mut found = None;
    for (var, name) in [
        ("CARGO_FEATURE_BOARD_V1", "v1"),
        ("CARGO_FEATURE_BOARD_V2", "v2"),
        ("CARGO_FEATURE_BOARD_V5E", "v5e"),
    ] {
        if env::var_os(var).is_some() {
            if found.is_some() {
                return Err("enable exactly one of board-v1, board-v2, board-v5e".into());
            }
            found = Some(name);
        }
    }
    found.ok_or_else(|| "enable one of board-v1, board-v2, board-v5e".into())
}

fn main() -> Result<(), Box<dyn Error>> {
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or("OUT_DIR not set")?);
    fs::copy("memory.x", out.join("memory.x"))?;
    println!("cargo:rustc-link-search={}", out.display());
    println!("cargo:rerun-if-changed=memory.x");
    println!("cargo:rerun-if-env-changed=GRC_BOOT_PUBKEY");

    let key_path = if let Some(explicit) = env::var_os("GRC_BOOT_PUBKEY") {
        PathBuf::from(explicit)
    } else {
        let tier = if env::var_os("CARGO_FEATURE_PROD_KEYS").is_some() {
            "prod"
        } else {
            "dev"
        };
        let board = selected_board()?;
        PathBuf::from(format!("../../keys/{tier}/{board}.pub"))
    };
    println!("cargo:rerun-if-changed={}", key_path.display());
    let key = fs::read(&key_path)
        .map_err(|e| format!("failed to read public key {}: {e}", key_path.display()))?;
    if key.len() != 32 {
        return Err(format!(
            "Ed25519 public key {} must be 32 bytes, got {}",
            key_path.display(),
            key.len()
        )
        .into());
    }
    fs::write(out.join("pubkey.bin"), key)?;
    Ok(())
}
