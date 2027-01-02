use std::process::Command;

/// Embeds the commit so that the user interface can look for newer versions.
fn main() {
    let commit = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .unwrap_or_default();
    println!("cargo:rustc-env=SATVIEWER_COMMIT={}", commit.trim());
    println!("cargo:rerun-if-changed=build.rs");
    // Changes with every commit, pull and checkout.
    println!("cargo:rerun-if-changed=../../.git/logs/HEAD");
}
