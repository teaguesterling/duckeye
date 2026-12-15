//! #112 F2 and #113: a fetched file stays on disk while the database is attached, or while a
//! history or Recent entry points at it. SQLite reopens its file by path.
use duckeye_core::fetched::{cap_total, fetch_path, remove_other_fetches};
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
    let first = fetch_path(&d, 1, "db");
    assert_eq!(first.extension().unwrap(), "db");
    std::fs::write(&first, b"kept").unwrap();
    std::fs::write(d.join("page-2.db"), b"kept").unwrap();
    let next = fetch_path(&d, 1, "db");
    assert!(next != first && next != d.join("page-2.db") && !next.exists(), "{next:?}");
}

/// #115: Clear cache removes the copies, but history and Recent keep their paths. A new fetch must
/// not take a name an old entry still holds, or that entry opens the other file under its old label.
#[test]
fn a_name_freed_by_clearing_the_cache_is_not_given_out_again() {
    let d = dir("freed");
    let first = fetch_path(&d, 1, "html");
    std::fs::write(&first, b"old").unwrap();
    std::fs::remove_file(&first).unwrap();
    assert_ne!(fetch_path(&d, 1, "html"), first, "page id 1 restarted after the app did");
    assert_ne!(fetch_path(&d, 1, "html"), fetch_path(&d, 1, "html"), "no file was made between the two calls");
}

/// #114: copies are held for history and Recent, 256 MiB each; the folder keeps to a total.
#[test]
fn over_the_cap_the_oldest_copy_goes_first() {
    use std::time::{Duration, SystemTime};
    let d = dir("cap");
    let [a, b, c, shown, db] = ["a", "b", "c", "shown", "db"].map(|n| d.join(n));
    let now = SystemTime::now();
    // Ages: a is the oldest, then b, c; `shown` and `db` are older than all of them.
    for (p, age) in [(&shown, 90), (&db, 80), (&a, 50), (&b, 40), (&c, 30)] {
        let f = std::fs::File::create(p).unwrap();
        f.set_len(100).unwrap();
        f.set_modified(now - Duration::from_secs(age)).unwrap();
    }
    cap_total(&d, &[shown.as_path()], &[db.display().to_string()], 350);
    assert!(!a.exists() && !b.exists(), "the oldest of the rest go first");
    assert!(c.exists(), "500 bytes over 350 needs two removed, not three (the kept two count)");
    assert!(shown.exists() && db.exists(), "the copy on screen and the attached database stay, over the cap or not");
    cap_total(&d, &[shown.as_path()], &[db.display().to_string()], 0);
    assert!(!c.exists() && shown.exists() && db.exists());
}
