//! The duckeye script, for what the Rust CLI does not cover yet.
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};

/// Where the script is: DUCKEYE_SCRIPT; then, in a debug build only, the script this binary
/// was built from (a checkout); then `duckeye` on PATH, never this binary itself.
pub fn find() -> Option<PathBuf> {
    find_in(std::env::var_os("DUCKEYE_SCRIPT"), build_time_path(), std::env::var_os("PATH"))
}

/// The script in the checkout this binary was built in. A release binary has no such path:
/// it can run on another machine, where the stored path names an unrelated file.
fn build_time_path() -> Option<PathBuf> {
    cfg!(debug_assertions).then(|| Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../duckeye")).to_path_buf())
}

fn find_in(env: Option<std::ffi::OsString>, built: Option<PathBuf>, path: Option<std::ffi::OsString>) -> Option<PathBuf> {
    if let Some(p) = env {
        return Some(PathBuf::from(p));
    }
    if let Some(built) = built.filter(|b| b.is_file()) {
        return Some(built);
    }
    let me = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    std::env::split_paths(&path?)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_time_path_is_not_used_when_the_lookup_is_given_none() {
        let dir = std::env::temp_dir().join(format!("duckeye-script-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let planted = dir.join("duckeye");
        std::fs::write(&planted, "#!/bin/sh\n").unwrap();
        assert_eq!(find_in(None, None, Some("".into())), None);
        assert_eq!(find_in(None, Some(planted.clone()), Some("".into())), Some(planted));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(not(debug_assertions))]
    #[test]
    fn a_release_build_has_no_build_time_path() {
        assert_eq!(build_time_path(), None);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_debug_build_keeps_the_build_time_path() {
        assert!(build_time_path().is_some());
    }
}
