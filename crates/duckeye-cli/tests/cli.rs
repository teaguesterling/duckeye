//! The binary as a user runs it.
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::process::{Command, Stdio};

fn duckeye_rs() -> Command {
    Command::new(env!("CARGO_BIN_EXE_duckeye-rs"))
}

/// A file name need not be UTF-8. Such a call is the script's, with the bytes unchanged; a
/// panic here would replace the script's own message and exit code. `echo` stands in for it.
#[test]
fn a_non_utf8_argument_goes_to_the_script() {
    let name = OsStr::from_bytes(b"bad\xff.md");
    let out = duckeye_rs().args(["-t", "md"]).arg(name).env("DUCKEYE_SCRIPT", "/bin/echo").output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(out.stdout, b"-t md bad\xff.md\n");
}

/// Output lost to a full disk must not look like success. Needs the extensions `duckeye
/// --init` installs: without them the run goes to the script (`false`) and no message shows.
#[test]
fn a_write_error_on_a_native_render_fails_with_a_message() {
    let full = std::fs::OpenOptions::new().write(true).open("/dev/full").unwrap();
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/../duckeye-core/tests/fixtures/a.md");
    let out = duckeye_rs().args(["-t", "md", fixture]).env("DUCKEYE_SCRIPT", "/bin/false")
        .stdout(Stdio::from(full)).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("duckeye: cannot write"), "{err}");
}

/// A reader that stops early (`| head`) is not an error to report: the script exits 141
/// (SIGPIPE) and says nothing, and so does the native render.
#[test]
fn a_closed_pipe_on_a_native_render_is_quiet() {
    let page = concat!(env!("CARGO_MANIFEST_DIR"), "/../duckeye-app/selftest/wiki_large.html");
    let mut child = duckeye_rs().args(["-t", "html", page]).env("DUCKEYE_SCRIPT", "/bin/false")
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(141));
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

/// B1: a file that exists is opened as itself. `e[1].html` beside `e1.html` is one file, not the
/// glob for the other. Needs the extensions `duckeye --init` installs (else the run goes to the
/// script, `false`, and the test fails with its message).
#[test]
fn a_native_render_opens_the_file_not_its_glob() {
    let dir = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".into());
    let dir = std::path::Path::new(&dir).join(format!("duckeye-b1-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("e[1].html"), "<html><body><h1>LIT_HT</h1></body></html>\n").unwrap();
    std::fs::write(dir.join("e1.html"), "<html><body><h1>DECOY_HT</h1></body></html>\n").unwrap();
    let out = duckeye_rs().args(["-t", "md"]).arg(dir.join("e[1].html")).env("DUCKEYE_SCRIPT", "/bin/false").output().unwrap();
    let (so, err) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(out.status.code(), Some(0), "{err}");
    assert!(so.contains("LIT_HT") && !so.contains("DECOY_HT"), "{so}");
}
