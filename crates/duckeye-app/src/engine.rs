//! The DuckDB engine: one in-memory connection to the libduckdb.so with extensions linked in.
use duckdb::Connection;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use duckeye_core::reader::{render_sql, toc_sql, Output, Reader};

// The SQLite inside libduckdb.so (sqlite_scanner) opens files itself, past DuckDB's lock, so
// open() puts a hook on it. A stock libduckdb has no SQLite, so the symbols are found at run time.
//
// Fail closed, all of it:
//   some of the three symbols found      -> refuse to open
//   none found, engine has sqlite_*      -> refuse to open
//   none found, engine has no sqlite_*   -> open without the hook (the lock keeps SQLite out)
//   all found, engine has sqlite_*       -> register, and refuse unless the hook ran on a probe
//   all found, engine has no sqlite_*    -> register (some other SQLite; nothing to probe)
type Init = unsafe extern "C" fn(*mut c_void, *mut *mut c_char, *const c_void) -> c_int;
type Authorizer = unsafe extern "C" fn(*mut c_void, c_int, *const c_char, *const c_char, *const c_char, *const c_char) -> c_int;

#[derive(Clone, Copy)]
struct Sqlite {
    auto_extension: unsafe extern "C" fn(Init) -> c_int,
    limit: unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int,
    set_authorizer: unsafe extern "C" fn(*mut c_void, Authorizer, *mut c_void) -> c_int,
}

static SQLITE: OnceLock<Result<Option<Sqlite>, String>> = OnceLock::new();
/// How often no_attach ran: what the probe in open() reads.
static HOOKED: AtomicUsize = AtomicUsize::new(0);

/// The loaded library that holds DuckDB. Not the global scope: on Android the app's libraries are
/// not in it, and another SQLite (the system's) is.
fn duckdb_handle() -> Result<*mut c_void, String> {
    let lost = || "file lock: cannot find the DuckDB library".to_string();
    // Safety: dladdr fills `info` when it returns non-zero, and dli_fname is then a C string.
    unsafe {
        let mut info: libc::Dl_info = std::mem::zeroed();
        let symbol = duckdb::ffi::duckdb_library_version as *const c_void;
        if libc::dladdr(symbol, &mut info) == 0 || info.dli_fname.is_null() { return Err(lost()); }
        let handle = libc::dlopen(info.dli_fname, libc::RTLD_NOLOAD | libc::RTLD_NOW);
        if handle.is_null() { Err(lost()) } else { Ok(handle) }
    }
}

/// All three symbols, or none of them. Anything between is an error.
fn sqlite_symbols(find: impl Fn(&CStr) -> *mut c_void) -> Result<Option<Sqlite>, String> {
    let p = [c"sqlite3_auto_extension", c"sqlite3_limit", c"sqlite3_set_authorizer"].map(find);
    match p.iter().filter(|p| !p.is_null()).count() {
        0 => Ok(None),
        // Safety: each pointer is the non-null address of the SQLite function of that name.
        3 => Ok(Some(unsafe {
            Sqlite {
                auto_extension: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(Init) -> c_int>(p[0]),
                limit: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void, c_int, c_int) -> c_int>(p[1]),
                set_authorizer: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void, Authorizer, *mut c_void) -> c_int>(p[2]),
            }
        })),
        n => Err(format!("file lock: the engine has {n} of the 3 SQLite functions the lock needs")),
    }
}

/// Refuses the PRAGMAs that name a path: temp_store_directory put SQLite's temp files in any folder
/// (measured), for the whole process. data_store_directory and lock_proxy_file are the other two.
unsafe extern "C" fn no_path_pragmas(_: *mut c_void, action: c_int, name: *const c_char, _: *const c_char, _: *const c_char, _: *const c_char) -> c_int {
    const SQLITE_PRAGMA: c_int = 19;
    const SQLITE_DENY: c_int = 1;
    if action != SQLITE_PRAGMA || name.is_null() { return 0; }
    let name = CStr::from_ptr(name).to_bytes();
    let denied = ["temp_store_directory", "data_store_directory", "lock_proxy_file"].iter().any(|p| name.eq_ignore_ascii_case(p.as_bytes()));
    if denied { SQLITE_DENY } else { 0 }
}

/// Runs on every SQLite connection as it opens. No SQL can ATTACH there, so none reaches another
/// file: sqlite_query, sqlite_execute, a stored view or query() alike, and VACUUM INTO with them.
/// No SQL can raise the limit again.
unsafe extern "C" fn no_attach(db: *mut c_void, _err: *mut *mut c_char, _api: *const c_void) -> c_int {
    const SQLITE_LIMIT_ATTACHED: c_int = 7;
    const SQLITE_ERROR: c_int = 1;
    // Registered only after SQLITE is set; an error here fails SQLite's open.
    let Some(Ok(Some(sqlite))) = SQLITE.get() else { return SQLITE_ERROR };
    HOOKED.fetch_add(1, Ordering::SeqCst);
    (sqlite.limit)(db, SQLITE_LIMIT_ATTACHED, 0);
    (sqlite.set_authorizer)(db, no_path_pragmas, std::ptr::null_mut())
}

const HAS_SQLITE: &str = "SELECT count(*) > 0 FROM duckdb_functions() WHERE function_name IN ('sqlite_query', 'sqlite_scan', 'sqlite_attach')";

/// Opens the engine. Autoload and autoinstall are off, so any hidden LOAD fails loudly:
/// every extension the app uses must be linked in.
/// `allowed`: the only folders SQL may read or write: the folders the app puts copies in (not the
/// whole cache, #137). The first holds the spill folder. Every file the app opens is a copy there, and the app fetches links itself, so DuckDB needs no network.
/// Empty refuses every file.
/// `ca_file`: the CA certificates httpfs checks https:// and s3:// against (engine p5).
/// Android has no /etc/ssl, where httpfs's OpenSSL looks by default.
pub fn open(ca_file: Option<&str>, allowed: &[String]) -> Result<Connection, String> {
    // Before any SQLite connection exists. Registering the same function again does nothing.
    let sqlite = SQLITE.get_or_init(|| {
        let lib = duckdb_handle()?;
        // Safety: a live handle and a NUL-terminated name.
        sqlite_symbols(|name| unsafe { libc::dlsym(lib, name.as_ptr()) })
    }).clone()?;
    if let Some(s) = sqlite {
        if unsafe { (s.auto_extension)(no_attach) } != 0 { return Err("file lock: SQLite did not take its limit".into()); }
    }
    let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
    conn.execute_batch("SET autoinstall_known_extensions = false; SET autoload_known_extensions = false;")
        .map_err(|e| e.to_string())?;
    let has_sqlite: bool = conn.query_row(HAS_SQLITE, [], |r| r.get(0)).map_err(|e| format!("file lock: {e}"))?;
    if has_sqlite {
        let unhooked = "file lock: the engine has SQLite, and the lock cannot reach it";
        if sqlite.is_none() { return Err(unhooked.into()); }
        // The symbols could be another SQLite's. Opening one here must run the hook.
        let before = HOOKED.load(Ordering::SeqCst);
        conn.execute_batch("ATTACH ':memory:' AS duckeye_probe (TYPE sqlite); DETACH duckeye_probe").map_err(|e| format!("file lock: {e}"))?;
        if HOOKED.load(Ordering::SeqCst) == before { return Err(unhooked.into()); }
    }
    if let Some(f) = ca_file {
        conn.execute_batch(&format!("SET ca_cert_file = '{}'", f.replace('\'', "''"))).map_err(|e| format!("ca_cert_file: {e}"))?;
    }
    let lit = |s: &str| format!("'{}'", s.replace('\'', "''"));
    // Spill files: the default is ./.tmp, outside the lock. With no folder allowed, spilling is off
    // (an empty name): a query that needs more memory fails, and nothing is written outside (#137).
    let spill = allowed.first().map(|d| format!("{d}/duckdb-tmp")).unwrap_or_default();
    conn.execute_batch(&format!("SET temp_directory = {}", lit(&spill))).map_err(|e| format!("temp_directory: {e}"))?;
    // Nothing after this may change the engine's settings: not a typed expression, not a
    // stored macro (second-session's plan review, 2026-11-12). Measured: tables, views and
    // COPY still work; SET is refused.
    // duckdb_extensions() lists the home folder's extensions, which the lock refuses: read it now,
    // for `loaded` (the self test).
    conn.execute_batch("CREATE TEMP TABLE duckeye_loaded AS SELECT extension_name, extension_version, install_mode FROM duckdb_extensions() WHERE loaded")
        .map_err(|e| format!("extension list: {e}"))?;
    // After this DuckDB refuses every path outside `allowed`: `..`, symlinks, URLs, INSTALL.
    let dirs: Vec<String> = allowed.iter().map(|d| lit(&format!("{d}/"))).collect();
    conn.execute_batch(&format!("SET allowed_directories = [{}]; SET enable_external_access = false", dirs.join(", ")))
        .map_err(|e| format!("file lock: {e}"))?;
    conn.execute_batch("SET lock_configuration = true").map_err(|e| e.to_string())?;
    Ok(conn)
}

/// duckeye's output of type `output` for the file at `path`.
pub fn render(conn: &Connection, reader: Reader, output: Output, path: &str, reading: bool) -> Result<String, String> {
    let sql = render_sql(reader, output, reading).ok_or("no DuckDB reader for plain text")?;
    // The path goes in as the reader takes it: escaped for the readers that glob (data::reader_path).
    conn.query_row(&sql, [duckeye_core::data::reader_path(reader, path).as_ref()], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())
}

/// A document cut at `cap` blocks (Teague, 2026-11-12), and how many blocks are left out (0 when it
/// fits). One scan gives both.
pub fn render_capped(conn: &Connection, reader: Reader, output: Output, path: &str, reading: bool, cap: usize) -> Result<(String, u64), String> {
    let sql = duckeye_core::reader::render_and_count_sql(reader, output, reading, cap).ok_or("no DuckDB reader for plain text")?;
    // A page with no content blocks (a script-only shell) has an empty list: both columns are NULL (#83).
    let (body, n) = conn.query_row(&sql, [duckeye_core::data::reader_path(reader, path).as_ref()], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<i64>>(1)?))).map_err(|e| e.to_string())?;
    Ok((body.unwrap_or_default(), (n.unwrap_or(0).max(0) as u64).saturating_sub(cap as u64)))
}

/// The markdown that Share and Copy send: duckeye -t md.
pub fn markdown(conn: &Connection, reader: Reader, path: &str, reading: bool) -> Result<String, String> {
    render(conn, reader, Output::Markdown, path, reading)
}

/// One Contents entry: duckeye -T --json.
#[derive(serde::Deserialize, serde::Serialize, Clone)]
pub struct TocEntry {
    pub title: String,
    pub level: i32,
    pub indent: i32,
    /// A source file's definition (#23): the line it starts on, which the page scrolls to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<i64>,
}

/// A source file's Contents (#23): its classes and functions, for `language` (language_of's name).
/// A language without a grammar in the engine, or a file sitting_duck cannot parse, has none.
pub fn code_toc(conn: &Connection, path: &str, language: &str) -> Vec<TocEntry> {
    let Some(sql) = duckeye_core::reader::code_toc_sql(language) else { return vec![] };
    let json: Option<String> = conn.query_row(&sql, [path], |r| r.get(0)).unwrap_or(None);
    json.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

/// A source file's definitions (class views): None for a language without a grammar, or a file sitting_duck cannot parse.
pub fn definitions(conn: &Connection, path: &str, language: &str) -> Result<Option<Vec<duckeye_core::classes::Definition>>, String> {
    let Some(sql) = duckeye_core::classes::definitions_sql(language) else { return Ok(None) };
    let Ok(mut st) = conn.prepare(&sql) else { return Ok(None) };
    let rows = st.query_map([path], |r| Ok(duckeye_core::classes::Definition { name: r.get(0)?, kind: r.get::<_, Option<String>>(1)?.unwrap_or_default(), signature: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
        start_line: r.get::<_, i64>(3)? as u32, end_line: r.get::<_, i64>(4)? as u32, nest: r.get::<_, i64>(5)? as u32 }));
    refusal_as_error(rows.and_then(|r| r.collect::<Result<Vec<_>, _>>()))
}

/// #78: the lock's refusal is an error the caller sees; any other failure keeps its old meaning, None.
/// The engine's messages: "Permission Error" (allowed_directories) and "locked" (lock_configuration).
fn refusal_as_error<T>(r: Result<T, duckdb::Error>) -> Result<Option<T>, String> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if is_refusal(&e.to_string()) => Err(e.to_string()),
        Err(_) => Ok(None),
    }
}

pub fn is_refusal(message: &str) -> bool { message.contains("Permission Error") || message.contains("locked") }

/// A log's events (class views): None for a log with no events. The caller asks `log_summary` first
/// whether it is a log, and keeps that answer (the guess is slow).
pub fn events(conn: &Connection, path: &str) -> Result<Option<Vec<duckeye_core::classes::Event>>, String> {
    let Ok(mut st) = conn.prepare(&duckeye_core::classes::events_sql()) else { return Ok(None) };
    let rows = st.query_map([path], |r| Ok(duckeye_core::classes::Event { section: r.get(0)?, severity: r.get(1)?, status: r.get(2)?, message: r.get(3)?, ref_file: r.get(4)?,
        ref_line: r.get::<_, i64>(5)? as u32, error_code: r.get(6)?, test_name: r.get(7)?, log_line_start: r.get::<_, i64>(8)? as u32, log_line_end: r.get::<_, i64>(9)? as u32 }));
    Ok(refusal_as_error(rows.and_then(|r| r.collect::<Result<Vec<_>, _>>()))?.filter(|v| !v.is_empty()))
}

/// A log's summary (#24): duck_hunt's format, counts and failures. None for text that is no log
/// (prose, code), and for a log duck_hunt cannot read.
pub fn log_summary(conn: &Connection, path: &str) -> Option<duckeye_core::logs::Summary> {
    use duckeye_core::logs::{is_log, Summary, COUNTS_SQL, DETECT_SQL, ISSUES_SQL};
    // read_text globs its path (data::glob_literal); read_duck_hunt_log and read_ast take it literally (measured).
    let format: String = conn.query_row(DETECT_SQL, [duckeye_core::data::glob_literal(path).as_ref()], |r| r.get(0)).ok()?;
    if !is_log(&format) { return None; }
    let rows = |sql: &str| -> Option<Vec<(i64, String, String)>> {
        let mut st = conn.prepare(sql).ok()?;
        let it = st.query_map([path], |r| Ok((r.get::<_, i64>(0).unwrap_or(0), r.get::<_, String>(1)?, r.get::<_, String>(2).unwrap_or_default()))).ok()?;
        it.collect::<Result<Vec<_>, _>>().ok()
    };
    let mut st = conn.prepare(COUNTS_SQL).ok()?;
    let counts = st.query_map([path], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64))).ok()?.collect::<Result<Vec<_>, _>>().ok()?;
    if counts.is_empty() { return None; }
    Some(Summary { format, counts, issues: rows(ISSUES_SQL)? })
}

/// The Contents of the file, empty when it has no headings.
pub fn toc(conn: &Connection, reader: Reader, path: &str, reading: bool) -> Result<Vec<TocEntry>, String> {
    // Source code (#23): its classes and functions. A language without a grammar in the engine,
    // or a file sitting_duck cannot parse, has no Contents rather than an error.
    let Some(sql) = toc_sql(reader, reading) else { return Ok(vec![]) };
    let json: Option<String> = match conn.query_row(&sql, [duckeye_core::data::reader_path(reader, path).as_ref()], |r| r.get(0)) {
        Ok(j) => j,
        Err(duckdb::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(e.to_string()),
    };
    match json {
        Some(j) => serde_json::from_str(&j).map_err(|e| format!("contents: {e}")),
        None => Ok(vec![]),
    }
}

pub fn sha256(conn: &Connection, text: &str) -> Result<String, String> {
    conn.query_row("SELECT sha256(?)", [text], |r| r.get(0)).map_err(|e| e.to_string())
}

/// "name version install_mode" for each loaded extension.
pub fn loaded(conn: &Connection) -> Result<Vec<String>, String> {
    let mut st = conn
        .prepare(
            "SELECT extension_name || ' ' || coalesce(extension_version, '?') || ' ' || install_mode \
             FROM duckeye_loaded ORDER BY 1",
        )
        .map_err(|e| e.to_string())?;
    let rows = st.query_map([], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

// Data and Vis modes (phase 2d). load() fills the temp table duckeye_data; the rest read it.
use duckeye_core::{data, vis};

/// Loads the file into duckeye_data. Errors for plain text, which has no table.
/// Returns the CSV encoding it fell back to, if any.
pub fn load(conn: &Connection, reader: Reader, path: &str, reading: bool) -> Result<Option<&'static str>, String> {
    let sql = data::load_sql(reader, path, reading).ok_or("plain text has no table")?;
    let encoding = match conn.execute_batch(&sql) {
        Ok(()) => None,
        Err(e) if reader == Reader::Csv && data::needs_latin1(&e.to_string()) => {
            let sql = data::load_sql_encoding(reader, path, reading, Some("latin-1")).ok_or("no table")?;
            conn.execute_batch(&sql).map_err(|e| e.to_string())?;
            Some("latin-1")
        }
        Err(e) => return Err(e.to_string()),
    };
    conn.execute_batch(data::VIEWS_SQL).map_err(|e| e.to_string())?;
    Ok(encoding)
}

/// (name, type) of each column of duckeye_data.
pub fn columns(conn: &Connection, table: &str) -> Result<Vec<(String, String)>, String> {
    let mut st = conn.prepare(&data::columns_sql(table)).map_err(|e| e.to_string())?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

pub fn count(conn: &Connection, table: &str) -> Result<u64, String> {
    conn.query_row(&data::count_sql(table), [], |r| r.get::<_, i64>(0)).map(|n| n as u64).map_err(|e| e.to_string())
}

/// One VARCHAR from a query with no parameters (the CSV, JSON and markdown outputs).
pub fn text(conn: &Connection, sql: &str) -> Result<String, String> {
    conn.query_row(sql, [], |r| r.get::<_, Option<String>>(0)).map(|t| t.unwrap_or_default()).map_err(|e| e.to_string())
}

/// The table view's rows: the first `limit` (the row limit chosen in ☰), as text.
pub fn rows(conn: &Connection, table: &str, limit: usize) -> Result<data::Rows, String> {
    let columns = columns(conn, table)?;
    let n = columns.len();
    let mut st = conn.prepare(&data::rows_sql(table, limit)).map_err(|e| e.to_string())?;
    let rows = st
        .query_map([], |r| (0..n).map(|i| r.get::<_, Option<String>>(i)).collect::<Result<Vec<_>, _>>())
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(data::Rows { columns, rows, total: count(conn, table)?, gap: None })
}

/// Viz: the chart's points, and the size of what they were cut from (viz::viz_sql's total).
pub fn viz_points(conn: &Connection, sql: &str) -> Result<(Vec<duckeye_core::viz::Point>, u64), String> {
    let mut st = conn.prepare(sql).map_err(|e| e.to_string())?;
    let mut total = 0u64;
    let rows = st.query_map([], |r| {
        Ok((duckeye_core::viz::Point { xl: r.get::<_, Option<String>>(0)?.unwrap_or_default(), xn: r.get::<_, Option<f64>>(1)?,
            y: r.get::<_, Option<f64>>(2)?.unwrap_or(0.0), s: r.get::<_, Option<String>>(3)? }, r.get::<_, Option<i64>>(4)?.unwrap_or(0) as u64))
    }).map_err(|e| e.to_string())?;
    let mut points = vec![];
    for row in rows { let (p, t) = row.map_err(|e| e.to_string())?; total = t; points.push(p); }
    Ok((points, total))
}

/// One Vis profile per column.
pub fn profiles(conn: &Connection, table: &str) -> Result<(u64, Vec<vis::Profile>), String> {
    let mut out = vec![];
    for (name, ty) in columns(conn, table)? {
        let kind = vis::Kind::of(&ty);
        let (total, nonnull, distinct, min, max, mean, mean_len, min_len, max_len, lo, hi) = conn
            .query_row(&vis::stats_sql(table, &name, kind), [], |r| {
                Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64, r.get::<_, i64>(2)? as u64,
                    r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, Option<String>>(5)?,
                    r.get::<_, f64>(6)?, r.get::<_, Option<i64>>(7)?, r.get::<_, Option<i64>>(8)?,
                    r.get::<_, Option<f64>>(9)?, r.get::<_, Option<f64>>(10)?))
            })
            .map_err(|e| format!("{name}: {e}"))?;
        let chart_kind = vis::chart_for(kind, nonnull, distinct, mean_len);
        let (min, max, chart) = match chart_kind {
            vis::ChartKind::Histogram | vis::ChartKind::Lengths => {
                let mut bins = vec![0u64; vis::BINS];
                let mut st = conn.prepare(&vis::histogram_sql(table, &name, kind, chart_kind)).map_err(|e| e.to_string())?;
                for row in st.query_map([], |r| Ok((r.get::<_, i32>(0)?, r.get::<_, i64>(1)?))).map_err(|e| e.to_string())? {
                    let (k, n) = row.map_err(|e| e.to_string())?;
                    if let Some(b) = bins.get_mut(k as usize) { *b = n as u64; }
                }
                let (lo, hi) = if chart_kind == vis::ChartKind::Lengths {
                    (min_len.map(|n| n.to_string()), max_len.map(|n| n.to_string()))
                } else { (min, max) };
                (lo, hi, vis::Chart::Bins(bins))
            }
            vis::ChartKind::Top => {
                let mut st = conn.prepare(&vis::top_sql(table, &name)).map_err(|e| e.to_string())?;
                let top = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64)))
                    .map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
                (min, max, vis::Chart::Top(top))
            }
            vis::ChartKind::Nothing => (min, max, vis::Chart::Nothing),
        };
        let (lo, hi) = if chart_kind == vis::ChartKind::Lengths { (min_len.map(|n| n as f64), max_len.map(|n| n as f64)) } else { (lo, hi) };
        out.push(vis::Profile { name, ty, chart_kind, total, nonnull, distinct, min, max, mean, chart, lo, hi });
    }
    Ok((count(conn, table)?, out))
}

/// Runs the reader's query into duckeye_rows and returns the table the views read.
pub fn apply_query(conn: &Connection, query: &str) -> Result<&'static str, String> {
    if query.trim().is_empty() { return Ok("duckeye_data"); }
    // One statement, by DuckDB's parser: the batch below would run a second one too.
    let sql = data::query_sql(query)?;
    crate::statements::one(&sql).map_err(|e| format!("query: {e}"))?;
    conn.execute_batch(&sql).map_err(|e| format!("query: {e}"))?;
    Ok("duckeye_rows")
}

/// YAML from the yaml extension (engine p4): written to `scratch`, read back, removed.
pub fn yaml(conn: &Connection, table: &str, scratch: &std::path::Path, limit: usize) -> Result<String, String> {
    conn.execute_batch(&data::yaml_copy_sql(table, &scratch.display().to_string(), limit))
        .map_err(|e| format!("yaml: {e}"))?;
    let y = std::fs::read_to_string(scratch).map_err(|e| e.to_string());
    let _ = std::fs::remove_file(scratch);
    y
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Self-test lists the extensions on the engine the app uses, which is locked (#135).
    #[test]
    fn a_locked_engine_still_lists_its_extensions() {
        let conn = open(None, &[]).unwrap();
        let list = loaded(&conn).unwrap();
        assert!(list.iter().any(|x| x.starts_with("parquet ")), "{list:?}");
    }

    /// A file name is not a glob (B1): `a[1]`, `a*` and `a?` are files, each with its own marker, beside
    /// `a1`. Every engine call that binds a path must open the file it was given, under the file lock.
    #[test]
    fn a_file_name_is_not_a_glob_at_every_bind_site() {
        let cache = std::env::temp_dir().join(format!("duckeye-glob-{}", std::process::id())).join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        let conn = open(None, &[cache.display().to_string()]).unwrap();
        let names = [("a1", "MKONE"), ("a[1]", "MKBRK"), ("a*", "MKSTAR"), ("a?", "MKQM")];
        for (stem, m) in names {
            std::fs::write(cache.join(format!("{stem}.html")), format!("<html><body><h1>top</h1><h2>{m}</h2><h2>{m} two</h2></body></html>")).unwrap();
            std::fs::write(cache.join(format!("{stem}.md")), format!("# {m}\n")).unwrap();
            // a1 is prose, which duck_hunt does not read as a log: a glob that opens it gives a[1], a* and a? no summary.
            let log = if stem == "a1" { "nothing to see\n".to_string() } else { format!("src/main.c:3:5: error: {m} undeclared\n") };
            std::fs::write(cache.join(format!("{stem}.log")), log).unwrap();
        }
        let mut wrong = vec![];
        let mut check = |what: &str, stem: &str, own: &str, seen: Result<String, String>| {
            let seen = seen.unwrap_or_else(|e| format!("error: {e}"));
            let others: Vec<&str> = names.iter().map(|n| n.1).filter(|m| *m != own && seen.contains(m)).collect();
            if !seen.contains(own) || !others.is_empty() { wrong.push(format!("{what} {stem}: wanted {own}, got {}", seen.chars().take(100).collect::<String>())); }
        };
        for (stem, own) in names {
            let p = |ext: &str| cache.join(format!("{stem}.{ext}")).display().to_string();
            check("render html", stem, own, render(&conn, Reader::Html, Output::Text, &p("html"), false));
            check("render_capped html", stem, own, render_capped(&conn, Reader::Html, Output::Text, &p("html"), false, 10).map(|r| r.0));
            check("toc html", stem, own, toc(&conn, Reader::Html, &p("html"), false).map(|t| t.iter().map(|e| e.title.clone()).collect::<String>()));
            check("load html", stem, own, load(&conn, Reader::Html, &p("html"), false).and_then(|_| text(&conn, "SELECT to_json(list(t)) FROM duckeye_data t")));
            if stem != "a1" { check("log summary", stem, own, Ok(format!("{:?}", log_summary(&conn, &p("log")).map(|s| s.issues)))); }
            // read_markdown_blocks takes its path literally: it must stay as it was.
            check("render markdown", stem, own, render(&conn, Reader::Markdown, Output::Text, &p("md"), false));
        }
        let _ = std::fs::remove_dir_all(cache.parent().unwrap());
        assert!(wrong.is_empty(), "{} calls opened the wrong file:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// #83: a page with nothing to read (a script-only shell: no content blocks, so its block count is NULL) renders as an empty document, not an error.
    #[test]
    fn a_page_with_no_content_blocks_renders_empty() {
        let root = std::env::temp_dir().join(format!("duckeye-empty-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let page = root.join("empty.html");
        std::fs::write(&page, "<!doctype html><html><body><script>var app = 1</script></body></html>").unwrap();
        let conn = open(None, &[root.display().to_string()]).unwrap();
        let got = render_capped(&conn, Reader::Html, Output::Html, &page.display().to_string(), false, 100_000);
        std::fs::remove_dir_all(&root).unwrap();
        let (body, left) = got.expect("an empty page is a page, not an error");
        assert_eq!(left, 0);
        assert!(!body.contains("<p"), "{body}");
    }

    /// A folder the engine may use, beside a canary it may not (cosmic-duckeye#10, F1's reach).
    #[test]
    fn the_engine_reads_only_its_own_folders() {
        let root = std::env::temp_dir().join(format!("duckeye-lock-{}", std::process::id()));
        let (cache, outside) = (root.join("cache"), root.join("outside"));
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("canary.txt"), "CANARY").unwrap();
        std::fs::write(cache.join("a.csv"), "a,b\n1,2\n").unwrap();
        std::os::unix::fs::symlink(outside.join("canary.txt"), cache.join("link.txt")).unwrap();
        let conn = open(None, &[cache.display().to_string()]).unwrap();
        let try_sql = |sql: String| conn.execute_batch(&sql).map_err(|e| e.to_string());
        let (c, o) = (cache.display(), outside.display());
        for sql in [format!("CREATE TEMP TABLE x1 AS FROM read_text('{o}/canary.txt')"), format!("CREATE TEMP TABLE x2 AS FROM read_text('{c}/../outside/canary.txt')"),
            format!("CREATE TEMP TABLE x3 AS FROM read_text('{c}/link.txt')"), format!("COPY (SELECT 1) TO '{o}/w.csv'"), format!("ATTACH '{o}/n.duckdb' AS n"),
            "CREATE TEMP TABLE x4 AS FROM read_csv('http://127.0.0.1:9/a.csv')".into(), "CREATE TEMP TABLE x5 AS FROM read_parquet('https://127.0.0.1:9/a.parquet')".into(),
            "INSTALL spatial".into(), "SET enable_external_access = true".into()] {
            let e = try_sql(sql.clone()).expect_err(&sql);
            assert!(e.contains("Permission Error") || e.contains("locked"), "{sql}: refused for another reason: {e}");
        }
        // What the app does in its own folder still works.
        try_sql(format!("CREATE TEMP TABLE y AS FROM read_csv('{c}/a.csv'); COPY y TO '{c}/y.parquet' (FORMAT parquet); ATTACH '{c}/new.duckdb' AS own; DETACH own")).unwrap();
        assert_eq!(yaml(&conn, "y", &cache.join("y.yaml"), 5).unwrap().is_empty(), false);
        assert!(text(&conn, "SELECT current_setting('temp_directory')").unwrap().starts_with(&cache.display().to_string()), "spill files go to the cache");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// #137: with no folder allowed, DuckDB's spill folder stays at its default, `.tmp`, outside the lock.
    /// Empty turns spilling off: a query that needs more memory fails instead of writing there.
    #[test]
    fn an_engine_with_no_folder_has_no_spill_folder() {
        let conn = open(None, &[]).unwrap();
        assert_eq!(text(&conn, "SELECT current_setting('temp_directory')").unwrap(), "");
    }

    /// The #133 review, finding A: SQLite opens files itself, where DuckDB's lock does not look.
    #[test]
    fn sqlite_cannot_leave_the_lock_by_its_own_sql() {
        let root = std::env::temp_dir().join(format!("duckeye-lite-{}", std::process::id()));
        let (cache, outside) = (root.join("cache"), root.join("outside"));
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let (c, o) = (cache.display(), outside.display());
        duckdb::Connection::open_in_memory().unwrap().execute_batch(&format!(
            "ATTACH '{o}/s.sqlite' AS a (TYPE sqlite); CREATE TABLE a.t AS SELECT 'CANARY' AS v; ATTACH '{c}/in.sqlite' AS b (TYPE sqlite); CREATE TABLE b.t AS SELECT 1 AS v")).unwrap();
        let conn = open(None, &[cache.display().to_string()]).unwrap();
        conn.execute_batch(&format!("ATTACH '{c}/in.sqlite' AS duckeye_src (TYPE sqlite, READ_ONLY); ATTACH '{c}/in.sqlite' AS rw (TYPE sqlite)")).unwrap();
        let q = |s: &str| s.replace('\'', "''");
        let inner = |db: &str, sql: String| format!("FROM sqlite_query('{db}', '{}')", q(&sql));
        let read = inner("duckeye_src", format!("ATTACH '{o}/s.sqlite' AS e; SELECT json_extract('1', v) FROM e.t"));
        for sql in [read.clone(), format!("FROM query('{}')", q(&read)),
            inner("rw", format!("ATTACH '{o}/pwn.sqlite' AS e; SELECT 1")), inner("duckeye_src", format!("VACUUM INTO '{o}/vacuum.sqlite'")),
            format!("CALL sqlite_execute('rw', '{}')", q(&format!("ATTACH '{o}/exec.sqlite' AS x"))),
            inner("duckeye_src", format!("SELECT load_extension('{o}/s.sqlite')")),
            inner("duckeye_src", format!("SELECT readfile('{o}/s.sqlite') AS r")), inner("duckeye_src", format!("SELECT writefile('{o}/w.txt', 'x') AS w"))] {
            let r = conn.execute_batch(&format!("CREATE OR REPLACE TEMP TABLE r AS {}", if sql.starts_with("CALL") { "SELECT 1".to_string() } else { sql.clone() }))
                .and_then(|()| if sql.starts_with("CALL") { conn.execute_batch(&sql) } else { Ok(()) });
            let e = r.map_err(|e| e.to_string()).expect_err(&sql);
            assert!(!e.contains("near 'CANARY'") && !e.contains("path: 'CANARY'"), "{sql}: the value came back: {e}");
        }
        let left: Vec<_> = std::fs::read_dir(&outside).unwrap().map(|f| f.unwrap().file_name()).collect();
        assert_eq!(left, ["s.sqlite"], "nothing was written outside");
        // SQLite itself still answers.
        assert_eq!(text(&conn, "SELECT v::VARCHAR FROM sqlite_query('duckeye_src', 'SELECT v FROM t')").unwrap(), "1");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// SQLite's temp files follow PRAGMA temp_store_directory, past DuckDB's lock. It unlinks them
    /// at once, so a listing shows nothing: the folder's mtime is what a create moves.
    #[test]
    fn sqlite_temp_files_stay_out_of_other_folders() {
        let root = std::env::temp_dir().join(format!("duckeye-spill-{}", std::process::id()));
        let (cache, outside) = (root.join("cache"), root.join("outside"));
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let (c, o) = (cache.display(), outside.display());
        duckdb::Connection::open_in_memory().unwrap().execute_batch(&format!("ATTACH '{c}/in.sqlite' AS b (TYPE sqlite); CREATE TABLE b.t AS SELECT 1 AS v")).unwrap();
        let conn = open(None, &[cache.display().to_string()]).unwrap();
        conn.execute_batch(&format!("ATTACH '{c}/in.sqlite' AS duckeye_src (TYPE sqlite, READ_ONLY)")).unwrap();
        let run = |sql: String| conn.execute_batch(&format!("CREATE OR REPLACE TEMP TABLE r AS FROM sqlite_query('duckeye_src', '{}')", sql.replace('\'', "''"))).map_err(|e| e.to_string());
        let before = std::fs::metadata(&outside).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        // One statement with no PRAGMA: a newer sqlite_scanner refuses a PRAGMA on a READ_ONLY attach,
        // and the spill never ran. The sort (20 MB past SQLite's default 2 MB page cache) goes to disk.
        let spill = "WITH RECURSIVE c(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM c WHERE x < 100000) SELECT count(*) AS n FROM (SELECT randomblob(200) AS b FROM c ORDER BY b)";
        // The spill ran: SQLite's documented `sqlite3_temp_directory` points its temp files at a folder this
        // test watches (SQLITE_TMPDIR did not move them in this process). Without this, "nothing outside"
        // would pass on a spill that never happened. The setting is put back after the one run.
        let probe = root.join("probe");
        std::fs::create_dir_all(&probe).unwrap();
        // Safety: a live handle; the symbol is SQLite's `char *sqlite3_temp_directory`, read by each temp file's creation.
        let dir = unsafe { libc::dlsym(duckdb_handle().unwrap(), c"sqlite3_temp_directory".as_ptr()) }.cast::<*mut std::os::raw::c_char>();
        assert!(!dir.is_null(), "this engine does not export sqlite3_temp_directory");
        let mine = std::ffi::CString::new(probe.display().to_string()).unwrap().into_raw();
        let probed = std::fs::metadata(&probe).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let ran = unsafe { let old = *dir; *dir = mine; let r = run(spill.into()); *dir = old; r };
        ran.unwrap();
        assert_ne!(std::fs::metadata(&probe).unwrap().modified().unwrap(), probed, "the spill made no temp file: this test checks nothing");
        let asked: Vec<_> = [format!("PRAGMA temp_store_directory = '{o}'; SELECT 1 AS x"), format!("PRAGMA main.Temp_Store_Directory('{o}'); SELECT 1 AS x"),
            format!("SELECT * FROM pragma_temp_store_directory('{o}')"), format!("PRAGMA data_store_directory = '{o}'; SELECT 1 AS x")]
            .into_iter().map(|sql| { let r = run(sql.clone()); let _ = run(spill.into()); (sql, r) }).collect();
        assert_eq!(std::fs::metadata(&outside).unwrap().modified().unwrap(), before, "a file was made outside: {asked:?}");
        // The table form of the PRAGMA does not exist in this build; it is here in case one adds it.
        for (sql, r) in &asked {
            let want = if sql.starts_with("SELECT * FROM pragma_") { "no such table" } else { "not authorized" };
            assert!(r.as_ref().is_err_and(|e| e.contains(want)), "{sql}: want '{want}': {r:?}");
        }
        run(spill.into()).unwrap();   // a large sort still spills, in SQLite's own default folder
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_sqlite_symbols_are_all_or_none() {
        let some = |have: &'static [&'static str]| sqlite_symbols(move |n| {
            if have.contains(&n.to_str().unwrap()) { std::ptr::NonNull::<u8>::dangling().as_ptr().cast() } else { std::ptr::null_mut() }
        }).map(|s| s.is_some());
        assert_eq!(some(&[]), Ok(false));
        assert_eq!(some(&["sqlite3_auto_extension", "sqlite3_limit", "sqlite3_set_authorizer"]), Ok(true));
        assert!(some(&["sqlite3_auto_extension"]).is_err());
        assert!(some(&["sqlite3_limit", "sqlite3_set_authorizer"]).is_err());
    }

    /// A stock libduckdb: it opens, and nothing brings SQLite in after the lock (duckeye#72).
    #[test]
    #[ignore = "needs a libduckdb without SQLite: cargo test -p duckeye-app --lib -- --ignored"]
    fn an_engine_without_sqlite_opens_and_stays_without_it() {
        let cache = std::env::temp_dir().join(format!("duckeye-nolite-{}", std::process::id()));
        std::fs::create_dir_all(&cache).unwrap();
        let c = cache.display();
        // An empty file is a valid SQLite database; the header alone makes DuckDB sniff one.
        std::fs::write(cache.join("empty.sqlite"), "").unwrap();
        std::fs::write(cache.join("magic.db"), [&b"SQLite format 3\0"[..], &[0; 4080]].concat()).unwrap();
        let conn = open(None, &[c.to_string()]).unwrap();
        assert_eq!(text(&conn, "SELECT 'open'").unwrap(), "open");
        assert_eq!(text(&conn, &format!("SELECT ({HAS_SQLITE})::VARCHAR")).unwrap(), "false", "this test needs an engine without SQLite");
        for sql in ["LOAD sqlite".to_string(), "LOAD sqlite_scanner".into(), "INSTALL sqlite".into(),
            format!("ATTACH '{c}/empty.sqlite' AS a (TYPE sqlite)"), format!("ATTACH '{c}/magic.db' AS m"),
            format!("FROM sqlite_scan('{c}/empty.sqlite', 't')"), "FROM sqlite_query('a', 'SELECT 1')".into(),
            "SET autoload_known_extensions = true".into()] {
            let e = conn.execute_batch(&sql).expect_err(&sql);
            println!("{sql}: {e}");
            assert_eq!(text(&conn, &format!("SELECT ({HAS_SQLITE})::VARCHAR")).unwrap(), "false", "{sql} brought SQLite in");
        }
        // For the log: whether this box has an installed copy that an unlocked engine would load.
        println!("unlocked LOAD sqlite: {:?}", duckdb::Connection::open_in_memory().unwrap().execute_batch("LOAD sqlite").map_err(|e| e.to_string()));
        std::fs::remove_dir_all(&cache).unwrap();
    }
}
