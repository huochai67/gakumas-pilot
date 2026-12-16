use std::{fs, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=../../Cargo.lock");
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/refs/heads");
    let lock = fs::read_to_string("../../Cargo.lock").unwrap_or_default();
    let engine = lock
        .split("[[package]]")
        .find(|s| s.trim_start().starts_with("name = \"engine-core\""))
        .and_then(|s| s.lines().find(|l| l.starts_with("source = ")))
        .and_then(|s| s.split_once('#'))
        .map(|(_, sha)| sha.trim_end_matches('"'))
        .unwrap_or("unknown");
    println!("cargo:rustc-env=PILOT_ENGINE_REV={engine}");
    let rev = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=PILOT_REV={}", rev.trim());
}
