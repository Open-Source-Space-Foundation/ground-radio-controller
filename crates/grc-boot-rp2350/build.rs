//! Copies `memory.x` and the selected 32-byte Ed25519 public key into `OUT_DIR`.
use std::{env, fs, path::PathBuf};

fn selected_board() -> &'static str {
    let mut found = None;
    for (var, name) in [
        ("CARGO_FEATURE_BOARD_V1", "v1"),
        ("CARGO_FEATURE_BOARD_V2", "v2"),
        ("CARGO_FEATURE_BOARD_V5E", "v5e"),
    ] {
        if env::var_os(var).is_some() {
            assert!(
                found.is_none(),
                "enable exactly one of board-v1, board-v2, board-v5e"
            );
            found = Some(name);
        }
    }
    found.expect("enable one of board-v1, board-v2, board-v5e")
}

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    fs::copy("memory.x", out.join("memory.x")).expect("copy memory.x");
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
        let board = selected_board();
        PathBuf::from(format!("../../keys/{tier}/{board}.pub"))
    };
    println!("cargo:rerun-if-changed={}", key_path.display());
    let key = fs::read(&key_path)
        .unwrap_or_else(|e| panic!("failed to read public key {}: {e}", key_path.display()));
    assert_eq!(
        key.len(),
        32,
        "Ed25519 public key {} must be 32 bytes, got {}",
        key_path.display(),
        key.len()
    );
    fs::write(out.join("pubkey.bin"), key).expect("write pubkey.bin");
}
