//! The version is the script's DUCKEYE_VERSION line: one copy, read at build time.
fn main() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../duckeye");
    println!("cargo:rerun-if-changed={script}");
    let text = std::fs::read_to_string(script).expect("the duckeye script at the repo root");
    let v = text.lines().find_map(|l| l.strip_prefix("DUCKEYE_VERSION=")).expect("DUCKEYE_VERSION= in the script");
    println!("cargo:rustc-env=DUCKEYE_VERSION={}", v.trim());
}
