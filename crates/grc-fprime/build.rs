//! Generates the dictionary ids from `dictionary.json`.
//!
//! The file is the F Prime dictionary of the v2 image, trimmed to the items
//! the Rust stick keeps (`scripts/trim-dictionary.py`). It is also the
//! dictionary the GDS loads, so the firmware and the GDS read one source.

use serde_json::Value;
use std::fmt::Write as _;
use std::{env, fs, path::PathBuf};

/// `CdhCore.cmdDisp.OpCodeCompleted` becomes `OP_CODE_COMPLETED`.
fn constant_name(qualified: &str) -> String {
    let last = qualified.rsplit('.').next().unwrap_or(qualified);
    let mut out = String::new();
    let mut previous_lower = false;
    for c in last.chars() {
        if c.is_ascii_uppercase() && previous_lower {
            out.push('_');
        }
        previous_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        out.push(c.to_ascii_uppercase());
    }
    out
}

fn items<'a>(dictionary: &'a Value, key: &str) -> &'a Vec<Value> {
    dictionary[key]
        .as_array()
        .unwrap_or_else(|| panic!("dictionary has no {key} list"))
}

fn main() {
    println!("cargo:rerun-if-changed=dictionary.json");
    let text = fs::read_to_string("dictionary.json").expect("read dictionary.json");
    let dictionary: Value = serde_json::from_str(&text).expect("parse dictionary.json");
    let mut out = String::new();

    out.push_str("/// Command opcodes.\npub mod opcode {\n");
    for command in items(&dictionary, "commands") {
        let name = command["name"].as_str().expect("command name");
        let opcode = command["opcode"].as_u64().expect("opcode");
        writeln!(
            out,
            "    /// `{name}`\n    pub const {}: u32 = {opcode:#x};",
            constant_name(name)
        )
        .expect("write");
    }
    out.push_str("}\n\n/// Event ids and the names the GDS shows.\npub mod event {\n");
    for event in items(&dictionary, "events") {
        let name = event["name"].as_str().expect("event name");
        let id = event["id"].as_u64().expect("event id");
        let severity = event["severity"].as_str().expect("severity");
        writeln!(
            out,
            "    /// `{name}`\n    pub const {}: super::EventInfo = super::EventInfo {{ id: {id:#x}, severity: super::Severity::{}, name: \"{name}\" }};",
            constant_name(name),
            severity_variant(severity)
        )
        .expect("write");
    }
    out.push_str("}\n\n/// Telemetry channel ids and names.\npub mod channel {\n");
    for channel in items(&dictionary, "telemetryChannels") {
        let name = channel["name"].as_str().expect("channel name");
        let id = channel["id"].as_u64().expect("channel id");
        writeln!(
            out,
            "    /// `{name}`\n    pub const {}: super::ChannelInfo = super::ChannelInfo {{ id: {id:#x}, name: \"{name}\" }};",
            constant_name(name)
        )
        .expect("write");
    }
    out.push_str("}\n");

    let path = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("ids.rs");
    fs::write(path, out).expect("write ids.rs");
}

fn severity_variant(severity: &str) -> &'static str {
    match severity {
        "COMMAND" => "Command",
        "ACTIVITY_HI" => "ActivityHi",
        "ACTIVITY_LO" => "ActivityLo",
        "WARNING_HI" => "WarningHi",
        "WARNING_LO" => "WarningLo",
        "FATAL" => "Fatal",
        "DIAGNOSTIC" => "Diagnostic",
        other => panic!("unknown severity {other}"),
    }
}
