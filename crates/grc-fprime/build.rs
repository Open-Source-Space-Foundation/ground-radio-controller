//! Generates the dictionary ids from `dictionary.json`.
//!
//! The file is generated from the FPP model in `dictionary/` and holds the
//! items the Rust stick keeps. It is also the dictionary the GDS loads, so the
//! firmware and the GDS read one source.

use serde_json::Value;
use std::error::Error;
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

fn items<'a>(dictionary: &'a Value, key: &str) -> Result<&'a Vec<Value>, Box<dyn Error>> {
    dictionary[key]
        .as_array()
        .ok_or_else(|| format!("dictionary has no {key} list").into())
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=dictionary.json");
    let text = fs::read_to_string("dictionary.json")?;
    let dictionary: Value = serde_json::from_str(&text)?;
    let mut out = String::new();

    out.push_str("/// Command opcodes.\npub mod opcode {\n");
    for command in items(&dictionary, "commands")? {
        let name = command["name"].as_str().ok_or("command name")?;
        let opcode = command["opcode"].as_u64().ok_or("opcode")?;
        writeln!(
            out,
            "    /// `{name}`\n    pub const {}: u32 = {opcode:#x};",
            constant_name(name)
        )?;
    }
    out.push_str("}\n\n/// Event ids and the names the GDS shows.\npub mod event {\n");
    for event in items(&dictionary, "events")? {
        let name = event["name"].as_str().ok_or("event name")?;
        let id = event["id"].as_u64().ok_or("event id")?;
        let severity = event["severity"].as_str().ok_or("severity")?;
        writeln!(
            out,
            "    /// `{name}`\n    pub const {}: super::EventInfo = super::EventInfo {{ id: {id:#x}, severity: super::Severity::{}, name: \"{name}\" }};",
            constant_name(name),
            severity_variant(severity)?
        )?;
    }
    out.push_str("}\n\n/// Telemetry channel ids and names.\npub mod channel {\n");
    for channel in items(&dictionary, "telemetryChannels")? {
        let name = channel["name"].as_str().ok_or("channel name")?;
        let id = channel["id"].as_u64().ok_or("channel id")?;
        writeln!(
            out,
            "    /// `{name}`\n    pub const {}: super::ChannelInfo = super::ChannelInfo {{ id: {id:#x}, name: \"{name}\" }};",
            constant_name(name)
        )?;
    }
    out.push_str("}\n");

    let path = PathBuf::from(env::var_os("OUT_DIR").ok_or("OUT_DIR not set")?).join("ids.rs");
    fs::write(path, out)?;
    Ok(())
}

fn severity_variant(severity: &str) -> Result<&'static str, Box<dyn Error>> {
    match severity {
        "COMMAND" => Ok("Command"),
        "ACTIVITY_HI" => Ok("ActivityHi"),
        "ACTIVITY_LO" => Ok("ActivityLo"),
        "WARNING_HI" => Ok("WarningHi"),
        "WARNING_LO" => Ok("WarningLo"),
        "FATAL" => Ok("Fatal"),
        "DIAGNOSTIC" => Ok("Diagnostic"),
        other => Err(format!("unknown severity {other}").into()),
    }
}
