//! CISO ruling 1 (2026-12-07): a generated column runs its expression on every read, with the
//! app's scalar functions, so a table that has one is the file's own SQL, as a view is. The app
//! must list it as something other than a plain "table": a plain table opens with no question,
//! and the largest-table pick never lands on it.
//! Runs list_sql() through the DuckDB CLI on a file built here. It FAILS when duckdb is missing.
use duckeye_core::source::{attach_sql, first, list_sql, DbKind, Table};
use std::process::Command;

fn duckdb(args: &[&str]) -> String {
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    let out = Command::new(&bin).arg("-no-agent").args(args).output().unwrap_or_else(|e| panic!("cannot run {bin}: {e}"));
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{bin} failed: {}{stdout}", String::from_utf8_lossy(&out.stderr));
    stdout
}

/// The tables list_sql gives for a file with: `plain` (a column with a DEFAULT, which runs only on
/// INSERT), `gen` (a generated column, which runs on every read) and a view.
fn listed() -> Vec<Table> {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);   // the tests run in parallel
    let path = format!("{}/gencols-{}-{}.duckdb", std::env::temp_dir().display(), std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst));
    let _ = std::fs::remove_file(&path);
    duckdb(&[&path, "-c", "CREATE TABLE plain(a VARCHAR, b VARCHAR DEFAULT upper('z')); \
                           CREATE TABLE gen(a VARCHAR, b VARCHAR GENERATED ALWAYS AS (upper(a)) VIRTUAL); \
                           INSERT INTO gen(a) SELECT 'x' FROM range(5); INSERT INTO plain(a) VALUES ('p'); \
                           CREATE VIEW v AS SELECT 1 AS one;"]);
    let out = duckdb(&["-csv", "-noheader", "-c", &format!("{}; {}", attach_sql(&path, DbKind::DuckDb), list_sql())]);
    let _ = std::fs::remove_file(&path);
    // One CSV row per table: schema,name,kind,rows (the names here hold no comma).
    out.lines().map(|l| { let f: Vec<&str> = l.split(',').collect(); Table::db(f[0], f[1], f[2], f[3].parse().ok()) }).collect()
}

#[test]
fn a_table_with_a_generated_column_is_not_listed_as_a_plain_table() {
    let tables = listed();
    let kind = |n: &str| tables.iter().find(|t| t.name == n).unwrap_or_else(|| panic!("{n} not listed: {tables:?}")).kind.clone();
    assert_eq!(kind("plain"), "table", "a DEFAULT runs only on INSERT: a plain table opens with no question");
    assert_ne!(kind("gen"), "table", "a generated column runs on every read: it needs the reader's confirmation");
    assert_eq!(kind("v"), "view");
}

#[test]
fn the_largest_table_pick_skips_a_table_with_a_generated_column() {
    // `gen` has 5 rows and `plain` has 1: the pick must still be `plain`, so opening a file runs no file SQL.
    let tables = listed();
    let i = first(&tables).expect("a plain table to open on");
    assert_eq!(tables[i].name, "plain", "{tables:?}");
}
