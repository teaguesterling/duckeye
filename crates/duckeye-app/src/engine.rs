//! The DuckDB engine: one in-memory connection to the libduckdb.so with extensions linked in.
use duckdb::Connection;
use duckeye_core::reader::{render_sql, toc_sql, Output, Reader};

/// Opens the engine. Autoload and autoinstall are off, so any hidden LOAD fails loudly:
/// every extension the app uses must be linked in.
/// `ca_file`: the CA certificates httpfs checks https:// and s3:// against (engine p5).
/// Android has no /etc/ssl, where httpfs's OpenSSL looks by default.
pub fn open(ca_file: Option<&str>) -> Result<Connection, String> {
    let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
    conn.execute_batch("SET autoinstall_known_extensions = false; SET autoload_known_extensions = false;")
        .map_err(|e| e.to_string())?;
    if let Some(f) = ca_file {
        conn.execute_batch(&format!("SET ca_cert_file = '{}'", f.replace('\'', "''"))).map_err(|e| format!("ca_cert_file: {e}"))?;
    }
    // Nothing after this may change the engine's settings: not a typed expression, not a
    // stored macro (second-session's plan review, 2026-11-12). Measured: tables, views and
    // COPY still work; SET is refused.
    conn.execute_batch("SET lock_configuration = true").map_err(|e| e.to_string())?;
    Ok(conn)
}

/// duckeye's output of type `output` for the file at `path`.
pub fn render(conn: &Connection, reader: Reader, output: Output, path: &str, reading: bool) -> Result<String, String> {
    let sql = render_sql(reader, output, reading).ok_or("no DuckDB reader for plain text")?;
    conn.query_row(&sql, [path], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())
}

/// A document cut at `cap` blocks (Teague, 2026-11-12), and how many blocks are left out (0 when it
/// fits). One scan gives both.
pub fn render_capped(conn: &Connection, reader: Reader, output: Output, path: &str, reading: bool, cap: usize) -> Result<(String, u64), String> {
    let sql = duckeye_core::reader::render_and_count_sql(reader, output, reading, cap).ok_or("no DuckDB reader for plain text")?;
    let (body, n) = conn.query_row(&sql, [path], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map_err(|e| e.to_string())?;
    Ok((body, (n.max(0) as u64).saturating_sub(cap as u64)))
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
pub fn definitions(conn: &Connection, path: &str, language: &str) -> Option<Vec<duckeye_core::classes::Definition>> {
    let sql = duckeye_core::classes::definitions_sql(language)?;
    let mut st = conn.prepare(&sql).ok()?;
    let rows = st.query_map([path], |r| Ok(duckeye_core::classes::Definition { name: r.get(0)?, kind: r.get::<_, Option<String>>(1)?.unwrap_or_default(), signature: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
        start_line: r.get::<_, i64>(3)? as u32, end_line: r.get::<_, i64>(4)? as u32, nest: r.get::<_, i64>(5)? as u32 })).ok()?;
    rows.collect::<Result<Vec<_>, _>>().ok()
}

/// A log's events (class views): None for text that is no log, and for a log with no events.
pub fn events(conn: &Connection, path: &str) -> Option<Vec<duckeye_core::classes::Event>> {
    log_summary(conn, path)?;
    let mut st = conn.prepare(&duckeye_core::classes::events_sql()).ok()?;
    let rows = st.query_map([path], |r| Ok(duckeye_core::classes::Event { section: r.get(0)?, severity: r.get(1)?, status: r.get(2)?, message: r.get(3)?, ref_file: r.get(4)?,
        ref_line: r.get::<_, i64>(5)? as u32, error_code: r.get(6)?, test_name: r.get(7)?, log_line_start: r.get::<_, i64>(8)? as u32, log_line_end: r.get::<_, i64>(9)? as u32 })).ok()?;
    let v = rows.collect::<Result<Vec<_>, _>>().ok()?;
    (!v.is_empty()).then_some(v)
}

/// A log's summary (#24): duck_hunt's format, counts and failures. None for text that is no log
/// (prose, code), and for a log duck_hunt cannot read.
pub fn log_summary(conn: &Connection, path: &str) -> Option<duckeye_core::logs::Summary> {
    use duckeye_core::logs::{is_log, Summary, COUNTS_SQL, DETECT_SQL, ISSUES_SQL};
    let format: String = conn.query_row(DETECT_SQL, [path], |r| r.get(0)).ok()?;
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
    let json: Option<String> = match conn.query_row(&sql, [path], |r| r.get(0)) {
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
             FROM duckdb_extensions() WHERE loaded ORDER BY 1",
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
