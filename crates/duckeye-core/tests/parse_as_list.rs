//! #110: "Parsed as" opens a database under another name. The list itself is checked in
//! each front end against `Reader::named` (duckeye-android: src-tauri/tests/frontend_matches_core.rs).
use duckeye_core::{reader::Reader, share::{classify, Share, Source}, source::{parse_as_database, DbKind}};

fn file(name: &str, bytes: &[u8]) -> String {
    let path = std::env::temp_dir().join(format!("duckeye-110-{}-{name}", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    path.display().to_string()
}

/// A database under another name opens through the same path as a shared database.
#[test]
fn a_misnamed_database_opens_as_a_database() {
    let duck = file("a.txt", b"\0\0\0\0\0\0\0\0DUCK\0\0\0\0");
    let lite = file("b.csv", b"SQLite format 3\0rest");
    for (value, path, name, kind, shown) in [
        ("duckdb", &duck, "a.txt", DbKind::DuckDb, "a.txt.duckdb"),
        ("sqlite", &lite, "b.csv", DbKind::Sqlite, "b.csv.sqlite"),
        // Its name already says so: unchanged.
        ("sqlite", &lite, "b.sqlite3", DbKind::Sqlite, "b.sqlite3"),
    ] {
        let (mime, name) = parse_as_database(value, path, name).unwrap().unwrap();
        assert_eq!(name, shown);
        let got = classify(Share::File { path: path.clone(), mime: Some(mime.into()), name: Some(name) }).unwrap();
        assert!(matches!(got, Source::Database { kind: k, .. } if k == kind), "{got:?}");
    }
}

/// #112 F1: a database under a data file's name must open as the database: its CSV, JSON or Parquet
/// read fails, and then nothing is open for "Parsed as" to act on.
#[test]
fn a_database_named_like_data_opens_as_a_database() {
    let duck = file("f1.duckdb-bytes", b"\x01\x02\x03\x04\x05\x06\x07\x08DUCK\x40\0\0\0\0\0\0\0");
    let lite = file("f1.sqlite-bytes", b"SQLite format 3\0rest");
    for (name, mime) in [("x.csv", "text/csv"), ("x.json", "application/json"), ("x.parquet", "application/octet-stream")] {
        for (path, kind) in [(&duck, DbKind::DuckDb), (&lite, DbKind::Sqlite)] {
            let got = classify(Share::File { path: path.clone(), mime: Some(mime.into()), name: Some(name.into()) }).unwrap();
            assert!(matches!(got, Source::Database { kind: k, .. } if k == kind), "{name}: {got:?}");
        }
    }
    // Text that happens to hold DUCK at bytes 8..12 is still its own format.
    let text = file("f1.text", b"name,id,DUCK,pond\n1,2,3,4\n");
    let got = classify(Share::File { path: text, mime: Some("text/csv".into()), name: Some("x.csv".into()) }).unwrap();
    assert!(matches!(got, Source::File { reader: Reader::Csv, .. }), "{got:?}");
}

/// #112 D1: files the app's own engine wrote, in 2.0 storage (version 999) and v1 storage (64).
#[test]
fn a_real_duckdb_file_named_like_data_opens_as_a_database() {
    for fixture in ["storage-v2.duckdb", "storage-v1.duckdb"] {
        let path = format!("{}/tests/fixtures/{fixture}", env!("CARGO_MANIFEST_DIR"));
        for (name, mime) in [("x.csv", "text/csv"), ("x.json", "application/json"), ("x.parquet", "application/octet-stream")] {
            let got = classify(Share::File { path: path.clone(), mime: Some(mime.into()), name: Some(name.into()) }).unwrap();
            assert!(matches!(got, Source::Database { kind: DbKind::DuckDb, .. }), "{fixture} as {name}: {got:?}");
        }
    }
}

/// The #106 magic check: a file that is not that database is refused before anything is attached.
#[test]
fn a_file_that_is_not_a_database_is_refused() {
    let csv = file("c.csv", b"id,name\n1,a\n");
    let lite = file("d.db", b"SQLite format 3\0rest");
    let empty = file("e", b"");
    for (value, path) in [("duckdb", &csv), ("sqlite", &csv), ("duckdb", &lite), ("sqlite", &empty), ("duckdb", &"/nonexistent".to_string())] {
        let e = parse_as_database(value, path, "f").unwrap().unwrap_err();
        assert!(e.contains("f"), "{value} {path}: {e}");
    }
    assert!(parse_as_database("csv", &csv, "c.csv").is_none(), "a format is not a database");
}
