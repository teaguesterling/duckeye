//! How many statements a batch holds, by DuckDB's own parser (review A #1). Typed SQL runs
//! as a batch, because CREATE and COPY cannot be prepared, so the batch must be exactly one
//! statement. duckdb-rs gives no safe count: its prepare() EXECUTES every statement but the
//! last. duckdb_extract_statements only parses. It runs on a private in-memory database that
//! holds nothing, opened once, so no statement can reach the app's data.
use duckdb::ffi;
use std::ffi::{CStr, CString};
use std::sync::{Mutex, OnceLock};

struct Parser { _db: ffi::duckdb_database, con: ffi::duckdb_connection }
// The handles are used only under the Mutex below.
unsafe impl Send for Parser {}

fn parser() -> Result<&'static Mutex<Parser>, String> {
    static P: OnceLock<Result<Mutex<Parser>, String>> = OnceLock::new();
    P.get_or_init(|| unsafe {
        let (mut db, mut con) = (std::ptr::null_mut(), std::ptr::null_mut());
        if ffi::duckdb_open(std::ptr::null(), &mut db) != ffi::DuckDBSuccess { return Err("the SQL parser did not open".into()); }
        if ffi::duckdb_connect(db, &mut con) != ffi::DuckDBSuccess { return Err("the SQL parser did not connect".into()); }
        Ok(Mutex::new(Parser { _db: db, con }))
    }).as_ref().map_err(|e| e.clone())
}

/// The number of statements in `sql`; a parse error is an Err with DuckDB's message.
pub fn count(sql: &str) -> Result<usize, String> {
    let p = parser()?.lock().map_err(|_| "the SQL parser is poisoned".to_string())?;
    let c = CString::new(sql).map_err(|_| "a NUL byte in the SQL".to_string())?;
    unsafe {
        let mut ex = std::ptr::null_mut();
        let n = ffi::duckdb_extract_statements(p.con, c.as_ptr(), &mut ex);
        let out = if n == 0 {
            let e = ffi::duckdb_extract_statements_error(ex);
            Err(if e.is_null() { "no statement".to_string() } else { CStr::from_ptr(e).to_string_lossy().into_owned() })
        } else { Ok(n as usize) };
        ffi::duckdb_destroy_extracted(&mut ex);
        out
    }
}

/// Ok when `sql` is exactly one statement.
pub fn one(sql: &str) -> Result<(), String> {
    match count(sql)? { 1 => Ok(()), n => Err(format!("one SQL statement only (DuckDB read {n})")) }
}
