//! #112 F2 and #113: a fetched file stays on disk while the database is attached, or while a
//! history or Recent entry points at it. SQLite reopens its file by path.
use duckeye_core::fetched::{fetch_path, remove_other_fetches};
use std::path::PathBuf;

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("duckeye-112-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn only_what_nothing_points_at_is_removed() {
    let d = dir("keep");
    let [screen, attached, history, old] = ["screen", "attached", "history", "old"].map(|n| {
        let p = d.join(n);
        std::fs::write(&p, n).unwrap();
        p
    });
    let held = [attached.display().to_string(), history.display().to_string()];
    remove_other_fetches(&d, &[screen.as_path()], &held);
    assert!(screen.exists() && attached.exists() && history.exists());
    assert!(!old.exists(), "a copy nothing points at goes");
}

/// A fetch's id restarts with the app, and a kept copy outlives it: never write over one.
#[test]
fn a_new_fetch_never_takes_a_kept_copys_name() {
    let d = dir("name");
    assert_eq!(fetch_path(&d, 1, "db"), d.join("page-1.db"));
    std::fs::write(d.join("page-1.db"), b"kept").unwrap();
    std::fs::write(d.join("page-2.db"), b"kept").unwrap();
    assert_eq!(fetch_path(&d, 1, "db"), d.join("page-3.db"));
}
