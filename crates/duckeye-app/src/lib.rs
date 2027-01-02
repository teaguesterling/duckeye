//! duckeye's app commands, without Tauri: the engine, page fetches, and the view document.
//! The Android app (src-tauri) wraps each command for Tauri; cosmic-duckeye calls `dispatch`.
//! Every decision that can be tested on the host lives in duckeye-core.
mod engine;
mod fetch;
mod statements;

use duckeye_core::{
    data::{self, Mode},
    reader::{is_preformatted, open_saved_copy, Output, Reader},
    docsource, fetched, prompt, source, vis, viz,
    share::{classify, Share, Source},
    view::{page, text_fragment, Theme},
};
use std::{collections::HashMap, path::PathBuf, sync::{atomic::{AtomicU64, Ordering}, Arc, Mutex}, time::Instant};

/// The Wikipedia "Python" page saved 2026-11-10 (882,401 B), the page phase 1 tested.
const SELFTEST_PAGE: &[u8] = include_bytes!("../selftest/wiki_large.html");
/// sha256 of the app's own conversion of that page (duckeye's `-t html` SQL), as engine p13 (DuckDB 2.0.1)
/// gives it, x86 and arm64 alike. Engine p9 (DuckDB 2.0.0) gives 451a4f1b…, which differs by two trailing
/// spaces; p4 gave 6612deff…, a stock duckeye install on old webbed and markdown 5511d4e5….
const SELFTEST_SHA256: &str = "947a1332a2df9618849636881f19279433f0249a6147c4827e70652b1ea49090";

/// What was opened last, so a switch of output, style or theme re-renders without a fetch.
#[derive(Clone)]
enum Opened {
    File { path: PathBuf, reader: Reader, base_url: Option<String>, title: String },
    Text { text: String, title: String },
}

/// One per app. Each app makes it at start, with its own cache directory.
pub struct AppState {
    conn: Mutex<Option<duckdb::Connection>>,
    last: Mutex<Option<Opened>>,
    /// The newest share's number. A slower, older share must not replace a newer one.
    generation: AtomicU64,
    /// What duckeye_data holds: (path, reading, size, mtime). A mode, format, style or theme
    /// tap re-renders without reading the file again (review of 809019d).
    loaded: Mutex<Option<(PathBuf, &'static str, bool, u64, std::time::SystemTime)>>,
    /// The CA certificates for httpfs, written to the cache at start (engine p5).
    ca_file: Mutex<Option<String>>,
    /// The CSV encoding the loaded table fell back to (About says so).
    encoding: Mutex<Option<&'static str>>,
    /// A database attached READ_ONLY as duckeye_src (sources, phase A), and the table box's
    /// label for what is on screen ("trips", or "query"): None when the page is not from it.
    db: Mutex<Option<Db>>,
    db_table: Mutex<Option<String>>,
    /// duck_hunt's summary (the log guess: seconds on a large log) per file, with the size and time
    /// it was read at, so a redraw does not guess again (#149 review F7).
    guesses: Mutex<HashMap<PathBuf, (u64, std::time::SystemTime, Option<Arc<duckeye_core::logs::Summary>>)>>,
    /// Where fetched pages, typed-SQL results and the self-test page go; or the app's error for
    /// why it has none, given when a command needs it (as Tauri's app_cache_dir() did).
    cache_dir: Result<PathBuf, String>,
}

impl AppState {
    /// `ca_file`: the CA certificates for httpfs (engine p5). Android has no /etc/ssl, so the
    /// Android app writes them to its cache; None leaves httpfs's default.
    pub fn new(cache_dir: Result<PathBuf, String>, ca_file: Option<String>) -> AppState {
        AppState { conn: Mutex::new(None), last: Mutex::new(None), generation: AtomicU64::new(0), loaded: Mutex::new(None),
            ca_file: Mutex::new(ca_file), encoding: Mutex::new(None), db: Mutex::new(None), db_table: Mutex::new(None), guesses: Mutex::new(HashMap::new()), cache_dir }
    }
    fn cache(&self) -> Result<PathBuf, String> { self.cache_dir.clone() }
}

#[derive(Clone)]
struct Db { path: String, kind: source::DbKind, name: String, tables: Vec<source::Table>,
    /// A document as a database (#63): the document itself, how it was read, and its found tables.
    doc: Option<DocSrc> }

/// A document's own page and its found tables (#63), so a pick runs without listing again.
#[derive(Clone)]
struct DocSrc { opened: Opened, reading: bool, found: Vec<(String, docsource::Found)> }

/// The JSON shape Bridge.kt sends: {"kind":"text","text":..} or {"kind":"file","path":..,"mime":..,"name":..}.
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ShareIn {
    Text { text: String },
    File { path: String, mime: Option<String>, name: Option<String> },
    /// A page the visible browser view loaded and saved (BrowserViewActivity.kt).
    Page { path: String, url: String },
    /// A table expression typed in the address bar (phase 2j). Only the page's address form
    /// sends this; a share from another app never does, so a share cannot run SQL.
    /// `web`: the addresses the user said yes to, for this run (#134).
    Sql { sql: String, #[serde(default)] web: Vec<String> },
    /// A link from another app (duckeye://open?url=…): Bridge.kt passes the url as it came;
    /// share::link_target checks it, and it only ever opens as a page.
    Link { url: String },
    /// Text selected in another app ("duckeye" on ACTION_PROCESS_TEXT): a web address in it opens as
    /// a link, with a link's checks; any other text opens as text.
    Selected { text: String },
    /// Read in white 🦆 on a local HTML file (Teague, 2026-11-12): the same file, read as a page
    /// so reading mode trims it. Only a file in the app's cache: the page sends its own target.
    Read { path: String },
    /// The table box (sources, phase A): a table of the database at `path`, or a query in it.
    /// Only the page's table box sends this, so it is typed SQL too, never shared text.
    Table { path: String, name: String, table: String, #[serde(default)] confirm: bool, #[serde(default)] web: Vec<String> },
}

impl From<ShareIn> for Share {
    fn from(s: ShareIn) -> Share {
        match s {
            // A web address among other words is a link, as in selected text; one typed alone is the reader's own.
            ShareIn::Text { text } => match address_in(&text).filter(|_| text.split_whitespace().count() > 1) {
                Some(url) => Share::Link { url: url.to_string() },
                None => Share::Text { text },
            },
            ShareIn::File { path, mime, name } => Share::File { path, mime, name },
            ShareIn::Page { path, url } => Share::Page { path, url },
            // open_share runs a typed expression itself, before it classifies a share.
            ShareIn::Sql { sql, .. } => Share::Text { text: sql },
            ShareIn::Table { table, .. } => Share::Text { text: table },
            ShareIn::Read { path } => Share::Text { text: path },
            ShareIn::Link { url } => Share::Link { url },
            // Selected text: a web address in it is a link (guarded); otherwise it is text.
            ShareIn::Selected { text } => match address_in(&text) {
                Some(url) => Share::Link { url: url.to_string() },
                None => Share::Text { text },
            },
        }
    }
}

/// The first web address in `text`.
fn address_in(text: &str) -> Option<&str> {
    text.split_whitespace().find(|t| t.to_ascii_lowercase().starts_with("http://") || t.to_ascii_lowercase().starts_with("https://"))
}

/// Whether a share carries the link guard (https only, never this phone itself): a link, selected
/// text, or text with a web address among other words (only an address typed alone is the reader's own).
fn is_link(share: &ShareIn) -> bool {
    match share {
        ShareIn::Link { .. } | ShareIn::Selected { .. } => true,
        ShareIn::Text { text } => address_in(text).is_some() && text.split_whitespace().count() > 1,
        _ => false,
    }
}

/// What ☰'s table box and row 1 show for a database (sources, phase A).
#[derive(serde::Serialize)]
struct SourceView {
    kind: &'static str,
    /// The file's name, for row 1: "⛁ taxi.duckdb › trips".
    name: String,
    path: String,
    /// The address locks until Close (Teague: files and databases).
    locked: bool,
    tables: Vec<TableView>,
    /// A web page's address (#63, minor 10): ☰ shows it while one of its tables is on screen.
    url: Option<String>,
    /// The table box's text for what is on screen: a table's label, or "query".
    table: String,
}

#[derive(serde::Serialize)]
struct TableView { label: String, kind: String, rows: Option<i64> }

#[derive(serde::Serialize)]
pub struct View {
    document: String,
    title: String,
    /// What Share sends: duckeye -t md (or the text, for a text share).
    markdown: String,
    /// What Copy copies: the output on screen, as text (HTML source for HTML outputs).
    shown: String,
    ms: u128,
    /// For "Open with": the page URL, or the local file's path. None for shared text.
    target: Option<String>,
    /// The MIME type of `target` when it is a file.
    mime: Option<String>,
    /// The Contents (duckeye -T), in the view's reading mode.
    toc: Vec<engine::TocEntry>,
    /// Reading mode as applied: None when it does not apply (a file, or text).
    reading: Option<bool>,
    /// The mode as applied ("doc", "data", "vis"), and the modes this file allows.
    mode: &'static str,
    modes: Vec<&'static str>,
    /// The ☰ drawer's About (phase 2e).
    about: About,
    /// 🦆 off: the original as-is, not duckeye's pipeline (Teague, 2026-11-11).
    original: bool,
    /// The database the page is a table of (sources, phase A); None otherwise.
    source: Option<SourceView>,
    /// The class view a code or log file can show ("ast" or "log"); None when only its plain lines can.
    class: Option<&'static str>,
    /// A log's errors, warnings and other events: the counts on the severity chips. None otherwise.
    severities: Option<[usize; 3]>,
    /// A log view's error anchors ("e1"...): the app bar's next-error button steps through them.
    errors: Vec<String>,
}

/// How the page was read, how big it is, and how long it took.
#[derive(serde::Serialize)]
struct About {
    /// The reader in force ("html", "markdown", "text", "csv", "json", "parquet"), what the
    /// type and name chose, and the DuckDB function that read it.
    parsed_as: &'static str,
    detected: &'static str,
    parser: &'static str,
    bytes: u64,
    fetch_ms: u128,
    render_ms: u128,
    /// Rows (or blocks) in the table, the rows the query returns, and the columns.
    rows: Option<u64>,
    matching: Option<u64>,
    columns: Option<u64>,
    /// The table's column names, for the Query builder (phase 2h). A document's are its block fields.
    column_names: Vec<String>,
    /// Their DuckDB types, in the same order (Viz's x / y / colour pickers). Empty for Doc.
    column_types: Vec<String>,
    /// A CSV that was not UTF-8 and was read as this encoding instead.
    encoding: Option<&'static str>,
}

/// One column in the drawer: its sparkline bars, each with the filter it adds.
#[derive(serde::Serialize)]
pub struct ColumnSpark { name: String, ty: String, total: u64, nonnull: u64, distinct: u64, kind: &'static str, bars: Vec<Bar> }
#[derive(serde::Serialize)]
struct Bar { n: u64, label: String, clause: String }

fn reader_name(r: Reader) -> &'static str { r.info().0 }
fn parser_of(r: Reader) -> &'static str { r.info().3 }
/// "Parsed as": "" keeps what the type and name chose.
fn parse_reader(s: &str) -> Result<Option<Reader>, String> {
    if s.is_empty() { return Ok(None); }
    if s == "log" { return Ok(Some(Reader::Lines)); }
    Reader::named(s).map(Some).ok_or_else(|| format!("unknown reader '{s}'"))
}

/// Data mode's formats and, for 👁, its variants (Teague's row 2, 2026-11-11).
#[derive(Clone, Copy, PartialEq)]
enum DataOutput { View, Csv, Json, Yaml, Markdown, Raw }
#[derive(Clone, Copy, PartialEq)]
enum DataVariant { Table, Columns, Cards, Summary, Chart }
fn parse_data_variant(s: &str) -> Result<DataVariant, String> {
    match s {
        "table" => Ok(DataVariant::Table), "columns" => Ok(DataVariant::Columns), "cards" => Ok(DataVariant::Cards),
        "summary" => Ok(DataVariant::Summary), "chart" => Ok(DataVariant::Chart), _ => Err(format!("unknown data variant '{s}'")),
    }
}

fn parse_mode(s: &str) -> Result<Mode, String> {
    match s { "doc" => Ok(Mode::Doc), "code" => Ok(Mode::Code), "log" => Ok(Mode::Log), "data" => Ok(Mode::Data), _ => Err(format!("unknown mode '{s}'")) }
}
fn parse_data_output(s: &str) -> Result<DataOutput, String> {
    match s {
        "view" => Ok(DataOutput::View), "csv" => Ok(DataOutput::Csv), "json" => Ok(DataOutput::Json),
        "yaml" => Ok(DataOutput::Yaml), "markdown" => Ok(DataOutput::Markdown), "raw" => Ok(DataOutput::Raw), _ => Err(format!("unknown data format '{s}'")),
    }
}
fn mode_name(m: Mode) -> &'static str { match m { Mode::Doc => "doc", Mode::Code => "code", Mode::Log => "log", Mode::Data => "data" } }

/// Viz's formats (design 2026-11-12): the chart, its SVG as code, its Vega-Lite spec.
#[derive(Clone, Copy, PartialEq)]
enum VizOutput { View, Svg, VegaLite }
fn parse_viz_output(s: &str) -> Result<VizOutput, String> {
    match s { "view" => Ok(VizOutput::View), "svg" => Ok(VizOutput::Svg), "vegalite" => Ok(VizOutput::VegaLite), _ => Err(format!("unknown viz format '{s}'")) }
}
fn parse_viz_chart(s: &str) -> Result<viz::Chart, String> {
    match s { "auto" | "bar" | "line" | "scatter" | "histogram" | "stats" => Ok(viz::Chart::named(s)), _ => Err(format!("unknown chart '{s}'")) }
}

#[derive(serde::Serialize)]
pub struct SelfTest {
    sha256: String,
    expected: String,
    matches: bool,
    loaded: Vec<String>,
    ms: u128,
}

/// Doc's formats: (the output, shown as code). 👁 is duckeye's HTML rendered; HTML is the same
/// HTML as code; Raw is the file as fetched or shared.
fn parse_output(s: &str) -> Result<(Output, bool), String> {
    match s {
        "view" => Ok((Output::Html, false)),
        "html" => Ok((Output::Html, true)),
        "text" => Ok((Output::Text, false)),
        "markdown" => Ok((Output::Markdown, false)),
        "raw" => Ok((Output::Source, false)),
        "pandoc" => Ok((Output::Pandoc, false)),
        "blocks" => Ok((Output::Blocks, false)),
        _ => Err(format!("unknown output '{s}'")),
    }
}

fn parse_theme(s: &str) -> Result<Theme, String> {
    match s {
        "auto" => Ok(Theme::Auto),
        "light" => Ok(Theme::Light),
        "dark" => Ok(Theme::Dark),
        _ => Err(format!("unknown theme '{s}'")),
    }
}

/// The view's bundled fonts (fonts/, OFL; sources and sha256 in fonts/SOURCES.md). The view's
/// fonts.css loads them from `{ORIGIN}/fonts/<name>`, so each front end serves these bytes at
/// that path: cosmic-duckeye from here, the Android app from its own dist/fonts (a test there
/// checks the two are equal).
pub const FONTS: &[(&str, &[u8])] = &[
    ("ibm-plex-mono-latin-400-normal.woff2", include_bytes!("../fonts/ibm-plex-mono-latin-400-normal.woff2")),
    ("ibm-plex-mono-latin-600-normal.woff2", include_bytes!("../fonts/ibm-plex-mono-latin-600-normal.woff2")),
    ("ibm-plex-sans-latin-400-italic.woff2", include_bytes!("../fonts/ibm-plex-sans-latin-400-italic.woff2")),
    ("ibm-plex-sans-latin-400-normal.woff2", include_bytes!("../fonts/ibm-plex-sans-latin-400-normal.woff2")),
    ("ibm-plex-sans-latin-600-normal.woff2", include_bytes!("../fonts/ibm-plex-sans-latin-600-normal.woff2")),
    ("nunito-latin-400-normal.woff2", include_bytes!("../fonts/nunito-latin-400-normal.woff2")),
    ("nunito-latin-700-normal.woff2", include_bytes!("../fonts/nunito-latin-700-normal.woff2")),
    ("spectral-latin-400-italic.woff2", include_bytes!("../fonts/spectral-latin-400-italic.woff2")),
    ("spectral-latin-400-normal.woff2", include_bytes!("../fonts/spectral-latin-400-normal.woff2")),
    ("spectral-latin-500-normal.woff2", include_bytes!("../fonts/spectral-latin-500-normal.woff2")),
    ("spectral-latin-600-normal.woff2", include_bytes!("../fonts/spectral-latin-600-normal.woff2")),
];

/// One bundled font by file name, or None.
pub fn font(name: &str) -> Option<&'static [u8]> {
    FONTS.iter().find(|(n, _)| *n == name).map(|(_, b)| *b)
}

/// The view's stylesheet: the bundled fonts, the shared base, then one theme's tokens.
/// `origin` is the app's own origin (from the page's location.origin): the view document's
/// <base> points at the shared site, so font URLs must be absolute.
fn css(style: &str, origin: &str) -> Result<String, String> {
    let theme = match style {
        // System (#47): Deep Field's rules, under the phone's colours, which the page sets on the view.
        "deepfield" | "system" => include_str!("../view/deepfield.css"),
        "duck" => include_str!("../view/duck.css"),
        "sepia" => include_str!("../view/sepia.css"),
        "github" => include_str!("../view/github.css"),
        "solarized" => include_str!("../view/solarized.css"),
        "contrast" => include_str!("../view/contrast.css"),
        "mono" => include_str!("../view/mono.css"),
        _ => return Err(format!("unknown style '{style}'")),
    };
    // <scheme>://<host>: http(s) on Android, a custom scheme on the desktop (WebKitGTK cannot
    // serve http as one). The character set is the guard: no quote, bracket or space can leave
    // fonts.css's url(...).
    let safe = origin.split_once("://").is_some_and(|(scheme, host)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic()) && scheme.chars().all(|c| c.is_ascii_alphanumeric() || ".-".contains(c)) && !host.is_empty()
    }) && origin.chars().all(|c| c.is_ascii_alphanumeric() || ".:/-".contains(c));
    if !safe {
        return Err(format!("bad asset origin '{origin}'"));
    }
    let fonts = include_str!("../view/fonts.css").replace("{ORIGIN}", origin);
    Ok(format!("{fonts}\n{}\n{theme}", include_str!("../view/base.css")))
}

fn with_conn<T>(state: &AppState, f: impl FnOnce(&duckdb::Connection) -> Result<T, String>) -> Result<T, String> {
    let mut guard = state.conn.lock().unwrap();
    if guard.is_none() {
        // The cache only: every file DuckDB reads is a copy there. No cache: SQL reads no file.
        let allowed = allowed_folders(state);
        *guard = Some(engine::open(state.ca_file.lock().unwrap().as_deref(), &allowed)?);
    }
    f(guard.as_ref().unwrap())
}

/// duck_hunt's summary of the file, guessed once per content version. None for text that is no log.
fn log_guess(state: &AppState, path: &PathBuf) -> Option<Arc<duckeye_core::logs::Summary>> {
    let meta = std::fs::metadata(path).ok()?;
    let (len, at) = (meta.len(), meta.modified().ok()?);
    if let Some((l, t, s)) = state.guesses.lock().unwrap().get(path) {
        if (*l, *t) == (len, at) { return s.clone(); }
    }
    let s = with_conn(state, |c| Ok(engine::log_summary(c, &path.display().to_string()))).ok()?.map(Arc::new);
    state.guesses.lock().unwrap().insert(path.clone(), (len, at, s.clone()));
    s
}

fn host_of(url: &str) -> String {
    duckeye_core::share::url_host(url)
}

/// What the page asked for.
struct Choice<'a> { output: Output, code: bool, mode: Mode, data_output: DataOutput, data_variant: DataVariant, viz_output: VizOutput, viz_chart: viz::Chart,
    /// Viz's x / y / colour pickers: column names, or "" (x "": the table's own order).
    viz_x: &'a str, viz_y: &'a str, viz_s: &'a str,
    /// Viz V1: how a date x is grouped on a line chart (Auto, value, day, week, month, year).
    viz_by: viz::By,
    /// Rows shown by Table, CSV, JSON, YAML and MD (☰, data::ROW_LIMITS).
    row_limit: usize,
    /// No limit's ⋮ (Teague, 2026-11-12): rows added to the 2,000 at the head; usize::MAX is All.
    more: usize, style: &'a str, origin: &'a str, theme: Theme, reading: bool,
    /// Code › Format and Log › Format: `output` and `code` for a code or log file.
    code_output: (Output, bool), log_output: (Output, bool),
    /// Code › Variant (definitions, full, source, outline) and Log › Variant (sections, errors, timeline, lines).
    code_variant: &'a str, log_variant: &'a str,
    /// The severity chips that are off: "error", "warning", "other", comma-separated.
    log_hide: &'a str,
    /// The reader's query ("" for none) and the reader chosen in ☰ ("Parsed as").
    query: &'a str, parse_as: Option<Reader>, 
    /// "Parsed as" Log (#110): the lined reader, read as a log whatever the file is named.
    as_log: bool, fetch_ms: u128,
    /// 🦆 off: show the original, bypassing mode, variant and format.
    original: bool }

/// A code or log file's family, known before its modes are listed.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Family { Code, Log }

/// A source file's language by its URL's path, else its name; "log" for a .log.
fn language_for(title: &str, base_url: Option<&str>) -> &'static str {
    match base_url {
        Some(u) if u.starts_with("http") => duckeye_core::reader::language_of_url(u),
        _ => duckeye_core::reader::language_of(title),
    }
}

/// The family of the lined and plain-text readers. A name or "Parsed as Log" decides it at no cost;
/// else duck_hunt guesses, under log_guess_ok (#138), and only when `guess` asks. The same guess ran
/// on every such open before the modes, to draw the log view.
fn family_of(state: &AppState, path: &PathBuf, reader: Reader, language: &str, text: &str, as_log: bool, guess: bool) -> Option<Family> {
    if !matches!(reader, Reader::Lines | Reader::Text) { return None; }
    if as_log || language == "log" { return Some(Family::Log); }
    if language.is_empty() && guess && text.lines().all(|l| l.len() <= LOG_GUESS_MAX_LINE)
        && log_guess(state, path).is_some() {
        return Some(Family::Log);
    }
    (reader == Reader::Lines).then_some(Family::Code)
}

/// The modes a file offers: its family's own, plus Data. A data file has Data only.
fn modes_for(opened: &Opened, family: Option<Family>) -> Vec<Mode> {
    match (opened, family) {
        (_, Some(Family::Code)) => vec![Mode::Code, Mode::Data],
        (_, Some(Family::Log)) => vec![Mode::Log, Mode::Data],
        (Opened::File { reader, .. }, _) if reader.is_data() => vec![Mode::Data],
        (Opened::File { reader, .. }, _) if reader.is_document() => vec![Mode::Doc, Mode::Data],
        _ => vec![Mode::Doc],
    }
}

/// Viz: a chart of `table`, the table in force. A chart that does not fit the columns says
/// why, as a note, so another chart or column order can be chosen.
fn viz_view(c: &duckdb::Connection, table: &str, ch: &Choice) -> Result<(String, String), String> {
    // Stats (Teague, 2026-11-12): `duckeye -Z` as a table, from Summary's profiles.
    if ch.viz_chart == viz::Chart::Stats {
        let (n, profiles) = engine::profiles(c, table)?;
        let h = vis::stats_html(n, &profiles);
        return Ok((h.clone(), h));
    }
    let cols = viz::pick(&engine::columns(c, table)?, ch.viz_x, ch.viz_y, ch.viz_s);
    let chart = viz::resolve(ch.viz_chart, &cols);
    let sql = match viz::viz_sql_by(table, &cols, chart, ch.viz_by) {
        Ok(sql) => sql,
        Err(why) => {
            let t = format!("{why}. Choose another chart, or other columns in x, y and colour.");
            return Ok((format!("<p class=\"data-note\">{}</p>", t.replace('&', "&amp;").replace('<', "&lt;")), t));
        }
    };
    let (points, total) = engine::viz_points(c, &sql)?;
    let (x, y) = viz::names_by(&cols, chart, ch.viz_by);
    let note = viz::viz_note(chart, points.len(), total);
    // The unit a grouped date line used, said above the chart: Auto's pick, or the one chosen.
    let unit = if ch.viz_by != viz::By::Value && viz::groups_by(&cols, chart) {
        engine::text(c, &format!("SELECT {}", viz::by_unit_sql(table, &cols, ch.viz_by)))?
    } else { "value".into() };
    let by = if unit.trim() == "value" { String::new() } else { format!(", by {}", unit.trim()) };
    Ok(match ch.viz_output {
        VizOutput::View => {
            let svg = viz::viz_svg(chart, &points, &x, &y, &note);
            let auto = if ch.viz_chart == viz::Chart::Auto {
                format!("<p class=\"data-note\">Auto chose a {} chart{by}.</p>", format!("{chart:?}").to_lowercase())
            } else if !by.is_empty() { format!("<p class=\"data-note\">{}.</p>", by.trim_start_matches(", ").replace("by", "By")) } else { String::new() };
            (auto + &svg, svg)
        }
        VizOutput::Svg => { let svg = viz::viz_svg(chart, &points, &x, &y, &note); (text_fragment(&svg), svg) }
        VizOutput::VegaLite => { let v = viz::viz_vegalite(chart, &points, &x, &y); (text_fragment(&v), v) }
    })
}

/// duck_hunt's format guess costs about a second per 2 KB of one line (#138: 11 s for 8.6 KB, up to
/// three times per open). A guess that nobody asked for skips a file with a longer line; "Parse as
/// Log" asks, and gets it whatever the length.
const LOG_GUESS_MAX_LINE: usize = 2_000;
fn log_guess_ok(text: &str, ch: &Choice) -> bool { ch.as_log || text.lines().all(|l| l.len() <= LOG_GUESS_MAX_LINE) }

/// What a code or log file's class view drew: its name ("ast" or "log"), the HTML (None when the
/// lines or another format show), the error anchors and the chips' counts.
struct Classed { name: &'static str, html: Option<String>, errors: Vec<String>, severities: Option<[usize; 3]> }

/// Class views (design 9): a code tree or a log as blocks, in the View format. Source, Lines of an
/// unread log and every other format keep the lines. None when the file has no class (no grammar for
/// its language, or text duck_hunt does not read as a log).
/// An engine read for a class view: a lock refusal is the Err, any other failure (the engine will
/// not open, no grammar, no rows) stays None.
fn engine_call<T>(state: &AppState, f: impl FnOnce(&duckdb::Connection) -> Result<Option<T>, String>) -> Result<Option<T>, String> {
    with_conn(state, |c| Ok(f(c))).unwrap_or(Ok(None))
}

/// A lock refusal is an Err, not an empty view (#78).
fn class_view(state: &AppState, path: &PathBuf, text: &str, language: &str, family: Family, summary: &str, ch: &Choice) -> Result<Option<Classed>, String> {
    use duckeye_core::classes::{ast_html, error_anchors_shown, log_full_html_shown, log_html_shown, severity_counts, Shown, Variant, CLASS_CSS};
    let p = path.display().to_string();
    let styled = |body: String| Some(format!("<style>{CLASS_CSS}</style>{body}"));
    if family == Family::Code {
        let Some(defs) = engine_call(state, |c| engine::definitions(c, &p, language))? else { return Ok(None) };
        let variant = match ch.code_variant { "full" => Some(Variant::Full), "outline" => Some(Variant::Outline), "source" => None, _ => Some(Variant::Reader) };
        let view = ch.code_output == (Output::Html, false);
        let html = variant.filter(|_| view).and_then(|v| styled(ast_html(text, &defs, v)));
        return Ok(Some(Classed { name: "ast", html, errors: vec![], severities: None }));
    }
    if !log_guess_ok(text, ch) { return Ok(None); }
    if log_guess(state, path).is_none() { return Ok(None); }
    let Some(events) = engine_call(state, |c| engine::events(c, &p))? else { return Ok(None) };
    let off: Vec<&str> = ch.log_hide.split(',').collect();
    let shown = Shown { error: !off.contains(&"error"), warning: !off.contains(&"warning"), other: !off.contains(&"other") };
    let variant = match ch.log_variant { "errors" => Some(Variant::Errors), "timeline" => Some(Variant::Timeline), "lines" => None, _ => Some(Variant::Reader) };
    let body = match variant {
        Some(v) => log_html_shown(&events, v, shown),
        None => { let full = log_full_html_shown(text, &events, shown); duckeye_core::logs::unlink_hidden(summary, &full) + &full }
    };
    let view = ch.log_output == (Output::Html, false);
    // The app bar's "next error" steps through the ids on screen.
    let errors = if view { error_anchors_shown(&events, shown) } else { vec![] };
    Ok(Some(Classed { name: "log", html: if view { styled(body) } else { None }, errors, severities: Some(severity_counts(&events)) }))
}

/// A code or log file as one duck_block of code (Format › Blocks).
fn code_block_json(text: &str, language: &str) -> String {
    serde_json::json!([{ "kind": "block", "element_type": "code", "content": text, "level": null, "encoding": "text",
        "attributes": { "language": language }, "element_order": 0 }]).to_string()
}

/// A markdown file's front matter, made visible (as the CLI's plain view does). duckeye's HTML
/// starts with it in a `<script>`, which a page does not show: that one leading script becomes a
/// `<pre>`. HTML without it comes back unchanged. TOML front matter has the same `+yaml` type.
fn show_front_matter(html: &str) -> String {
    let split = html.strip_prefix("<script type=\"application/vnd.frontmatter+yaml\">").and_then(|rest| rest.split_once("</script>"));
    let Some((text, body)) = split else { return html.to_string() };
    // The writer puts `<\/` for `</` and `<\!--` for `<!--`, so that the text cannot end the script.
    let text = text.trim_matches('\n').replace("<\\/", "</").replace("<\\!--", "<!--").replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    format!("<pre class=\"frontmatter\">{text}</pre>{body}")
}

/// A copy of `path` named for reader `r`, when its name is not already (#99): fetch names a copy after
/// the reader chosen then (`page-1.html`), and a reader picks its input by name (duckdb_markdown takes
/// only .md). The copy sits beside it, in the cache, and goes with the next open's pruning.
fn named_for(path: &PathBuf, r: Reader, allowed: Option<&[String]>) -> Result<PathBuf, String> {
    let ext = duckeye_core::reader::cache_ext(r, &path.display().to_string());
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if name.to_ascii_lowercase().ends_with(&format!(".{ext}")) { return Ok(path.clone()); }
    let copy = path.with_file_name(format!("{name}.{ext}"));
    // #78: the source is read and the copy is written, both under the lock. The copy's folder is
    // checked, not the copy: it does not exist yet.
    let source = check_read(path, allowed)?;
    check_read(copy.parent().unwrap_or(std::path::Path::new(".")), allowed)?;
    std::fs::copy(&source, &copy).map_err(|e| format!("could not read {name} as {ext}: {e}"))?;
    Ok(copy)
}

/// Builds the view of what was opened, in the chosen mode, output, style and theme.
/// The engine's parsers (duck_hunt on a long line) recurse deeply and overflow the 2 MB
/// stack of a spawn_blocking thread (#144 review F1), so the work runs on a thread with room.
fn build(state: &AppState, opened: &Opened, ch: &Choice, t0: Instant) -> Result<View, String> {
    std::thread::scope(|s| {
        std::thread::Builder::new().name("duckeye-build".into()).stack_size(ENGINE_STACK).spawn_scoped(s, || build_on_this_thread(state, opened, ch, t0))
            .map_err(|e| e.to_string())?
            .join().map_err(|_| "the engine stopped while reading this file".to_string())?
    })
}
const ENGINE_STACK: usize = 64 << 20;

fn build_on_this_thread(state: &AppState, opened: &Opened, ch: &Choice, t0: Instant) -> Result<View, String> {
    let detected = match opened { Opened::File { reader, .. } => *reader, Opened::Text { .. } => Reader::Text };
    let reparsed;
    let opened = match (opened, ch.parse_as) {
        (Opened::File { path, reader, base_url, title }, Some(r)) => {
            let path = if r == *reader { path.clone() } else { named_for(path, r, Some(&allowed_folders(state)))? };
            reparsed = Opened::File { path, reader: r, base_url: base_url.clone(), title: title.clone() };
            &reparsed
        }
        _ => opened,
    };
    let in_force = match opened { Opened::File { reader, .. } => *reader, Opened::Text { .. } => Reader::Text };
    // A docx, odt or epub is a zip: refuse one whose parts unpack past MAX_BYTES before panduck
    // reads it (security review, 2026-11-12; a 1 GB bomb took panduck to 2.1 GB, measured).
    if let Opened::File { path, reader, .. } = opened { check_archive_locked(*reader, path, Some(&allowed_folders(state)))?; }
    let bytes = match opened { Opened::File { path, .. } => std::fs::metadata(path).map(|m| m.len()).unwrap_or(0), Opened::Text { text, .. } => text.len() as u64 };
    let about = |rows: Option<u64>, matching: Option<u64>, columns: Option<u64>, column_names: Vec<String>, column_types: Vec<String>| About {
        parsed_as: if ch.as_log { "log" } else { reader_name(in_force) }, detected: reader_name(detected), parser: parser_of(in_force), bytes,
        fetch_ms: ch.fetch_ms, render_ms: t0.elapsed().as_millis().saturating_sub(ch.fetch_ms), rows, matching, columns, column_names, column_types,
        encoding: *state.encoding.lock().unwrap(),
    };
    const BLOCK_COLUMNS: [&str; 7] = ["kind", "element_type", "content", "level", "encoding", "attributes", "element_order"];
    let block_columns = || BLOCK_COLUMNS.iter().map(|c| c.to_string()).collect::<Vec<_>>();
    let query = ch.query.trim();
    // The family comes before the modes. The original view runs no engine, so it guesses nothing.
    let (family, language) = match opened {
        Opened::File { path, reader, base_url, title } if matches!(reader, Reader::Lines | Reader::Text) => {
            let language = if ch.as_log { "log" } else { language_for(title, base_url.as_deref()) };
            let text = String::from_utf8_lossy(&read_locked(state, path)?).into_owned();
            (family_of(state, path, *reader, language, &text, ch.as_log, !ch.original), language)
        }
        _ => (None, ""),
    };
    let modes = modes_for(opened, family);
    // 🦆 off: the original as-is. A web page renders with its own markup (scripts stay off);
    // anything else shows its text.
    if ch.original {
        let css = &css(ch.style, ch.origin)?;
        let (target, mime) = target_of(opened);
        let (document, title, text) = match opened {
            Opened::Text { text, title } => (page(&text_fragment(text), None, css, ch.theme), title.clone(), text.clone()),
            Opened::File { path, reader, title, .. } => {
                let text = if reader.is_binary() {
                    format!("A .{} file is binary ({bytes} bytes): choose duckeye (🦆) to read it.", reader.info().1)
                } else {
                    String::from_utf8_lossy(&read_locked(state, path)?).into_owned()
                };
                // Grey 🦆 is the source text, for every reader, HTML too (Teague, 2026-11-12: "Raw in
                // no duck mode is still showing html"). The rendered page is white 🦆 (Source).
                (page(&text_fragment(&text), None, css, ch.theme), title.clone(), text)
            }
        };
        return Ok(View { document, title, markdown: text.clone(), shown: text, ms: t0.elapsed().as_millis(), target, mime, toc: vec![],
            reading: None, mode: mode_name(modes[0]), modes: modes.iter().map(|m| mode_name(*m)).collect(), about: about(None, None, None, vec![], vec![]), original: true, source: None, class: None, severities: None, errors: vec![] });
    }
    // Data when asked for and offered; any other saved mode means the file's own.
    let mode = if ch.mode == Mode::Data && modes.contains(&Mode::Data) { Mode::Data } else { modes[0] };
    let (output, as_code) = match mode { Mode::Code => ch.code_output, Mode::Log => ch.log_output, _ => (ch.output, ch.code) };
    let (style, origin, theme, reading) = (ch.style, ch.origin, ch.theme, ch.reading);
    // Reading mode is for web pages only (Teague, 2026-11-11): a file stays whole.
    let applies = matches!(opened, Opened::File { base_url: Some(_), reader: Reader::Html, .. });
    let reading_on = applies && reading;
    let mut toc = vec![];
    let css = &css(style, origin)?;
    let read_text = |path: &PathBuf| -> Result<String, String> {
        Ok(String::from_utf8_lossy(&read_locked(state, path)?).into_owned())
    };
    let mode_info = (mode_name(mode), modes.iter().map(|m| mode_name(*m)).collect::<Vec<_>>());
    if mode == Mode::Data {
        let Opened::File { path, reader, base_url, title } = opened else { unreachable!("text has only Doc") };
        let p = path.display().to_string();
        let (fragment, markdown, shown, counts) = with_conn(state, |c| {
            ensure_loaded(state, c, path, *reader, reading_on, ch.as_log)?;
            // A query narrows every view to its result, duckeye_rows (Teague: "Narrow the view").
            let table = engine::apply_query(c, query)?;
            let all = engine::count(c, "duckeye_data")?;
            // The text formats show the first ch.row_limit rows (☰); past that, a note says so.
            let total = engine::count(c, table)?;
            // No limit on a big table (Teague, 2026-11-12): the first and the last rows, with a gap
            // between that ⋮ fills. Every format reads the window, so ⧉, Share and Save hold what is
            // loaded. Summary and Viz read the whole table: they count it, they do not list it.
            let window = if ch.row_limit == data::NO_LIMIT && ch.data_variant != DataVariant::Chart { data::window(total, ch.more) } else { None };
            if let Some((h, t)) = window { c.execute_batch(&data::window_sql(table, h, t, total)).map_err(|e| e.to_string())?; }
            let full = table;
            let table = if window.is_some() { "duckeye_window" } else { table };
            let gap = window.map(|(h, t)| (h as usize, total - h - t));
            let capped = |t: &str| {
                let note = if let Some((h, tl)) = window {
                    format!("<p class=\"data-note\">The first {} and the last {} of {} rows.</p>", data::thousands(h), data::thousands(tl), data::thousands(total))
                } else if total > ch.row_limit as u64 {
                    format!("<p class=\"data-note\">The first {} of {total} rows.</p>", ch.row_limit)
                } else { String::new() };
                note + &text_fragment(t)
            };
            let rows = || -> Result<data::Rows, String> { let mut r = engine::rows(c, table, ch.row_limit)?; r.total = total; r.gap = gap; Ok(r) };
            let typed = engine::columns(c, table)?;
            let pairs = typed.clone();
            let cols: Vec<String> = typed.iter().map(|(n, _)| n.clone()).collect();
            let types: Vec<String> = typed.into_iter().map(|(_, t)| t).collect();
            let csv = engine::text(c, &data::csv_sql(table, &cols, ch.row_limit))?;
            // Share sends markdown: a data file's table, or a document's own markdown.
            let gapped = |md: String| match gap { Some((h, skipped)) => data::markdown_gap(&md, h, skipped, cols.len()), None => md };
            let markdown = if reader.is_data() || matches!(*reader, Reader::Blocks | Reader::Lines | Reader::Text) {
                gapped(engine::text(c, &data::markdown_sql(table, &cols, ch.row_limit))?)
            } else {
                engine::markdown(c, *reader, &p, reading_on)?
            };
            let (fragment, shown) = if ch.data_variant == DataVariant::Chart { viz_view(c, full, ch)? } else { match (ch.data_output, ch.data_variant) {
                (DataOutput::View, DataVariant::Summary) => { let (n, profiles) = engine::profiles(c, full)?; (vis::vis_html(n, &profiles), csv) }
                (DataOutput::View, DataVariant::Table) => (data::table_html(&rows()?), csv),
                (DataOutput::View, DataVariant::Columns) => (data::columns_html(&rows()?), csv),
                (DataOutput::View, DataVariant::Cards) => (data::cards_html(&rows()?), csv),
                (DataOutput::View, DataVariant::Chart) => unreachable!("drawn above"),
                (DataOutput::Csv, _) => (capped(&csv), csv),
                (DataOutput::Json, _) => { let j = engine::text(c, &data::json_sql(table, ch.row_limit))?; (capped(&j), j) }
                (DataOutput::Yaml, _) => {
                    // Beside the opened file: the app's cache, which the app may write.
                    let scratch = path.with_file_name("duckeye-out.yaml");
                    let y = engine::yaml(c, table, &scratch, ch.row_limit)?;
                    (capped(&y), y)
                }
                // MD (Teague, 2026-11-12): an agent-friendly table, led by a caption that says what it is.
                (DataOutput::Markdown, _) => {
                    let shown = match window { Some((h, t)) => h + t, None => total.min(ch.row_limit as u64) };
                    // The whole address or the file's name, and the format read; a database table is
                    // its "file › table" title, and its parquet copy is not "read as" anything (Teague, 2026-11-12).
                    let read_as = if state.db.lock().unwrap().as_ref().is_some_and(|d| d.kind != source::DbKind::Document) { "" } else { reader_name(*reader) };   // minor 7
                    let md = data::markdown_caption(&data::caption_source(title, base_url.as_deref()), read_as, shown, total, &pairs, query)
                        + &gapped(engine::text(c, &data::markdown_sql(table, &cols, ch.row_limit))?) + "\n";
                    (text_fragment(&md), md)
                }
                (DataOutput::Raw, _) if reader.is_binary() => {
                    let n = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                    let t = format!("A parquet file is binary ({n} bytes); choose View, CSV, JSON or YAML to read it.");
                    (text_fragment(&t), t)
                }
                (DataOutput::Raw, _) => { let t = read_text(path)?; (text_fragment(&t), t) }
            } };
            Ok((fragment, markdown, shown, (all, total, cols, types)))
        })?;
        let (target, mime) = target_of(opened);
        let about = about(Some(counts.0), (!query.is_empty()).then_some(counts.1), Some(counts.2.len() as u64), counts.2, counts.3);
        return Ok(View { document: page(&fragment, base_url.as_deref(), css, theme), title: title.clone(), markdown, shown,
            ms: t0.elapsed().as_millis(), target, mime, toc: vec![], reading: applies.then_some(reading_on), mode: mode_info.0, modes: mode_info.1, about, original: false, source: None, class: None, severities: None, errors: vec![] });
    }
    // A query needs a table; plain text has none (review: the chip showed a query that did nothing).
    if !query.is_empty() && matches!(in_force, Reader::Text | Reader::Lines) {
        return Err("plain text has no table: the query does not apply here".into());
    }
    let mut counts = None;
    let mut class_name: Option<&'static str> = None;
    let mut severities = None;
    let mut error_anchors: Vec<String> = vec![];
    let (document, title, markdown, shown) = match opened {
        Opened::Text { text, title } => (page(&text_fragment(text), None, css, theme), title.clone(), text.clone(), text.clone()),
        // A code or log file (the lined and plain readers). View is the class view, or the numbered,
        // ruled lines (Teague, 2026-11-12); MD a fenced block naming the language; Text the source;
        // Blocks one code block.
        Opened::File { path, reader: Reader::Lines | Reader::Text, title, .. } if family.is_some() => {
            let family = family.expect("guarded");
            let text = read_text(path)?;
            let language = if family == Family::Log { "log" } else { language };
            let md = duckeye_core::view::lines_markdown(&text, language);
            // #24: a log shows duck_hunt's counts above its lines, unread by class or not.
            let summary = log_guess_ok(&text, ch).then_some(family).filter(|f| *f == Family::Log)
                .and_then(|_| log_guess(state, path))
                .map(|s| duckeye_core::logs::summary_html(&s)).unwrap_or_default();
            let lines = summary.clone() + &duckeye_core::view::lines_html(&text);
            // #23: ☰ Contents lists the file's classes and functions; a tap goes to the line.
            toc = with_conn(state, |c| Ok(engine::code_toc(c, &path.display().to_string(), language))).unwrap_or_default();
            let classed = class_view(state, path, &text, if family == Family::Log { "log" } else { language }, family, &summary, ch)?;
            class_name = classed.as_ref().map(|c| c.name);
            severities = classed.as_ref().and_then(|c| c.severities);
            error_anchors = classed.as_ref().map(|c| c.errors.clone()).unwrap_or_default();
            let (fragment, shown) = if let Some(f) = classed.and_then(|c| c.html) { (f.clone(), f) } else { match (output, as_code) {
                (Output::Html, false) => (lines.clone(), lines),
                (Output::Html, true) => (text_fragment(&lines), lines),
                (Output::Markdown | Output::RenderedMarkdown, _) => (text_fragment(&md), md.clone()),
                (Output::Blocks, _) => { let b = code_block_json(&text, language); (text_fragment(&b), b) }
                _ => (text_fragment(&text), text.clone()),
            } };
            (page(&fragment, None, css, theme), title.clone(), md, shown)
        }
        Opened::File { path, reader: Reader::Lines | Reader::Text, title, .. } => {
            let text = read_text(path)?;
            (page(&text_fragment(&text), None, css, theme), title.clone(), text.clone(), text)
        }
        Opened::File { path, reader, base_url, title } => {
            let p = path.display().to_string();
            let mut doc_left = 0u64;
            let (body, md, t) = with_conn(state, |c| {
                if *reader == Reader::Blocks {
                    // A typed expression's blocks: Doc renders its rows (all, or the query's).
                    ensure_loaded(state, c, path, *reader, reading_on, ch.as_log)?;
                    let table = engine::apply_query(c, if query.is_empty() { "SELECT * FROM doc" } else { query })?;
                    if !query.is_empty() { counts = Some((engine::count(c, "duckeye_data")?, engine::count(c, table)?)); }
                    let body = engine::text(c, &duckeye_core::reader::doc_query_sql(output).ok_or("no SQL for this format")?)
                        .map_err(|e| format!("Doc shows blocks: keep the block columns, or use Data. {e}"))?;
                    let md = engine::text(c, &duckeye_core::reader::doc_query_sql(Output::Markdown).unwrap_or_default())?;
                    return Ok((body, md, vec![]));
                }
                let body = if output == Output::Source { read_text(path)? }
                    else if !query.is_empty() {
                        ensure_loaded(state, c, path, *reader, reading_on, ch.as_log)?;
                        let table = engine::apply_query(c, query)?;
                        counts = Some((engine::count(c, "duckeye_data")?, engine::count(c, table)?));
                        let sql = duckeye_core::reader::doc_query_sql(output).ok_or("no query for this format")?;
                        engine::text(c, &sql).map_err(|e| format!("Doc shows blocks: keep the block columns, or use Data. {e}"))?
                    }
                    else {
                        // A document shows its first 100,000 blocks (Teague, 2026-11-12); ⋮ adds more.
                        let (b, left) = engine::render_capped(c, *reader, output, &p, reading_on, duckeye_core::reader::DOC_CAP.saturating_add(ch.more))?;
                        doc_left = left;
                        b
                    };
                // Under a query the whole file's Contents would not match the view: the page lists its headings.
                let toc = if query.is_empty() { engine::toc(c, *reader, &p, reading_on)? } else { vec![] };
                // Share and Copy hold what is loaded, as for a table.
                let md = if doc_left > 0 {
                    engine::render_capped(c, *reader, Output::Markdown, &p, reading_on, duckeye_core::reader::DOC_CAP.saturating_add(ch.more))?.0
                        + &format!("\n\n… {} more blocks not loaded …\n", data::thousands(doc_left))
                } else { engine::markdown(c, *reader, &p, reading_on)? };
                Ok((body, md, toc))
            })?;
            toc = t;
            let fragment = if is_preformatted(output) || ch.code { text_fragment(&body) }
                else if *reader == Reader::Markdown { show_front_matter(&body) }
                else { body.clone() };
            let fragment = if doc_left > 0 {
                fragment + &format!("<div class=\"gap\" data-skipped=\"{doc_left}\">⋮ {} more blocks not loaded</div>", data::thousands(doc_left))
            } else { fragment };
            (page(&fragment, base_url.as_deref(), css, theme), title.clone(), md, body)
        }
    };
    let (target, mime) = target_of(opened);
    let names = if in_force.is_document() { block_columns() } else { vec![] };
    let about = about(counts.map(|c| c.0), counts.map(|c| c.1), None, names, vec![]);
    Ok(View { document, title, markdown, shown, ms: t0.elapsed().as_millis(), target, mime, toc, reading: applies.then_some(reading_on),
        mode: mode_info.0, modes: mode_info.1, about, original: false, source: None, class: class_name, severities, errors: error_anchors })
}

/// Loads the file into duckeye_data unless it already holds this file, reader and reading mode
/// (with its size and mtime): a tap does not re-read the file (review of 809019d).
/// The SQL behind a code or log file's Data table: its definitions, or its log events. None keeps the
/// reader's own table (no grammar, not a log, or nothing found).
fn class_table(c: &duckdb::Connection, path: &PathBuf, reader: Reader, as_log: bool) -> Option<String> {
    if !matches!(reader, Reader::Lines | Reader::Text) { return None; }
    let p = path.display().to_string();
    let language = if as_log { "log" } else { duckeye_core::reader::language_of(&p) };
    let sql = if matches!(language, "" | "log") {
        let text = std::fs::read(path).ok()?;
        if !as_log && String::from_utf8_lossy(&text).lines().any(|l| l.len() > LOG_GUESS_MAX_LINE) { return None; }
        engine::log_summary(c, &p)?;
        engine::events(c, &p).ok().flatten().filter(|e| !e.is_empty())?;
        duckeye_core::classes::events_sql()
    } else {
        engine::definitions(c, &p, language).ok().flatten().filter(|d| !d.is_empty())?;
        duckeye_core::classes::definitions_sql(language)?
    };
    Some(format!("CREATE OR REPLACE TEMP TABLE duckeye_data AS {}", sql.replace('?', &data::lit(&p))))
}

fn ensure_loaded(state: &AppState, c: &duckdb::Connection, path: &PathBuf, reader: Reader, reading_on: bool, as_log: bool) -> Result<(), String> {
    // class_table reads the file itself: check it first (#78).
    check_read(path, Some(&allowed_folders(state)))?;
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let key = (path.clone(), if as_log { "log" } else { reader_name(reader) }, reading_on, meta.len(), meta.modified().map_err(|e| e.to_string())?);
    let mut loaded = state.loaded.lock().unwrap();
    if loaded.as_ref() != Some(&key) {
        *loaded = None;
        *state.encoding.lock().unwrap() = match class_table(c, path, reader, as_log) {
            Some(sql) => { c.execute_batch(&format!("{sql}; {}", data::VIEWS_SQL)).map_err(|e| e.to_string())?; None }
            None => engine::load(c, reader, &path.display().to_string(), reading_on)?,
        };
        *loaded = Some(key);
    }
    Ok(())
}

/// A table share (history, Recent) attaches the database copy it points at.
fn attach_table_share(state: &AppState, path: &str, name: &str) -> Result<Db, String> {
    open_saved_copy(path, name)?;   // a copy the cap or the pruning removed says "gone:" (#143 review F1)
    let kind = sniff_locked(path, Some(&allowed_folders(state)))?
        .or_else(|| source::by_name(None, Some(name))).ok_or("this file is not a database")?;
    attach_db(state, path, kind, name)
}

/// Attaches the database at `path` READ_ONLY as duckeye_src (USE'd), unless it already is,
/// and lists its tables. Any other attached database goes first.
fn attach_db(state: &AppState, path: &str, kind: source::DbKind, name: &str) -> Result<Db, String> {
    if let Some(db) = state.db.lock().unwrap().clone() { if db.path == path { return Ok(db); } }
    // A workbook: its sheets, read from the file itself (excel lists none); nothing to attach. They
    // are read BEFORE the open database is let go, so a damaged workbook leaves it as it was
    // (code review of 0c34c2b). A database must detach first: both use the alias duckeye_src.
    if kind == source::DbKind::Workbook {
        let bytes = read_locked(state, std::path::Path::new(path))?;
        let tables: Vec<source::Table> = source::xlsx_sheets(&bytes).map_err(|e| format!("{name}: {e}"))?
            .iter().map(|n| source::Table::sheet(path, n)).collect();
        detach_db(state)?;
        with_conn(state, |c| c.execute_batch(&source::alias_sql(&tables)).map_err(|e| e.to_string()))?;
        let db = Db { path: path.to_string(), kind, name: name.to_string(), tables, doc: None };
        *state.db.lock().unwrap() = Some(db.clone());
        return Ok(db);
    }
    detach_db(state)?;
    let tables = with_conn(state, |c| {
        c.execute_batch(&source::attach_sql(path, kind)).map_err(|e| match kind {
            source::DbKind::Sqlite => format!("{name} did not open as an SQLite database: {e}"),
            source::DbKind::DuckDb => format!("{name} did not open as a DuckDB database: {e}. A file from a newer DuckDB than v2.0.0 does not open."),
            source::DbKind::Workbook | source::DbKind::Document => e.to_string(),
        })?;
        let mut st = c.prepare(&source::list_sql()).map_err(|e| e.to_string())?;
        let rows = st.query_map([], |r| Ok(source::Table::db(&r.get::<_, String>(0)?, &r.get::<_, String>(1)?, &r.get::<_, String>(2)?, r.get(3)?)))
            .map_err(|e| e.to_string())?;
        let tables = rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        // Plain names for its base tables, as TEMP views; the file itself is never USE'd.
        c.execute_batch(&source::alias_sql(&tables)).map_err(|e| e.to_string())?;
        Ok(tables)
    })?;
    let db = Db { path: path.to_string(), kind, name: name.to_string(), tables, doc: None };
    *state.db.lock().unwrap() = Some(db.clone());
    Ok(db)
}

/// Lets the database go: ☰ Close, or anything else opened.
fn detach_db(state: &AppState) -> Result<(), String> {
    *state.db_table.lock().unwrap() = None;
    if let Some(db) = state.db.lock().unwrap().take() {
        // A document attaches nothing and aliases nothing (#63).
        if db.kind != source::DbKind::Document {
            with_conn(state, |c| c.execute_batch(&(source::unalias_sql(&db.tables) + source::DETACH_SQL)).map_err(|e| e.to_string()))?;
        }
    }
    Ok(())
}

/// Opens a database (a shared copy, or one fetched from a link) READ_ONLY at its largest base
/// table; with none, the list of tables itself (never a view). Returns the page and the box's label.
fn open_db(state: &AppState, path: &str, kind: source::DbKind, name: &str, dir: &std::path::Path, gen: u64) -> Result<(Opened, String), String> {
    let db = attach_db(state, path, kind, name)?;
    let start = source::first(&db.tables).map(|i| db.tables[i].label()).unwrap_or_else(source::list_sql);
    let (o, label) = open_db_table(state, &db, &start, false, &[], dir, gen)?;
    Ok((o, if source::first(&db.tables).is_none() { "tables".to_string() } else { label }))
}

/// The table box: a table of `db` or a query in it, run as a typed expression (open_sql:
/// one statement, its result saved as parquet). Returns the page and the box's label.
fn open_db_table(state: &AppState, db: &Db, text: &str, confirmed: bool, web: &[String], dir: &std::path::Path, gen: u64) -> Result<(Opened, String), String> {
    let (select, label) = match source::pick(text, &db.tables) {
        // A view is the file's own SQL: it runs only once the reader confirms (security review).
        // So does a table with a generated column: its expression runs on every read (CISO ruling 1).
        source::Pick::Table(i) if db.tables[i].kind == "view" && !confirmed =>
            return Err(format!("confirm-view: {} is a view: it runs SQL stored in the file, which can read the other files duckeye has opened.", db.tables[i].label())),
        source::Pick::Table(i) if db.tables[i].kind == "generated" && !confirmed =>
            return Err(format!("confirm-view: {} has a generated column: reading it runs SQL stored in the file, which can read the other files duckeye has opened.", db.tables[i].label())),
        source::Pick::Table(i) => (db.tables[i].select(), db.tables[i].label()),
        source::Pick::Query => (text.trim().to_string(), "query".to_string()),
        source::Pick::Unknown => return Err(format!("No table named \"{}\" in {}. Pick one from the list, or type a query (FROM …, SELECT …).", text.trim(), db.name)),
    };
    // Only the user's own query may ask for the web (#134); a table of the list is not typed.
    let run = if label == "query" { open_typed(state, &select, web, dir, gen, &fetch::check_typed, &fetch::fetch_typed) } else { open_sql(state, &select, dir, gen) };
    let opened = match run? {
        Opened::File { path, reader, base_url, .. } => Opened::File { path, reader, base_url, title: format!("{} › {label}", db.name) },
        o => o,
    };
    Ok((opened, label))
}

/// A document as a database (#63): its table list, from one pass over its blocks; no table is
/// parsed. None for a page that is not a document (data, code, text, a database's table).
fn doc_source(state: &AppState, opened: &Opened, reading: bool) -> Result<Option<Db>, String> {
    let Opened::File { path, reader, base_url, title } = opened else { return Ok(None) };
    let Some(list) = docsource::list_sql(*reader, reading) else { return Ok(None) };
    let p = path.display().to_string();
    let found: Vec<docsource::Found> = with_conn(state, |c| {
        let mut st = c.prepare(&list).map_err(|e| e.to_string())?;
        let rp = data::reader_path(*reader, &p);
        let rows = st.query_map([rp.as_ref()], |r| Ok(docsource::Found { order: r.get(0)?, kind: r.get(1)?, heading: r.get(2)?, headers: r.get(3)?, heading_id: r.get(4)? }))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    })?;
    let names = docsource::name_tables(&found);
    let web = matches!(base_url, Some(u) if u.starts_with("http"));
    // The spec's order: document, the built-ins, tables, each found table, then links and the rest.
    let mut tables = vec![];
    for n in docsource::ALWAYS {
        tables.push(source::Table::doc(n, "builtin"));
        if *n == "tables" { for (name, f) in names.iter().zip(&found) { tables.push(source::Table::doc(name, &f.kind)); } }
    }
    if web && *reader == Reader::Html { tables.push(source::Table::doc("structured", "builtin")); }
    Ok(Some(Db { path: p, kind: source::DbKind::Document, name: title.clone(), tables,
        doc: Some(DocSrc { opened: opened.clone(), reading, found: names.into_iter().zip(found).collect() }) }))
}

/// A table of a document (#63), run when picked: the document itself, a built-in table, links and
/// the like, or a found table written to the cache and read with the data readers (the mock
/// duck_block_table_read and duck_block_embedded_to_table replace). A failure is the open's error;
/// the document stays the source.
fn open_doc_table(state: &AppState, db: &Db, text: &str, reading_now: bool, dir: &std::path::Path, gen: u64) -> Result<(Opened, String), String> {
    let doc = db.doc.as_ref().ok_or("not a document")?;
    let Opened::File { path, reader, base_url, title } = &doc.opened else { return Err("not a document".into()) };
    // Reading mode as it is now, not as it was at open (final review, minor 9).
    let doc = &DocSrc { reading: matches!(&doc.opened, Opened::File { base_url: Some(_), reader: Reader::Html, .. }) && reading_now, ..doc.clone() };
    let name = text.trim();
    let Some(t) = db.tables.iter().find(|t| t.label().eq_ignore_ascii_case(name)) else {
        return Err(format!("No table named \"{name}\" in {}. Pick one from the list.", db.name));
    };
    let name = t.label();
    if name == "document" { return Ok((doc.opened.clone(), name)); }
    let p = path.display().to_string();
    let titled = |o: Opened| match o { Opened::File { path, reader, base_url, .. } => Opened::File { path, reader, base_url, title: format!("{title} › {name}") }, o => o };
    if let Some(sql) = docsource::builtin_sql(&name, *reader, doc.reading, &p).filter(|_| !(name == "metadata" && *reader == Reader::Html)) {
        return Ok((titled(open_sql(state, &sql, dir, gen)?), name));
    }
    let sql = match name.as_str() {
        "tables" => docsource::tables_sql(*reader, doc.reading, &p, &doc.found.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>()).ok_or("no tables")?,
        // A web page's links, images, page info and JSON-LD come from the page (Extract's own SQL).
        // Any other document's links and images, from its rendered HTML in the cache.
        "links" | "images" | "structured" | "metadata" => {
            let html = if *reader == Reader::Html { p.clone() } else {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                let out = dir.join(format!("doc-{gen}.html"));
                let body = with_conn(state, |c| engine::render(c, *reader, Output::Html, &p, doc.reading))?;
                std::fs::write(&out, body).map_err(|e| e.to_string())?;
                out.display().to_string()
            };
            data::extract_sql(if name == "metadata" { "meta" } else { &name }, &html)
        }
        _ => {
            let (_, f) = doc.found.iter().find(|(n, _)| *n == name).ok_or("not a table of this document")?;
            let content: String = with_conn(state, |c| c.query_row(&docsource::block_content_sql(*reader, doc.reading).ok_or("no blocks")?,
                duckdb::params![data::reader_path(*reader, &p).as_ref(), f.order], |r| r.get(0)).map_err(|e| e.to_string()))?;
            let (text, ext) = match f.kind.as_str() {
                "table" => (docsource::table_csv(&content)?, "csv"),
                k @ ("csv" | "tsv") => { docsource::check_csv(&content, if k == "tsv" { '\t' } else { ',' }).map_err(|e| format!("{name}: {e}"))?; (content, k) }
                k => (content, docsource::embedded_ext(k).ok_or("not a data block")?),
            };
            let dir = dir.join("doctables");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let file = dir.join(format!("{gen}-{}.{ext}", f.order));
            std::fs::write(&file, text).map_err(|e| e.to_string())?;
            // Its rows are saved as parquet by open_sql; the file in between goes (minor 8).
            let o = open_sql(state, &docsource::found_read_sql(ext, &file.display().to_string()), dir.parent().unwrap_or(&dir), gen);
            let _ = std::fs::remove_file(&file);
            return Ok((titled(o?), name));
        }
    };
    let _ = base_url;
    Ok((titled(open_sql(state, &sql, dir, gen)?), name))
}

/// The View's source: the database, when the page on screen is one of its tables.
fn source_view(state: &AppState) -> Option<SourceView> {
    let table = state.db_table.lock().unwrap().clone()?;
    let db = state.db.lock().unwrap().clone()?;
    // A web page's address stays editable; a file's locks (#63, as the sources design says).
    let web = db.doc.as_ref().is_some_and(|d| matches!(&d.opened, Opened::File { base_url: Some(u), .. } if u.starts_with("http")));
    Some(SourceView { kind: match db.kind { source::DbKind::DuckDb => "duckdb", source::DbKind::Sqlite => "sqlite", source::DbKind::Workbook => "xlsx", source::DbKind::Document => "document" }, name: db.name.clone(),
        path: db.path.clone(), locked: !web, table,
        url: db.doc.as_ref().and_then(|d| match &d.opened { Opened::File { base_url: Some(u), .. } if u.starts_with("http") => Some(u.clone()), _ => None }),
        tables: db.tables.iter().map(|t| TableView { label: t.label(), kind: t.kind.clone(), rows: t.rows }).collect() })
}

/// A table expression typed in the address bar (phase 2j): run once, its result saved as
/// parquet in the cache; rows shaped like duck_blocks open as a document (Reader::Blocks).
fn open_sql(state: &AppState, text: &str, dir: &std::path::Path, gen: u64) -> Result<Opened, String> {
    let source = data::sql_source(text)?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // Earlier results stay until this one is on screen (open_share): a failed expression must
    // not delete the file the page on screen still reads (review of acd71fb..86fb74d, #3).
    // `gen` restarts with the app, and a history entry may still point at an earlier file (#116).
    let path = fetched::unique_path(dir, &gen.to_string(), "parquet");
    let reader = with_conn(state, |c| {
        let copy = data::copy_parquet_sql(&source, &path.display().to_string());
        statements::one(&copy)?;   // the batch would run a second statement too (review A #1)
        c.execute_batch(&copy).map_err(|e| e.to_string())?;
        let cols: Vec<String> = c.prepare(&format!("SELECT column_name FROM (DESCRIBE SELECT * FROM read_parquet({}))",
                format!("'{}'", data::glob_literal(&path.display().to_string()).replace('\'', "''"))))
            .and_then(|mut st| st.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>())
            .map_err(|e| e.to_string())?;
        Ok(if data::is_block_shaped(&cols.iter().map(|c| c.as_str()).collect::<Vec<_>>()) { Reader::Blocks } else { Reader::Parquet })
    })?;
    let title: String = text.trim().chars().take(60).collect();
    Ok(Opened::File { path, reader, base_url: None, title })
}

/// A query the user typed (#134). `yes`: the addresses the user said yes to, for this run only.
/// The engine stays locked (DuckDB follows a redirect out of an allowed https prefix, measured):
/// when it refuses an address the user typed, the app fetches that address itself, through the
/// guard, and the query reads the copy. SQL stored in a file names its address in no typed
/// literal, so it stays refused.
fn open_typed(state: &AppState, text: &str, yes: &[String], dir: &std::path::Path, gen: u64,
    check: &dyn Fn(&str) -> Result<(), String>, get: &dyn Fn(&str, &std::path::Path, &str) -> Result<PathBuf, String>) -> Result<Opened, String> {
    // Only the literals the query reads: they alone are checked, listed, fetched and replaced.
    let mut typed = data::https_literals(text);
    typed.retain(|(at, _)| data::is_read_path(text, at));
    let (mut sql, mut copies) = (text.to_string(), Vec::<(String, PathBuf)>::new());
    let result = loop {
        let refusal = match open_sql(state, &sql, dir, gen) { Err(e) => e, ok => break ok };
        // The address DuckDB refused, if the user typed it.
        let Some((_, url)) = typed.iter().find(|(_, u)| refusal.contains(&format!("Cannot access file \"{u}\""))) else { break Err(refusal) };
        let mut urls: Vec<&String> = typed.iter().map(|(_, u)| u).collect();
        urls.sort();
        urls.dedup();
        if !yes.contains(url) {
            if let Err(e) = urls.iter().try_for_each(|u| check(u)) { break Err(e); }
            let mut hosts: Vec<String> = urls.iter().map(|u| host_of(u)).collect();
            hosts.dedup();
            break Err(format!("confirm-web: {}", serde_json::json!({ "hosts": hosts, "urls": urls, "refusal": refusal })));
        }
        // Already read from its copy: this refusal is from SQL that is not the typed literal.
        if copies.iter().any(|(c, _)| c == url) { break Err(refusal); }
        let copy = match get(url, dir, &format!("web-{gen}-{}", copies.len())) { Ok(p) => p, Err(e) => break Err(e) };
        copies.push((url.clone(), copy));
        // From the typed text each time: the copy's path in place of each literal fetched so far.
        sql = text.to_string();
        for (at, u) in typed.iter().rev() {
            if let Some((_, p)) = copies.iter().find(|(c, _)| c == u) {
                sql.replace_range(at.clone(), &format!("'{}'", p.display().to_string().replace('\'', "''")));
            }
        }
    };
    for (_, p) in &copies { let _ = std::fs::remove_file(p); }
    // The title is what was typed, not the copy's path.
    result.map(|o| match o { Opened::File { path, reader, base_url, .. } => Opened::File { path, reader, base_url, title: text.trim().chars().take(60).collect() }, o => o })
}

/// For "Open with": the page URL, or the file's path and MIME type.
fn target_of(opened: &Opened) -> (Option<String>, Option<String>) {
    match opened {
        Opened::Text { .. } => (None, None),
        // A file read as a page (Read in white 🦆) is still a file to other apps: never hand
        // Android a file:// URI (FileUriExposedException), and the page's address checks see a path.
        Opened::File { base_url: Some(url), .. } if !url.starts_with("file://") => (Some(url.clone()), None),
        Opened::File { path, reader, .. } => (
            Some(path.display().to_string()),
            Some(reader.info().2.to_string()),
        ),
    }
}

/// Opens a share: fetch a URL, or read a file Bridge.kt copied to the cache, then render it.
#[allow(clippy::too_many_arguments)]
pub fn open_share(state: &AppState, share: ShareIn, output: String, mode: String, data_output: String, data_variant: String, viz_output: String, viz_chart: String, viz_x: String, viz_y: String, viz_s: String, viz_by: String, row_limit: usize, more: usize, style: String, theme: String, reading: bool, code_format: String, log_format: String, code_variant: String, log_variant: String, log_hide: String, asset_origin: String, query: String, parse_as: String, original: bool, local_network: bool, held: Vec<String>) -> Result<View, String> {
    let t0 = Instant::now();
    let ch = Choice { output: parse_output(&output)?.0, code: parse_output(&output)?.1, mode: parse_mode(&mode)?,
        data_output: parse_data_output(&data_output)?, data_variant: parse_data_variant(&data_variant)?, viz_output: parse_viz_output(&viz_output)?, viz_chart: parse_viz_chart(&viz_chart)?,
        viz_x: &viz_x, viz_y: &viz_y, viz_s: &viz_s, viz_by: viz::By::named(&viz_by), row_limit: data::row_limit(row_limit)?, more, style: &style, origin: &asset_origin, theme: parse_theme(&theme)?, reading, code_output: parse_output(&code_format)?, log_output: parse_output(&log_format)?, code_variant: &code_variant, log_variant: &log_variant, log_hide: &log_hide, query: &query, parse_as: parse_reader(&parse_as)?, as_log: parse_as == "log", fetch_ms: 0, original };
    let cache = state.cache()?;
    let gen = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let mut ch = ch;
    let st = state;
    let mut db_label = None;
    // A link or selected text: https only (Teague, 2026-11-12). Any host, the local network
    // included, once Android's permission is held (`local_network`, #78; Teague 2026-11-23).
    let from_link = is_link(&share);
    // An address typed alone keeps http and the local network, but not this phone itself (#160).
    let alone = matches!(&share, ShareIn::Text { text } if address_in(text).is_some() && text.split_whitespace().count() == 1);
    let current_doc = st.db.lock().unwrap().clone().filter(|d| d.kind == source::DbKind::Document);
    let opened = if let (ShareIn::Table { path, table, .. }, Some(db)) = (&share, current_doc.filter(|d| matches!(&share, ShareIn::Table { path, .. } if *path == d.path))) {
        let _ = path;
        let (o, label) = open_doc_table(&st, &db, table, ch.reading, &cache.join("sql"), gen)?;
        db_label = Some(label);
        o
    } else if let Some((db, table)) = match &share {
        // #63: a document's table that is not the current source (Recent, after a restart): the
        // document is read again from its saved copy, listed, and then the table picked.
        ShareIn::Table { path, name, table, .. } if source::by_name(None, Some(name)).is_none()
            && sniff_locked(path, Some(&allowed_folders(&st))).map_or(true, |k| k.is_none()) => {
            // A web page's saved copy is gone after a restart, and its name has no suffix: open the
            // page again (final review, finding 6).
            // By the copy's own name, not the page's host (Teague, 2026-11-18: www.wikipedia.org was Org).
            let gone = "Open this page again to pick its tables: its saved copy is gone.";
            if !std::path::Path::new(path).exists() { return Err(gone.into()); }
            let reader = duckeye_core::reader::reader_for_saved_copy(path, name).ok_or(gone)?;
            let doc = Opened::File { path: PathBuf::from(path), reader, base_url: None, title: name.clone() };
            Some((doc_source(&st, &doc, false)?.ok_or("this file is not a document or a database")?, table.clone()))
        }
        _ => None,
    } {
        // The table opens first; only then is the old source let go (finding 6): a failed pick
        // leaves the page on screen and its source as they were.
        let (o, label) = open_doc_table(&st, &db, &table, ch.reading, &cache.join("sql"), gen)?;
        detach_db(&st)?;
        *st.db.lock().unwrap() = Some(db);
        db_label = Some(label);
        o
    } else if let ShareIn::Table { path, name, table, confirm, web } = &share {
        let db = attach_table_share(&st, path, name)?;
        let (o, label) = open_db_table(&st, &db, table, *confirm, web, &cache.join("sql"), gen)?;
        db_label = Some(label);
        o
    } else if let ShareIn::Read { path } = &share {
        detach_db(&st)?;
        // Only a copy the app made: a path in its cache, resolved, so ../ cannot leave it.
        let real = std::fs::canonicalize(path).map_err(|e| format!("{path}: {e}"))?;
        let root = std::fs::canonicalize(&cache).map_err(|e| e.to_string())?;
        if !real.starts_with(&root) { return Err("Read takes only a file duckeye opened".into()); }
        let title = real.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        // A file:// base makes it a page everywhere reading mode is decided (base_url.is_some()).
        Opened::File { base_url: Some(format!("file://{}", real.display())), path: real, reader: Reader::Html, title }
    } else if let ShareIn::Sql { sql, web } = &share {
        detach_db(&st)?;   // the address's expression stands alone
        open_typed(&st, sql, web, &cache.join("sql"), gen, &fetch::check_typed, &fetch::fetch_typed)?
    } else { match classify(share.into())? {
        Source::Database { path, kind, name } => {
            let name = name.unwrap_or_else(|| path.rsplit('/').next().unwrap_or(&path).to_string());
            let (o, label) = open_db(&st, &path, kind, &name, &cache.join("sql"), gen)?;
            db_label = Some(label);
            o
        }
        other => { detach_db(&st)?; match other {
        Source::Url(url) => match fetch::fetch_as(&url, &cache.join("fetched"), gen, from_link, alone, local_network)? {
            (path, fetch::Fetched::Page(reader), final_url) => Opened::File { path, reader, title: host_of(&final_url), base_url: Some(final_url) },
            // A link to a database opens as a shared copy does (2026-12-04). Its name is the host and the URL's
            // file name, with the database's suffix: a table pick finds the kind by that name.
            (path, fetch::Fetched::Database(kind), final_url) => {
                let name = source::link_name(&host_of(&final_url), duckeye_core::reader::url_path(&final_url), kind);
                let (o, label) = open_db(&st, &path.to_string_lossy(), kind, &name, &cache.join("sql"), gen)?;
                db_label = Some(label);
                o
            }
        },
        Source::File { path, reader, name } => {
            let title = name.unwrap_or_else(|| path.rsplit('/').next().unwrap_or(&path).to_string());
            open_saved_copy(&path, &title)?;
            Opened::File { path: PathBuf::from(path), reader, base_url: None, title }
        }
        Source::PlainText(text) => Opened::Text { text, title: "Text".into() },
        Source::Page { path, url } => {
            open_saved_copy(&path, &host_of(&url))?;
            Opened::File { path: PathBuf::from(path), reader: Reader::Html, title: host_of(&url), base_url: Some(url) }
        }
        Source::Database { .. } => unreachable!("handled above"),
    } } } };
    ch.fetch_ms = t0.elapsed().as_millis();
    let mut view = build(&state, &opened, &ch, t0)?;
    if state.generation.load(Ordering::SeqCst) != gen {
        return Err("superseded by a newer share".into());
    }
    // #63: a document opened as itself is a source of tables; a pick keeps the source.
    if db_label.is_none() {
        let reading_on = matches!(&opened, Opened::File { base_url: Some(_), reader: Reader::Html, .. }) && ch.reading;
        // A listing error leaves the document as it opens on main, without a source (final
        // review, finding 4): it must never stop the document itself.
        match doc_source(&state, &opened, reading_on) {
            // A newer share that started while this one listed keeps its own source (minor 12).
            Ok(Some(_)) if state.generation.load(Ordering::SeqCst) != gen => return Err("superseded by a newer share".into()),
            Ok(Some(db)) => { *state.db.lock().unwrap() = Some(db); db_label = Some("document".to_string()); }
            Ok(None) => {}
            Err(e) => eprintln!("duckeye: no table list for this document: {e}"),
        }
    }
    *state.db_table.lock().unwrap() = db_label;
    view.source = source_view(&state);
    if let Opened::File { path, .. } = &opened {
        // The document a source stands on stays too (final review, finding 1): a web page's
        // first table pick deleted its fetched page, and every later pick read nothing.
        let doc_path = state.db.lock().unwrap().as_ref().and_then(|d| d.doc.as_ref())
            .and_then(|s| match &s.opened { Opened::File { path, .. } => Some(path.clone()), _ => None });
        let keep: Vec<&std::path::Path> = std::iter::once(path.as_path()).chain(doc_path.as_deref()).collect();
        // The attached database, and what history and Recent point at, stay too (#112 F2, #113).
        let attached: Vec<String> = state.db.lock().unwrap().as_ref().map(|d| d.path.clone()).into_iter().collect();
        let mut held = held;
        held.extend(attached.iter().cloned());
        fetched::remove_other_fetches(&cache.join("fetched"), &keep, &held);
        fetched::remove_other_fetches(&cache.join("sql"), &keep, &held);
        // What history and Recent hold is capped in total, oldest first (#114): an entry whose copy
        // went opens as a cleared cache does. The screen and the attached database stay.
        fetched::cap_total(&cache.join("fetched"), &keep, &attached, fetched::MAX_TOTAL_BYTES);
        fetched::cap_total(&cache.join("sql"), &keep, &attached, fetched::MAX_TOTAL_BYTES);
    }
    *state.last.lock().unwrap() = Some(opened);
    Ok(view)
}

/// The gallery's Download (#93 review F1): an image fetched through the guarded fetch, as base64
/// for the bridge's Share sheet. `link`: the guard kind of the page the image came from.
#[derive(serde::Serialize)]
pub struct Image { mime: String, base64: String }
pub fn fetch_image(_state: &AppState, url: String, link: bool, local_network: bool) -> Result<Image, String> {
    use base64::Engine;
    let (bytes, mime) = fetch::fetch_image(&url, link, local_network)?;
    Ok(Image { mime, base64: base64::engine::general_purpose::STANDARD.encode(bytes) })
}

/// "Parsed as" DuckDB or SQLite (#110): what the page shares to open the file on screen as that
/// database, through the database's own path. A file that is not one is refused (#106).
#[derive(serde::Serialize)]
pub struct AsDatabase { path: String, mime: &'static str, name: String }
pub fn as_database(state: &AppState, parse_as: String) -> Result<AsDatabase, String> {
    let Some(Opened::File { path, title, .. }) = state.last.lock().unwrap().clone() else { return Err("no file is open".into()) };
    let path = path.display().to_string();
    let (mime, name) = source::parse_as_database(&parse_as, &path, &title).ok_or("not a database format")??;
    Ok(AsDatabase { path, mime, name })
}

/// ☰ Close on a database: back to the app's own database, and the file is let go.
pub fn close_source(state: &AppState) -> Result<(), String> {
    detach_db(state)
}

/// Re-renders the last share in another output, style or theme. No new fetch.
#[allow(clippy::too_many_arguments)]
pub fn render(state: &AppState, output: String, mode: String, data_output: String, data_variant: String, viz_output: String, viz_chart: String, viz_x: String, viz_y: String, viz_s: String, viz_by: String, row_limit: usize, more: usize, style: String, theme: String, reading: bool, code_format: String, log_format: String, code_variant: String, log_variant: String, log_hide: String, asset_origin: String, query: String, parse_as: String, original: bool) -> Result<View, String> {
    let t0 = Instant::now();
    let opened = state.last.lock().unwrap().clone().ok_or("nothing is open")?;
    let ch = Choice { output: parse_output(&output)?.0, code: parse_output(&output)?.1, mode: parse_mode(&mode)?,
        data_output: parse_data_output(&data_output)?, data_variant: parse_data_variant(&data_variant)?, viz_output: parse_viz_output(&viz_output)?, viz_chart: parse_viz_chart(&viz_chart)?,
        viz_x: &viz_x, viz_y: &viz_y, viz_s: &viz_s, viz_by: viz::By::named(&viz_by), row_limit: data::row_limit(row_limit)?, more, style: &style, origin: &asset_origin, theme: parse_theme(&theme)?, reading, code_output: parse_output(&code_format)?, log_output: parse_output(&log_format)?, code_variant: &code_variant, log_variant: &log_variant, log_hide: &log_hide, query: &query, parse_as: parse_reader(&parse_as)?, as_log: parse_as == "log", fetch_ms: 0, original };
    let mut view = build(&state, &opened, &ch, t0)?;
    view.source = source_view(&state);
    Ok(view)
}

/// ⋯ › Ask an AI (feature sprint, 2026-11-12): a prompt that explains the open table, all of
/// it (not the query in force: the AI's query replaces that), with a short sample.
pub fn ai_prompt(state: &AppState, goal: String, parse_as: String, reading: bool) -> Result<String, String> {
    let opened = state.last.lock().unwrap().clone().ok_or("nothing is open")?;
    let Opened::File { path, reader, base_url, title } = &opened else { return Err("plain text has no table to ask about".into()) };
    let from_db = state.db.lock().unwrap().as_ref().is_some_and(|d| d.kind != source::DbKind::Document);   // minor 7
    let reader = parse_reader(&parse_as)?.unwrap_or(*reader);
    let reading_on = base_url.is_some() && reader == Reader::Html && reading;
    with_conn(&state, |c| {
        ensure_loaded(&state, c, path, reader, reading_on, parse_as == "log")?;
        let table = "duckeye_data";
        let typed = engine::columns(c, table)?;
        let total = engine::count(c, table)?;
        let cols: Vec<String> = typed.iter().map(|(n, _)| n.clone()).collect();
        let caption = data::markdown_caption(&data::caption_source(title, base_url.as_deref()), if from_db { "" } else { reader_name(reader) },
            // The whole table's size ("120 rows"); the sample's count follows it (Teague, 2026-11-13).
            total, total, &typed, "");
        let sample = engine::text(c, &prompt::sample_sql(table, &cols, prompt::SAMPLE_ROWS, prompt::SAMPLE_WIDTH))?;
        let document = data::is_block_shaped(&cols.iter().map(|s| s.as_str()).collect::<Vec<_>>());
        // Data › Summary's profile, one line per column (Teague, 2026-11-13). A failure leaves it out.
        let profile = engine::profiles(c, table).map(|(_, p)| prompt::profile_lines(&p)).unwrap_or_default();
        Ok(prompt::ai_prompt(&caption, &sample, document, &goal, &profile, total.min(prompt::SAMPLE_ROWS as u64) as usize))
    })
}

/// The ☰ drawer's columns in Data mode: one sparkline per column of what is loaded, over
/// the filtered rows. Each bar carries the filter clause a tap adds.
pub fn columns(state: &AppState, query: String, parse_as: String, reading: bool) -> Result<Vec<ColumnSpark>, String> {
    // Load what is open now (review: a superseded open could leave another file in duckeye_data).
    let opened = state.last.lock().unwrap().clone().ok_or("nothing is open")?;
    let Opened::File { path, reader, base_url, .. } = &opened else { return Err("plain text has no columns".into()) };
    let reader = parse_reader(&parse_as)?.unwrap_or(*reader);
    let reading_on = base_url.is_some() && reader == Reader::Html && reading;
    with_conn(state, |c| {
        ensure_loaded(state, c, path, reader, reading_on, parse_as == "log")?;
        let table = engine::apply_query(c, &query)?;
        let (_, profiles) = engine::profiles(c, table)?;
        profiles.into_iter().map(|p| {
            let kind = vis::Kind::of(&p.ty);
            let bars = match &p.chart {
                // #109: a date or time column's labels and clauses are in its own type.
                vis::Chart::Bins(bins) if kind == vis::Kind::Temporal => {
                    let sql = vis::temporal_bins_sql(&p.name, &p.ty, p.lo.unwrap_or(0.0), p.hi.unwrap_or(0.0));
                    let mut st = c.prepare(&sql).map_err(|e| e.to_string())?;
                    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(|e| e.to_string())?;
                    let texts = rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
                    bins.iter().zip(texts).map(|(n, (label, clause))| Bar { n: *n, label, clause }).collect()
                }
                vis::Chart::Bins(bins) => {
                    let (lo, hi) = (p.lo.unwrap_or(0.0), p.hi.unwrap_or(0.0));
                    let w = (hi - lo) / vis::BINS as f64;
                    bins.iter().enumerate().map(|(k, n)| Bar { n: *n,
                        label: if hi == lo { format!("{lo}") } else { format!("{:.4} – {:.4}", lo + w * k as f64, lo + w * (k + 1) as f64) },
                        clause: vis::bin_clause(&p.name, kind, p.chart_kind, lo, hi, k) }).collect()
                }
                vis::Chart::Top(top) => top.iter().map(|(v, n)| Bar { n: *n, label: v.clone(), clause: vis::top_clause(&p.name, &p.ty, v) }).collect(),
                vis::Chart::Nothing => vec![],
            };
            let kind = match p.chart_kind { vis::ChartKind::Histogram => "histogram", vis::ChartKind::Lengths => "lengths", vis::ChartKind::Top => "top", vis::ChartKind::Nothing => "none" };
            Ok(ColumnSpark { name: p.name, ty: p.ty, total: p.total, nonnull: p.nonnull, distinct: p.distinct, kind, bars })
        }).collect::<Result<Vec<_>, String>>()
    })
}

/// One SQL suggestion: `text` replaces the query from character `start` up to the cursor.
#[derive(serde::Serialize)]
pub struct Completion { text: String, start: i64, kind: String }

/// 🦆 off, edited (phase 2i): the text becomes a working copy beside the original
/// (`<file>.duckeye-edit`), and what is open now points at it, so 🦆 on renders the edits.
/// The original file stays as it was; opening the page again starts from it.
pub fn apply_edit(state: &AppState, text: String) -> Result<(), String> {
    let mut last = state.last.lock().unwrap();
    match last.as_mut().ok_or("nothing is open")? {
        Opened::Text { text: t, .. } => *t = text,
        Opened::File { reader: Reader::Parquet | Reader::Blocks, .. } => {
            // Its 🦆-text view is a note, not the file: saving it would replace the data (review #4).
            return Err("a parquet file is binary: it cannot be edited as text".into());
        }
        Opened::File { path, .. } => {
            let name = path.file_name().and_then(|n| n.to_str()).ok_or("bad path")?;
            let copy = if name.ends_with(".duckeye-edit") { path.clone() } else { path.with_file_name(format!("{name}.duckeye-edit")) };
            std::fs::write(&copy, text.as_bytes()).map_err(|e| e.to_string())?;
            *path = copy;
        }
    }
    Ok(())
}

/// One table on a snapshotted page (Source's Extract): its index, size and header cells.
#[derive(serde::Serialize)]
pub struct PageTable { index: i64, columns: i64, rows: i64, headers: String }

/// Source's Extract (Teague, 2026-11-12): the tables on a snapshot of the live page.
pub fn page_tables(state: &AppState, path: String) -> Result<Vec<PageTable>, String> {
    with_conn(&state, |c| {
        let mut st = c.prepare(&data::tables_sql(&path)).map_err(|e| e.to_string())?;
        let rows = st.query_map([], |r| Ok(PageTable { index: r.get(0)?, columns: r.get(1)?, rows: r.get(2)?, headers: r.get(3)? }))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    })
}

/// The table expression for an Extract: links or images, or table `table` rebuilt with its
/// header cells as column names. The page opens it as a typed expression (open_sql).
pub fn extract_query(state: &AppState, path: String, kind: String, table: Option<i64>) -> Result<String, String> {
    if kind != "table" { return Ok(data::extract_sql(&kind, &path)); }
    let t = table.ok_or("which table?")?;
    with_conn(&state, |c| {
        let sql = format!("WITH c AS (SELECT unnest(html_extract_table_rows(content), recursive := true) FROM read_text({})) \
            SELECT column_index, max(cell_value) FILTER (WHERE row_type = 'header') FROM c WHERE table_index = {t} \
            GROUP BY column_index ORDER BY column_index", format!("'{}'", data::glob_literal(&path).replace('\'', "''")));
        let mut st = c.prepare(&sql).map_err(|e| e.to_string())?;
        let headers = st.query_map([], |r| Ok(r.get::<_, Option<String>>(1)?.unwrap_or_default()))
            .map_err(|e| e.to_string())?.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        Ok(data::table_sql(&path, t, &headers))
    })
}

/// SQL autocomplete for the ⛁ box (engine p4's autocomplete extension). The page's table is
/// loaded first, so `doc` and `data` and their columns are suggested.
pub fn complete(state: &AppState, sql: String, parse_as: String, reading: bool) -> Result<Vec<Completion>, String> {
    let opened = state.last.lock().unwrap().clone();
    with_conn(&state, |c| {
        if let Some(Opened::File { path, reader, base_url, .. }) = &opened {
            let reader = parse_reader(&parse_as)?.unwrap_or(*reader);
            if reader != Reader::Text {
                let reading_on = base_url.is_some() && reader == Reader::Html && reading;
                ensure_loaded(&state, c, path, reader, reading_on, parse_as == "log")?;
            }
        }
        let mut st = c.prepare(data::COMPLETE_SQL).map_err(|e| e.to_string())?;
        let raw = st.query_map([&sql], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?.unwrap_or_default())))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        Ok(data::keep_completions(raw).into_iter().map(|(text, start, kind)| Completion { text, start, kind }).collect())
    })
}

/// Converts the embedded phase 1 page and compares the hash with native duckeye.
pub fn self_test(state: &AppState) -> Result<SelfTest, String> {
    let t0 = Instant::now();
    let dir = state.cache()?.join("selftest");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("wiki_large.html");
    std::fs::write(&path, SELFTEST_PAGE).map_err(|e| e.to_string())?;
    with_conn(&state, |c| {
        let html = engine::render(c, Reader::Html, Output::Html, &path.display().to_string(), false)?;
        let sha256 = engine::sha256(c, &html)?;
        Ok(SelfTest {
            matches: sha256 == SELFTEST_SHA256,
            expected: SELFTEST_SHA256.into(),
            loaded: engine::loaded(c)?,
            sha256,
            ms: t0.elapsed().as_millis(),
        })
    })
}

/// Runs command `cmd` with the argument object `invoke` sends (dist/app.js), for an app without
/// Tauri (cosmic-duckeye). The keys are Tauri's: each argument's name in camelCase (`parseAs`),
/// with the values unchanged (a share's own keys stay as Bridge.kt writes them). Unknown keys are
/// ignored and a missing Option is None, as in Tauri; no object (Null) is an empty one.
pub fn dispatch(state: &AppState, cmd: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
    let args = if args.is_null() { serde_json::Value::Object(Default::default()) } else { args };
    macro_rules! call {
        ($f:ident($($a:ident: $t:ty),*)) => {{
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase")]
            #[allow(dead_code)]
            struct Args { $($a: $t),* }
            let Args { $($a),* } = serde_json::from_value(args).map_err(|e| format!("{cmd}: {e}"))?;
            serde_json::to_value($f(state, $($a),*)?).map_err(|e| format!("{cmd}: {e}"))
        }};
    }
    match cmd {
        "open_share" => call!(open_share(share: ShareIn, output: String, mode: String, data_output: String, data_variant: String, viz_output: String, viz_chart: String, viz_x: String, viz_y: String, viz_s: String, viz_by: String, row_limit: usize, more: usize, style: String, theme: String, reading: bool, code_format: String, log_format: String, code_variant: String, log_variant: String, log_hide: String, asset_origin: String, query: String, parse_as: String, original: bool, local_network: bool, held: Vec<String>)),
        "render" => call!(render(output: String, mode: String, data_output: String, data_variant: String, viz_output: String, viz_chart: String, viz_x: String, viz_y: String, viz_s: String, viz_by: String, row_limit: usize, more: usize, style: String, theme: String, reading: bool, code_format: String, log_format: String, code_variant: String, log_variant: String, log_hide: String, asset_origin: String, query: String, parse_as: String, original: bool)),
        "close_source" => call!(close_source()),
        "columns" => call!(columns(query: String, parse_as: String, reading: bool)),
        "complete" => call!(complete(sql: String, parse_as: String, reading: bool)),
        "apply_edit" => call!(apply_edit(text: String)),
        "page_tables" => call!(page_tables(path: String)),
        "extract_query" => call!(extract_query(path: String, kind: String, table: Option<i64>)),
        "ai_prompt" => call!(ai_prompt(goal: String, parse_as: String, reading: bool)),
        "self_test" => call!(self_test()),
        "fetch_image" => call!(fetch_image(url: String, link: bool, local_network: bool)),
        "as_database" => call!(as_database(parse_as: String)),
        _ => Err(format!("unknown command: {cmd}")),
    }
}

/// #78: the engine lock covers DuckDB's reads, not the core's own. Every Rust-side read of a user
/// path goes through here first, against the folders the engine is opened with. `None`: no lock.
/// Returns the resolved path (`..` and symlinks followed): read that one, so the path cannot change
/// between the check and the read.
fn check_read(path: &std::path::Path, allowed: Option<&[String]>) -> Result<PathBuf, String> {
    let Some(allowed) = allowed else { return Ok(path.to_path_buf()) };
    let real = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
    if allowed.iter().filter_map(|d| std::path::Path::new(d).canonicalize().ok()).any(|d| real.starts_with(d)) { return Ok(real); }
    Err(format!("file lock: {} is outside the folders the app may read", path.display()))
}

/// The core's whole-file archive read (docx, odt, epub), after the lock check (#78).
fn check_archive_locked(reader: Reader, path: &std::path::Path, allowed: Option<&[String]>) -> Result<(), String> {
    if !matches!(reader, Reader::Docx | Reader::Odt | Reader::Epub) { return Ok(()); }
    let real = check_read(path, allowed)?;
    duckeye_core::reader::check_archive(reader, &real.display().to_string())
}

/// The 16-byte header sniff for a database file, after the lock check (#78). A refusal is an error.
fn sniff_locked(path: &str, allowed: Option<&[String]>) -> Result<Option<source::DbKind>, String> {
    let real = check_read(std::path::Path::new(path), allowed)?;
    Ok(std::fs::File::open(real).ok().and_then(|mut f| { let mut h = [0u8; 16]; let n = std::io::Read::read(&mut f, &mut h).ok()?; source::sniff(&h[..n]) }))
}

/// The folders the engine is opened with (none without a cache: every file is refused).
fn allowed_folders(state: &AppState) -> Vec<String> {
    state.cache().ok().map(|d| copy_folders(&d)).unwrap_or_default()
}

/// A user path's bytes, read under the same lock as the engine's reads (#78).
fn read_locked(state: &AppState, path: &std::path::Path) -> Result<Vec<u8>, String> {
    std::fs::read(check_read(path, Some(&allowed_folders(state)))?).map_err(|e| e.to_string())
}

/// The folders SQL may use (#137): the ones the app puts copies in, not the cache root, where the
/// WebView keeps its own HTTP cache. `spill` is first: DuckDB's spill folder goes inside it.
/// Shared and fetched copies, SQL results, the self test page, and the browser view's pages and snapshots.
fn copy_folders(cache: &std::path::Path) -> Vec<String> {
    ["spill", "shared", "fetched", "sql", "selftest", "browser", "snapshots"].iter().map(|n| {
        let d = cache.join(n);
        let _ = std::fs::create_dir_all(&d);
        d.display().to_string()
    }).collect()
}

#[cfg(test)]
mod front_matter {
    /// CI runs this one: tests/frontmatter.rs needs an engine with the markdown extension linked in.
    #[test]
    fn the_leading_script_becomes_an_escaped_pre() {
        let html = "<script type=\"application/vnd.frontmatter+yaml\">\na: \"<\\!--x & <\\/script>\"\n</script><h1>Head</h1>";
        assert_eq!(super::show_front_matter(html), "<pre class=\"frontmatter\">a: &quot;&lt;!--x &amp; &lt;/script&gt;&quot;</pre><h1>Head</h1>");
        assert_eq!(super::show_front_matter("<h1>Head</h1>"), "<h1>Head</h1>");
    }
}

#[cfg(test)]
mod locked_flows {
    use super::*;

    /// The app's own paths into DuckDB, with the file lock on: a database, an SQLite file, a
    /// workbook and a typed expression, all as copies in the cache (as the front ends make them).
    #[test]
    fn databases_workbooks_and_typed_sql_work_in_the_cache() {
        let cache = std::env::temp_dir().join(format!("duckeye-flows-{}", std::process::id()));
        std::fs::create_dir_all(&cache).unwrap();
        // The cache's copy folders are all SQL may read (#137): the files go in shared/.
        let shared = cache.join("shared");
        std::fs::create_dir_all(&shared).unwrap();
        let fixture = |n: &str| { let to = shared.join(n); std::fs::copy(format!("{}/../duckeye-core/tests/fixtures/{n}", env!("CARGO_MANIFEST_DIR")), &to).unwrap(); to.display().to_string() };
        let state = AppState::new(Ok(cache.clone()), None);
        let lite = shared.join("l.sqlite").display().to_string();
        with_conn(&state, |c| c.execute_batch(&format!("ATTACH '{lite}' AS w (TYPE sqlite); CREATE TABLE w.t AS SELECT 7 AS x; DETACH w")).map_err(|e| e.to_string())).unwrap();
        let dir = cache.join("sql");
        for (path, kind) in [(fixture("storage-v2.duckdb"), source::DbKind::DuckDb), (fixture("storage-v1.duckdb"), source::DbKind::DuckDb),
            (lite, source::DbKind::Sqlite), (fixture("two-sheets.xlsx"), source::DbKind::Workbook)] {
            open_db(&state, &path, kind, "n", &dir, 1).unwrap_or_else(|e| panic!("{path}: {e}"));
        }
        open_sql(&state, &format!("read_csv('{}')", fixture("q.csv")), &dir, 2).unwrap();
        let e = open_sql(&state, "read_csv('https://127.0.0.1:9/a.csv')", &dir, 3).err().expect("a typed URL is refused");
        assert!(e.contains("Permission Error"), "{e}");
        std::fs::remove_dir_all(&cache).unwrap();
    }
}

#[cfg(test)]
mod typed_urls {
    use super::*;
    use std::cell::RefCell;

    const URL: &str = "https://example.test/d/a.csv";

    struct T { state: AppState, root: PathBuf, cache: PathBuf, got: RefCell<Vec<String>>, gen: std::cell::Cell<u64> }
    impl T {
        fn new(name: &str) -> T {
            let root = std::env::temp_dir().join(format!("duckeye-typed-{name}-{}", std::process::id()));
            let cache = root.join("cache");
            std::fs::create_dir_all(&cache).unwrap();
            std::fs::write(root.join("canary.txt"), "CANARY").unwrap();
            let state = AppState::new(Ok(cache.clone()), None);
            T { state, root, cache, got: Default::default(), gen: Default::default() }
        }
        /// open_typed with a stand-in for the web: every address answers one small CSV.
        fn run(&self, sql: &str, yes: &[&str]) -> Result<Opened, String> {
            self.gen.set(self.gen.get() + 1);
            let yes: Vec<String> = yes.iter().map(|s| s.to_string()).collect();
            open_typed(&self.state, sql, &yes, &self.cache.join("sql"), self.gen.get(), &|_| Ok(()), &|url, dir, name| {
                self.got.borrow_mut().push(url.to_string());
                assert!(self.got.borrow().len() < 5, "the same address is fetched again and again");
                let p = dir.join(format!("{name}.csv"));
                std::fs::write(&p, "a,b\n1,2\n").map_err(|e| e.to_string())?;
                Ok(p)
            })
        }
        fn err(&self, sql: &str, yes: &[&str]) -> String { self.run(sql, yes).err().expect(sql) }
    }
    impl Drop for T { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.root); } }

    #[test]
    fn a_typed_https_read_asks_and_names_the_host() {
        let t = T::new("ask");
        let e = t.err(&format!("read_csv('{URL}')"), &[]);
        let ask: serde_json::Value = serde_json::from_str(e.strip_prefix("confirm-web: ").expect(&e)).unwrap();
        assert_eq!(ask["hosts"], serde_json::json!(["example.test"]));
        assert_eq!(ask["urls"], serde_json::json!([URL]));
        assert!(ask["refusal"].as_str().unwrap().contains("Permission Error"), "{e}");
        assert!(t.got.borrow().is_empty(), "nothing is fetched before a yes");
    }

    #[test]
    fn a_yes_runs_once_and_the_next_run_asks_again() {
        let t = T::new("once");
        let sql = format!("FROM '{URL}'");
        let Ok(Opened::File { path, .. }) = t.run(&sql, &[URL]) else { panic!("{:?}", t.run(&sql, &[URL]).err()) };
        assert!(path.exists());
        assert_eq!(*t.got.borrow(), [URL]);
        let left: Vec<_> = std::fs::read_dir(t.cache.join("sql")).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).filter(|n| n.starts_with("web-")).collect();
        assert!(left.is_empty(), "the copy goes after the run: {left:?}");
        assert!(t.err(&sql, &[]).starts_with("confirm-web: "), "no memory of the yes");
        assert!(t.err("read_csv('https://other.test/b.csv')", &[URL]).starts_with("confirm-web: "), "a yes is for its own address");
    }

    #[test]
    fn stored_sql_never_asks() {
        let t = T::new("stored");
        // In shared/: the lock reads only the cache's copy folders (#137).
        std::fs::create_dir_all(t.cache.join("shared")).unwrap();
        let db = t.cache.join("shared").join("v.duckdb").display().to_string();
        duckdb::Connection::open_in_memory().unwrap().execute_batch(&format!(
            "ATTACH '{db}' AS w; CREATE MACRO w.main.m() AS TABLE SELECT * FROM read_text('{URL}')")).unwrap();
        with_conn(&t.state, |c| c.execute_batch(&format!("ATTACH '{db}' AS d (READ_ONLY)")).map_err(|e| e.to_string())).unwrap();
        for sql in ["FROM d.main.m()"] {
            let e = t.err(sql, &[URL]);
            assert!(e.contains("Permission Error") && !e.starts_with("confirm"), "{sql}: {e}");
        }
        assert!(t.got.borrow().is_empty());
        // Typed beside it as data, the same address is not fetched (#136 F2); the stored read stays refused.
        let e = t.err(&format!("SELECT '{URL}' AS u, * FROM d.main.m()"), &[URL]);
        assert!(e.contains("Permission Error") && !e.starts_with("confirm"), "{e}");
        assert!(t.got.borrow().is_empty());
        // Typed, the same address does ask, so the refusal above is about where it is written.
        assert!(t.err(&format!("read_text('{URL}')"), &[]).starts_with("confirm-web: "));
        // The confirm is open_typed's alone: open_sql, which the app's own SQL uses, refuses.
        assert!(open_sql(&t.state, &format!("read_csv('{URL}')"), &t.cache.join("sql"), 99).err().unwrap().contains("Permission Error"));
    }

    #[test]
    fn only_https_is_ever_offered() {
        let t = T::new("schemes");
        for sql in ["read_csv('http://example.test/a.csv')", "read_csv('s3://b/a.csv')", "read_csv('data:text/csv,a')", "read_text('pathvariable:x')",
            "SELECT getenv('HOME')", "INSTALL spatial", "LOAD spatial", "read_csv('ht' || 'tps://example.test/a.csv')"] {
            let e = t.err(sql, &["http://example.test/a.csv", "s3://b/a.csv"]);
            assert!(!e.starts_with("confirm"), "{sql}: {e}");
        }
        assert!(t.got.borrow().is_empty());
        // The ask is there at all, so the refusals above mean something.
        assert!(t.err(&format!("read_csv('{URL}')"), &[]).starts_with("confirm-web: "));
    }

    #[test]
    fn a_yes_widens_no_file_access() {
        let t = T::new("files");
        let canary = t.root.join("canary.txt").display().to_string();
        let e = t.err(&format!("SELECT * FROM read_csv('{URL}'), read_text('{canary}')"), &[URL]);
        assert!(e.contains("Permission Error") && e.contains("canary") && !e.starts_with("confirm"), "{e}");
        assert_eq!(*t.got.borrow(), [URL], "the yes did run the web part");
    }

    /// #136 F1: only the literal that is read becomes the copy. The same text as data stays.
    #[test]
    fn the_copy_replaces_only_the_literal_that_is_read() {
        let t = T::new("data");
        let sql = format!("SELECT '{URL}' AS u, * FROM read_csv('{URL}')");
        let Ok(Opened::File { path, .. }) = t.run(&sql, &[URL]) else { panic!("{:?}", t.run(&sql, &[URL]).err()) };
        let u: String = with_conn(&t.state, |c| c.query_row(&format!("SELECT u FROM read_parquet('{}')", path.display()), [], |r| r.get(0)).map_err(|e| e.to_string())).unwrap();
        assert_eq!(u, URL);
    }

    /// #136 F2: a string the query never reads is not checked as an address and not listed.
    #[test]
    fn only_a_read_address_is_checked_and_listed() {
        let t = T::new("pattern");
        for filter in ["CAST(a AS VARCHAR) LIKE 'https://%'", "starts_with(CAST(a AS VARCHAR), 'https://')"] {
            let sql = format!("FROM read_csv('{URL}') WHERE {filter}");
            // The real check: it does not look a name up, and it refuses `https://%`.
            let e = open_typed(&t.state, &sql, &[], &t.cache.join("sql"), 1, &fetch::check_typed, &fetch::fetch_typed).err().expect(&sql);
            let ask: serde_json::Value = serde_json::from_str(e.strip_prefix("confirm-web: ").expect(&e)).unwrap();
            assert_eq!(ask["hosts"], serde_json::json!(["example.test"]), "{sql}");
            assert_eq!(ask["urls"], serde_json::json!([URL]), "{sql}");
        }
    }

    /// The real guard, not the stand-in: refused before any ask, and by the fetch itself.
    #[test]
    fn a_local_address_is_refused_not_offered() {
        let t = T::new("local");
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let port = l.local_addr().unwrap().port();
        for host in [format!("127.0.0.1:{port}"), format!("localhost:{port}"), format!("[::1]:{port}"), "10.0.0.1".into(), "192.168.1.1".into(), "0.0.0.0".into(), "[2002:7f00:1::]".into(), "[64:ff9b::a00:1]".into(), "nas.local".into()] {
            let url = format!("https://{host}/a.csv");
            let e = open_typed(&t.state, &format!("read_csv('{url}')"), &[url.clone()], &t.cache.join("sql"), 1, &fetch::check_typed, &fetch::fetch_typed).err().expect(&url);
            assert!(!e.starts_with("confirm") && !e.starts_with("local-network") && !e.contains("Permission Error"), "{url}: {e}");
            let e = fetch::fetch_typed(&url, &t.cache, "x").expect_err(&url);
            assert!(e.contains("local network") || e.contains("this phone"), "{url}: {e}");
        }
        assert!(l.accept().is_err(), "no connection was made");
        assert!(fetch::check_typed("https://user@example.test/a").is_err(), "no user name in an address: it hides the host");
    }
}

#[cfg(test)]
mod data_of_source {
    use super::*;

    fn choice(mode: Mode) -> Choice<'static> {
        Choice { output: Output::Html, code: false, mode, data_output: DataOutput::View, data_variant: DataVariant::Table, viz_output: VizOutput::View,
            viz_chart: viz::Chart::Auto, viz_x: "", viz_y: "", viz_s: "", viz_by: viz::By::named(""), row_limit: data::row_limit(1000).unwrap(), more: 0,
            style: "system", origin: "http://app.test", theme: Theme::Auto, reading: false, code_output: (Output::Html, false), log_output: (Output::Html, false), code_variant: "definitions", log_variant: "sections", log_hide: "", query: "", parse_as: None, as_log: false, fetch_ms: 0, original: false }
    }

    /// #128: Data mode on a source or log file is its lines as rows. Share and Copy send those rows as markdown.
    #[test]
    fn data_mode_on_a_code_or_log_file_gives_its_lines() {
        let cache = std::env::temp_dir().join(format!("duckeye-lines-{}", std::process::id()));
        std::fs::create_dir_all(cache.join("shared")).unwrap();
        let state = AppState::new(Ok(cache.clone()), None);
        for (name, body) in [("a.py", "import os\nprint(os.name)\n"), ("a.log", "first line\nsecond line\n")] {
            let path = cache.join("shared").join(name);   // a copy folder (#137), as the app saves a share
            std::fs::write(&path, body).unwrap();
            let opened = Opened::File { path, reader: Reader::Lines, base_url: None, title: name.into() };
            let view = build(&state, &opened, &choice(Mode::Data), Instant::now()).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(view.markdown.contains(body.lines().next().unwrap()), "{name}: the rows are the file's lines: {}", view.markdown);
        }
        std::fs::remove_dir_all(&cache).unwrap();
    }

    /// #138: duck_hunt's format guess takes about a second per 2 KB of one line (11 s for 8.6 KB,
    /// run up to three times per open). Opening a long-line .log or .txt must not wait for it.
    /// Bound: 5 s. The fixed open takes well under 1 s on a Slurm node; the unfixed one about 16 s.
    #[test]
    fn a_long_line_does_not_wait_for_the_log_guess() {
        // `build` now has its own large stack (#144 review F1/F5): no wrapper thread needed.
        let cache = std::env::temp_dir().join(format!("duckeye-long-{}", std::process::id()));
        std::fs::create_dir_all(cache.join("shared")).unwrap();
        let state = AppState::new(Ok(cache.clone()), None);
        with_conn(&state, |_| Ok(())).unwrap(); // the engine's start is not what is timed
        for (name, reader) in [("long.log", Reader::Lines), ("long.txt", Reader::Text)] {
            let path = cache.join("shared").join(name);
            std::fs::write(&path, format!("{}\n", "x".repeat(8_627))).unwrap();
            let opened = Opened::File { path, reader, base_url: None, title: name.into() };
            let t = Instant::now();
            build(&state, &opened, &choice(Mode::Doc), Instant::now()).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(t.elapsed().as_secs_f64() < 5.0, "{name}: opening one 8.6 KB line took {:?}", t.elapsed());
        }
        std::fs::remove_dir_all(&cache).unwrap();
    }

    /// #144 review F1: Parse as > Log on a file with a very long line aborted the process
    /// (`thread has overflowed its stack`) on the default 2 MB thread that the app's
    /// spawn_blocking uses. This test runs on the test thread's default stack, on purpose.
    #[test]
    fn parse_as_log_on_a_long_line_does_not_overflow_the_default_stack() {
        let cache = std::env::temp_dir().join(format!("duckeye-aslog-{}", std::process::id()));
        std::fs::create_dir_all(cache.join("shared")).unwrap();
        let state = AppState::new(Ok(cache.clone()), None);
        let path = cache.join("shared").join("long.log");
        std::fs::write(&path, format!("{}\n", "x".repeat(100_000))).unwrap();
        let opened = Opened::File { path, reader: Reader::Lines, base_url: None, title: "long.log".into() };
        let mut ch = choice(Mode::Doc);
        ch.parse_as = Some(Reader::Lines);
        ch.as_log = true;
        let r = build(&state, &opened, &ch, Instant::now());
        assert!(r.is_ok() || r.err().is_some_and(|e| !e.is_empty()), "an answer, not an abort");
        std::fs::remove_dir_all(&cache).unwrap();
    }
}

#[cfg(test)]
mod copy_names {
    use super::*;

    fn cache(name: &str) -> PathBuf {
        let c = std::env::temp_dir().join(format!("duckeye-names-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&c);
        std::fs::create_dir_all(&c).unwrap();
        c
    }
    fn path_of(o: Opened) -> PathBuf { match o { Opened::File { path, .. } => path, _ => panic!("not a file") } }

    /// #116: `gen` restarts with the app, so `sql/<gen>.parquet` can be a file that a history entry
    /// still points at. A new result must not write over it.
    #[test]
    fn a_new_sql_result_does_not_overwrite_an_older_one() {
        let c = cache("sql");
        std::fs::create_dir_all(c.join("shared")).unwrap();
        let (a, b) = (c.join("shared").join("a.csv"), c.join("shared").join("b.csv"));
        std::fs::write(&a, "x\n1\n").unwrap();
        std::fs::write(&b, "x\n1\n2\n").unwrap();
        let state = AppState::new(Ok(c.clone()), None);
        let dir = c.join("sql");
        let first = path_of(open_sql(&state, &format!("read_csv('{}')", a.display()), &dir, 1).unwrap());
        let second = path_of(open_sql(&state, &format!("read_csv('{}')", b.display()), &dir, 1).unwrap());
        assert_ne!(first, second, "the second result took the first one's name");
        let rows = |p: &PathBuf| with_conn(&state, |c| c.query_row(&format!("SELECT count(*) FROM read_parquet('{}')", p.display()), [], |r| r.get::<_, i64>(0)).map_err(|e| e.to_string())).unwrap();
        assert_eq!((rows(&first), rows(&second)), (1, 2));
        std::fs::remove_dir_all(&c).unwrap();
    }

    /// #143 review F1: a history or Recent table share whose database copy the cap removed gives
    /// the `gone:` message (the page drops that Recent entry on any failed reopen), not the engine's
    /// raw open error.
    #[test]
    fn a_table_share_whose_copy_the_cap_removed_is_gone() {
        let c = cache("tablegone");
        let fetched = c.join("fetched");
        std::fs::create_dir_all(&fetched).unwrap();
        let db = fetched.join("page-1-a.duckdb");
        let state = AppState::new(Ok(c.clone()), None);
        with_conn(&state, |conn| conn.execute_batch(&format!("ATTACH '{}' AS mk; CREATE TABLE mk.t AS SELECT 1 AS x; DETACH mk", db.display())).map_err(|e| e.to_string())).unwrap();
        assert!(db.exists());
        duckeye_core::fetched::cap_total(&fetched, &[], &[], 0);
        assert!(!db.exists(), "the cap removed the copy");
        let e = attach_table_share(&state, &db.display().to_string(), "page-1-a.duckdb").err().expect("no copy, no database");
        assert!(e.starts_with("gone:"), "{e}");
        std::fs::remove_dir_all(&c).unwrap();
    }
}

#[cfg(test)]
mod lock_folders {
    use super::*;

    /// #137: SQL reads the folders the app puts copies in, not the whole cache. The WebView's own
    /// HTTP cache can live in the cache root, beside them.
    #[test]
    fn sql_reads_the_copy_folders_and_not_the_cache_root() {
        let cache = std::env::temp_dir().join(format!("duckeye-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let c = cache.display();
        let dirs = copy_folders(&cache);
        for d in ["shared", "fetched", "sql", "selftest", "browser", "snapshots"] { std::fs::create_dir_all(cache.join(d)).unwrap(); std::fs::write(cache.join(d).join("a.csv"), "a\n1\n").unwrap(); }
        std::fs::write(cache.join("webview.csv"), "a\n1\n").unwrap();
        let conn = engine::open(None, &dirs).unwrap();
        let read = |p: String| conn.execute_batch(&format!("CREATE OR REPLACE TEMP TABLE t AS FROM read_csv('{p}')")).map_err(|e| e.to_string());
        for d in ["shared", "fetched", "sql", "selftest", "browser", "snapshots"] { read(format!("{c}/{d}/a.csv")).unwrap_or_else(|e| panic!("{d}: {e}")); }
        let e = read(format!("{c}/webview.csv")).expect_err("a file in the cache root is not a copy");
        assert!(e.contains("Permission Error"), "{e}");
        let spill = engine::text(&conn, "SELECT current_setting('temp_directory')").unwrap();
        assert!(dirs.iter().any(|d| spill.starts_with(d.as_str())) && spill.starts_with(&c.to_string()), "spill files stay in an allowed folder: {spill}");
        std::fs::remove_dir_all(&cache).unwrap();
    }
}

#[cfg(test)]
mod parse_as {
    use super::*;

    /// #99: "Parse as Markdown" on a fetched page whose saved copy is `page-1.html` (the reader chosen at
    /// fetch time names the copy). duckdb_markdown accepts only .md/.markdown names, so the copy needs the
    /// chosen reader's suffix before it is read.
    #[test]
    fn parse_as_markdown_reads_a_copy_saved_as_html() {
        let cache = std::env::temp_dir().join(format!("duckeye-parse-as-{}", std::process::id()));
        std::fs::create_dir_all(cache.join("fetched")).unwrap();
        let path = cache.join("fetched").join("page-1.html");
        std::fs::write(&path, "# Alpha heading\n\nbody text of the page.\n\n## Beta heading\n\nmore.\n").unwrap();
        let state = AppState::new(Ok(cache.clone()), None);
        let opened = Opened::File { path: path.clone(), reader: Reader::Html, base_url: None, title: "guard".into() };
        let ch = Choice { output: Output::Html, code: false, mode: Mode::Doc, data_output: DataOutput::View, data_variant: DataVariant::Table,
            viz_output: VizOutput::View, viz_chart: viz::Chart::named("auto"), viz_x: "", viz_y: "", viz_s: "", viz_by: viz::By::named("auto"),
            row_limit: 1000, more: 0, style: "deepfield", origin: "http://app.test", theme: Theme::Auto, reading: false, 
            code_output: (Output::Html, false), log_output: (Output::Html, false), code_variant: "definitions", log_variant: "sections", log_hide: "",
            query: "", parse_as: Some(Reader::Markdown), as_log: false, fetch_ms: 0, original: false };
        let view = build(&state, &opened, &ch, Instant::now());
        let _ = std::fs::remove_dir_all(&cache);
        let view = view.unwrap_or_else(|e| panic!("Parse as Markdown failed on the saved .html copy: {e}"));
        assert!(view.document.contains("Alpha heading") && view.document.contains("Beta heading"), "{}", view.document);
    }
}

#[cfg(test)]
mod modes_tests {
    use super::*;

    fn open_in(tag: &str, name: &str, body: &str, reader: Reader, f: impl FnOnce(&AppState, &Opened)) {
        let cache = std::env::temp_dir().join(format!("duckeye-modes-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&cache).unwrap();
        let state = AppState::new(Ok(cache.clone()), None);
        // SQL reads only the cache's copy folders (copy_folders), so the file goes in one.
        std::fs::create_dir_all(cache.join("shared")).unwrap();
        let path = cache.join("shared").join(name);
        std::fs::write(&path, body).unwrap();
        f(&state, &Opened::File { path, reader, base_url: None, title: name.into() });
        let _ = std::fs::remove_dir_all(&cache);
    }
    fn ch(mode: &str) -> Choice<'static> {
        Choice { output: Output::Html, code: false, mode: parse_mode(mode).unwrap(), data_output: DataOutput::View, data_variant: DataVariant::Table, viz_output: VizOutput::View,
            viz_chart: viz::Chart::Auto, viz_x: "", viz_y: "", viz_s: "", viz_by: viz::By::named(""), row_limit: 1000, more: 0,
            style: "system", origin: "http://app.test", theme: Theme::Auto, reading: false, 
            code_output: (Output::Html, false), log_output: (Output::Html, false), code_variant: "definitions", log_variant: "sections", log_hide: "",
            query: "", parse_as: None, as_log: false, fetch_ms: 0, original: false }
    }
    const PY: &str = "import os\n\ndef alpha():\n    return 1\n\nTOP = 2\n";
    const LOG: &str = "src/pond.c:12:5: error: expected ; before brace\nsrc/pond.c:20:1: warning: unused variable x\nmake: done\n";

    #[test] fn each_family_lists_its_mode_and_data() {
        for (name, body, reader, modes) in [("a.md", "# A\n", Reader::Markdown, vec!["doc", "data"]), ("a.py", PY, Reader::Lines, vec!["code", "data"]),
            ("a.log", LOG, Reader::Lines, vec!["log", "data"]), ("ci.txt", LOG, Reader::Text, vec!["log", "data"]),
            ("a.txt", "just some words\n", Reader::Text, vec!["doc"]), ("a.csv", "a,b\n1,2\n", Reader::Csv, vec!["data"])] {
            open_in("family", name, body, reader, |state, opened| {
                // The saved mode "doc" means the file's own mode.
                let v = build(state, opened, &ch("doc"), Instant::now()).unwrap_or_else(|e| panic!("{name}: {e}"));
                assert_eq!((v.modes.clone(), v.mode), (modes.clone(), modes[0]), "{name}");
            });
        }
    }
    #[test] fn code_variants_render() {
        open_in("code", "a.py", PY, Reader::Lines, |state, opened| {
            for (variant, has, lacks) in [("definitions", "class=\"ast-def\"", "class=\"ast-between\""), ("full", "class=\"ast-between\"", "class=\"lines\""),
                ("source", "class=\"lines\"", "class=\"ast-def\""), ("outline", "class=\"ast-outline\"", "class=\"ast-def\"")] {
                let mut c = ch("code"); c.code_variant = variant;
                let v = build(state, opened, &c, Instant::now()).unwrap();
                assert!(v.document.contains(has) && !v.shown.contains(lacks), "{variant}: {}", v.shown);
                assert_eq!(v.class, Some("ast"), "{variant}");
            }
            let mut c = ch("code"); c.code_output = (Output::Blocks, false);
            let v = build(state, opened, &c, Instant::now()).unwrap();
            assert!(v.shown.contains("\"element_type\":\"code\"") && v.shown.contains("python"), "{}", v.shown);
        });
    }
    #[test] fn log_variants_render_and_the_chips_filter() {
        open_in("log", "gcc.log", LOG, Reader::Lines, |state, opened| {
            for (variant, has, lacks) in [("sections", "class=\"log-section\"", "class=\"log-full\""), ("errors", "unused variable", "make: done"),
                ("timeline", "class=\"log-timeline\"", "class=\"log-section\""), ("lines", "class=\"log-full\"", "class=\"log-section\"")] {
                let mut c = ch("log"); c.log_variant = variant;
                let v = build(state, opened, &c, Instant::now()).unwrap();
                assert!(v.shown.contains(has) && !v.shown.contains(lacks), "{variant}: {}", v.shown);
                assert_eq!(v.severities, Some([1, 1, 0]), "{variant}");
            }
            let mut c = ch("log"); c.log_hide = "warning,other";
            let v = build(state, opened, &c, Instant::now()).unwrap();
            assert!(v.shown.contains("expected") && !v.shown.contains("unused variable"), "{}", v.shown);
        });
    }
    /// Review F1 of #149: Lines keeps every line's anchor and #24's failure summary, linked to the line.
    #[test] fn log_lines_keep_every_anchor_and_the_failure_summary() {
        const PYTEST: &str = "============ test session starts ============\ncollected 2 items\n\ntest_pond.py::test_count PASSED  [ 50%]\ntest_pond.py::test_visit FAILED  [100%]\n";
        open_in("log-lines", "pytest.log", PYTEST, Reader::Lines, |state, opened| {
            let mut c = ch("log"); c.log_variant = "lines";
            let v = build(state, opened, &c, Instant::now()).unwrap();
            for n in 1..=5 { assert!(v.shown.contains(&format!("id=\"L{n}\"")), "no L{n}: {}", v.shown); }
            assert!(v.shown.contains("class=\"log-summary\"") && v.shown.contains("href=\"#L5\""), "{}", v.shown);
            // N3 of #149: with the error chip off line 5 is not drawn, so the summary does not link to it.
            c.log_hide = "error";
            let v = build(state, opened, &c, Instant::now()).unwrap();
            assert!(!v.shown.contains("id=\"L5\""), "line 5 is hidden: {}", v.shown);
            assert!(!v.shown.contains("href=\"#L5\"") && v.shown.contains("line 5"), "{}", v.shown);
        });
    }
    /// Review F7 of #149: the log guess (seconds on a large log) is kept per file and content version.
    #[test] fn a_redraw_does_not_guess_again() {
        open_in("guess", "ci.txt", LOG, Reader::Text, |state, opened| {
            let Opened::File { path, .. } = opened else { unreachable!() };
            let modes = || build(state, opened, &ch("doc"), Instant::now()).unwrap().modes;
            assert_eq!(modes(), ["log", "data"]);
            // Same size and time: the same version, so no second guess reads the new words.
            let time = std::fs::metadata(path).unwrap().modified().unwrap();
            let prose = "a duck ".repeat(LOG.len())[..LOG.len()].to_string();
            std::fs::write(path, &prose).unwrap();
            std::fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
            assert_eq!(modes(), ["log", "data"]);
            // Another size is another version: it is guessed again.
            std::fs::write(path, prose + "\n").unwrap();
            assert_eq!(modes(), ["doc"]);
        });
    }
    #[test] fn data_on_code_is_definitions_and_on_a_log_is_events() {
        open_in("data-code", "a.py", PY, Reader::Lines, |state, opened| {
            let v = build(state, opened, &ch("data"), Instant::now()).unwrap();
            assert!(v.markdown.contains("alpha") && v.markdown.contains("start_line"), "{}", v.markdown);
        });
        open_in("data-log", "gcc.log", LOG, Reader::Lines, |state, opened| {
            let v = build(state, opened, &ch("data"), Instant::now()).unwrap();
            assert!(v.markdown.contains("severity") && v.markdown.contains("warning"), "{}", v.markdown);
        });
    }
    #[test] fn chart_is_a_data_view() {
        open_in("chart", "a.csv", "a,b\n1,2\n2,4\n", Reader::Csv, |state, opened| {
            let mut c = ch("data"); c.data_variant = parse_data_variant("chart").unwrap();
            let v = build(state, opened, &c, Instant::now()).unwrap();
            assert!(v.document.contains("<svg"), "{}", v.document);
            assert!(parse_mode("viz").is_err(), "Viz is not a mode any more");
        });
    }
}

#[cfg(test)]
mod selftest_hash {
    use super::*;

    /// Help > Self-test compares the app's own page conversion with SELFTEST_SHA256, which is
    /// engine p13's (DuckDB 2.0.1). Needs that engine: on another one the hash differs by design.
    #[test]
    fn self_test_matches_on_engine_p13() {
        let cache = std::env::temp_dir().join(format!("duckeye-selftest-{}", std::process::id()));
        std::fs::create_dir_all(&cache).unwrap();
        let state = AppState::new(Ok(cache.clone()), None);
        let version = with_conn(&state, |c| c.query_row("SELECT version()", [], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())).unwrap();
        assert!(version.starts_with("v2.0.1"), "this test needs engine p13 (DuckDB 2.0.1); this engine is {version}");
        let t = self_test(&state).unwrap();
        assert!(t.matches, "self-test DIFFERS FROM NATIVE on {version}: got {}, expected {}", t.sha256, t.expected);
        std::fs::remove_dir_all(&cache).ok();
    }
}

#[cfg(test)]
mod lock_reads {
    use super::*;

    /// A cache with one allowed folder and a canary outside it (#78).
    fn setup(tag: &str) -> (PathBuf, Vec<String>) {
        let root = std::env::temp_dir().join(format!("duckeye-lockreads-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("shared")).unwrap();
        std::fs::create_dir_all(root.join("outside")).unwrap();
        std::fs::write(root.join("shared/in.py"), "x = 1\n").unwrap();
        std::fs::write(root.join("outside/out.py"), "CANARY = 1\n").unwrap();
        let allowed = vec![root.join("shared").display().to_string()];
        (root, allowed)
    }

    #[test] fn a_path_inside_an_allowed_folder_reads() {
        let (root, allowed) = setup("in");
        assert!(check_read(&root.join("shared/in.py"), Some(&allowed)).is_ok());
        std::fs::remove_dir_all(&root).unwrap();
    }
    #[test] fn a_path_outside_every_allowed_folder_is_an_error() {
        let (root, allowed) = setup("out");
        let e = check_read(&root.join("outside/out.py"), Some(&allowed)).unwrap_err();
        assert!(e.contains("outside"), "{e}");
        std::fs::remove_dir_all(&root).unwrap();
    }
    #[test] fn dot_dot_cannot_leave_an_allowed_folder() {
        let (root, allowed) = setup("dots");
        assert!(check_read(&root.join("shared/../outside/out.py"), Some(&allowed)).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
    #[test] fn a_symlink_cannot_leave_an_allowed_folder() {
        let (root, allowed) = setup("link");
        std::os::unix::fs::symlink(root.join("outside/out.py"), root.join("shared/link.py")).unwrap();
        assert!(check_read(&root.join("shared/link.py"), Some(&allowed)).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
    #[test] fn only_the_lock_refusal_is_an_error() {
        assert!(engine::is_refusal("Permission Error: Cannot access file \"/x\" - file system operations are disabled by configuration"));
        assert!(engine::is_refusal("Invalid Input Error: Cannot change configuration option while the configuration is locked"));
        assert!(!engine::is_refusal("Binder Error: no such function read_ast"));
    }
    #[test] fn named_for_refuses_a_path_outside_and_makes_no_copy() {
        let (root, allowed) = setup("named-out");
        let src = root.join("outside/out.py");
        let e = named_for(&src, Reader::Markdown, Some(&allowed)).unwrap_err();
        assert!(e.contains("outside"), "{e}");
        let left: Vec<_> = std::fs::read_dir(root.join("outside")).unwrap().map(|f| f.unwrap().file_name()).collect();
        assert_eq!(left.len(), 1, "a sibling copy was made: {left:?}");
        std::fs::remove_dir_all(&root).unwrap();
    }
    #[test] fn named_for_refuses_a_copy_target_outside_the_folders() {
        let (root, allowed) = setup("named-link");
        // The source resolves inside; its link sits outside, so the copy would land outside.
        std::os::unix::fs::symlink(root.join("shared/in.py"), root.join("outside/link.py")).unwrap();
        assert!(named_for(&root.join("outside/link.py"), Reader::Markdown, Some(&allowed)).is_err());
        assert!(!root.join("outside/link.py.md").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
    #[test] fn named_for_copies_inside_an_allowed_folder() {
        let (root, allowed) = setup("named-in");
        let copy = named_for(&root.join("shared/in.py"), Reader::Markdown, Some(&allowed)).unwrap();
        assert!(copy.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
    #[test] fn the_archive_read_is_refused_outside_the_folders() {
        let (root, allowed) = setup("zip-out");
        let p = root.join("outside/x.docx");
        std::fs::write(&p, "not a zip").unwrap();
        let e = check_archive_locked(Reader::Docx, &p, Some(&allowed)).unwrap_err();
        assert!(e.contains("outside"), "{e}");
        // Inside, the read happens (and fails on the bad zip, not on the lock).
        std::fs::write(root.join("shared/y.docx"), "not a zip").unwrap();
        let e = check_archive_locked(Reader::Docx, &root.join("shared/y.docx"), Some(&allowed)).err().unwrap_or_default();
        assert!(!e.contains("file lock"), "{e}");
        std::fs::remove_dir_all(&root).unwrap();
    }
    #[test] fn the_header_sniff_is_refused_outside_the_folders() {
        let (root, allowed) = setup("sniff");
        let out = root.join("outside/out.py");
        let e = sniff_locked(&out.display().to_string(), Some(&allowed)).unwrap_err();
        assert!(e.contains("outside"), "{e}");
        std::fs::write(root.join("shared/db"), b"SQLite format 3\0").unwrap();
        assert!(matches!(sniff_locked(&root.join("shared/db").display().to_string(), Some(&allowed)), Ok(Some(source::DbKind::Sqlite))));
        std::fs::remove_dir_all(&root).unwrap();
    }
    #[test] fn with_the_lock_off_any_path_reads() {
        let (root, _) = setup("off");
        assert!(check_read(&root.join("outside/out.py"), None).is_ok());
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[cfg(test)]
mod typed_text_guard {
    use super::*;

    /// A web address among other words is text someone typed or pasted around it: it opens as a
    /// link does (https only, never this phone itself), not with the reader's own reach.
    #[test]
    fn an_address_inside_text_opens_as_a_link() {
        for text in ["see http://127.0.0.1:9/x", "Title\nhttps://example.test/a", "http://localhost:9/x please"] {
            let share = ShareIn::Text { text: text.into() };
            assert!(is_link(&share), "{text}");
            assert!(matches!(Share::from(share), Share::Link { .. }), "{text}");
        }
    }

    /// An address typed alone is the reader's own: it keeps its reach (a page they opened may be on their network).
    #[test]
    fn an_address_typed_alone_is_not_a_link() {
        for text in ["https://example.test/a", "  http://192.0.2.1/x\n", "just words"] {
            let share = ShareIn::Text { text: text.into() };
            assert!(!is_link(&share), "{text}");
            assert!(matches!(Share::from(share), Share::Text { .. }), "{text}");
        }
    }

    /// open_share's call site decides the guard (`from_link = is_link(&share)`): text with an address
    /// among other words may not open this phone itself, even with the local-network permission held
    /// (#160). Nothing leaves the machine: the port is one that was just closed.
    #[test]
    fn an_address_among_words_is_refused_on_loopback_through_open_share() {
        let dir = std::env::temp_dir().join(format!("duckeye-link-site-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = AppState::new(Ok(dir.clone()), None);
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let open = |text: String| dispatch(&state, "open_share", serde_json::json!({
            "share": { "kind": "text", "text": text }, "held": [], "localNetwork": true,
            "output": "view", "reading": true, "codeFormat": "view", "logFormat": "view", "codeVariant": "definitions", "logVariant": "sections", "logHide": "",
            "mode": "doc", "dataOutput": "view", "dataVariant": "table", "vizOutput": "view", "vizChart": "auto", "vizX": "", "vizY": "", "vizS": "", "vizBy": "",
            "rowLimit": 1000, "more": 0, "style": "deepfield", "theme": "auto", "assetOrigin": "http://tauri.localhost", "query": "", "parseAs": "", "original": false,
        })).unwrap_err();
        let e = open(format!("see https://localhost:{port}/x"));
        assert!(e.contains("this phone itself"), "{e}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// An address typed alone is refused on loopback too (#160 item 2), and keeps http: the refusal
    /// is this phone itself, not "https only". Nothing leaves the machine.
    #[test]
    fn an_address_typed_alone_is_refused_on_loopback_and_keeps_http() {
        let dir = std::env::temp_dir().join(format!("duckeye-lone-loopback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = AppState::new(Ok(dir.clone()), None);
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let e = dispatch(&state, "open_share", serde_json::json!({
            "share": { "kind": "text", "text": format!("http://127.0.0.1:{port}/x") }, "held": [], "localNetwork": true,
            "output": "view", "reading": true, "codeFormat": "view", "logFormat": "view", "codeVariant": "definitions", "logVariant": "sections", "logHide": "",
            "mode": "doc", "dataOutput": "view", "dataVariant": "table", "vizOutput": "view", "vizChart": "auto", "vizX": "", "vizY": "", "vizS": "", "vizBy": "",
            "rowLimit": 1000, "more": 0, "style": "deepfield", "theme": "auto", "assetOrigin": "http://tauri.localhost", "query": "", "parseAs": "", "original": false,
        })).unwrap_err();
        assert!(e.contains("this phone itself"), "{e}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
