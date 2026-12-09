//! The duckeye script, for what the Rust CLI does not cover yet.
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};

/// Where the script is: DUCKEYE_SCRIPT; then the script this binary was built from (a
/// checkout); then `duckeye` on PATH, never this binary itself.
pub fn find() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("DUCKEYE_SCRIPT") {
        return Some(PathBuf::from(p));
    }
    let built = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../duckeye"));
    if built.is_file() {
        return Some(built.to_path_buf());
    }
    let me = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join("duckeye"))
        .find(|p| p.is_file() && p.canonicalize().ok() != me)
}

/// The name this program was run by, without its directory: `der` and `dep` change what
/// the script does.
pub fn invoked() -> std::ffi::OsString {
    std::env::args_os().next().and_then(|a| Path::new(&a).file_name().map(Into::into)).unwrap_or_default()
}

/// Replaces this process with the script, with the same arguments. Does not return.
pub fn exec(args: &[std::ffi::OsString]) -> ! {
    let Some(script) = find() else {
        eprintln!("duckeye: cannot find the duckeye script (set DUCKEYE_SCRIPT)");
        std::process::exit(127);
    };
    let err = std::process::Command::new(&script).args(args).env("DUCKEYE_ARGV0", invoked()).exec();
    eprintln!("duckeye: cannot run {}: {err}", script.display());
    std::process::exit(126);
}
