//! duckeyefs, v0.1.0 layout prototype (spec: docs/dev/duckeyefs-v0.1.0.md on branch
//! spec/duckeyefs-v0.1.0). Two modes:
//!
//! - Mount mode, `duckeyefs SOURCE MOUNTPOINT`: a read-only mount of SOURCE. Real files pass
//!   through. Each folder `P` has a `.@` link to `../.__duckeye/KEY`, the companions of P's
//!   entries; `.__duckeye/` at the root answers lookups and is not listed. The root's own
//!   companion is `.@/.@/`.
//! - Linked mode, `duckeyefs serve` and `duckeyefs link SRC`: one server per user at
//!   `$XDG_RUNTIME_DIR/duckeyefs` answers companion paths by absolute path, and `link` writes
//!   a real `.@` link in each folder of SRC to that folder's companions. The real files are
//!   not touched.
//!
//! In both, a companion answers reads by name:
//!
//! ```text
//! .@/server.go/README.md               what is here, with real paths
//! .@/server.go/outline.tsv             file kind level name start end lines words unit
//! .@/server.go/ast/fn/conn.serve       one function, with file line numbers
//! .@/install.md/doc/sec/options        one section
//! .@/sales.csv/data/col/region         one column, one value a line
//! .@/server.go/dynamic/text:timeout/hits  a query: one field:value term per path part
//! .@/server.go/bin/search timeout      the verb over dynamic/
//! .@/docs/                          a folder: the companions of the files in docs/
//! .@/docs/.@/outline.tsv               a folder table: every file under docs/
//! ```
//!
//! `find`, `grep -r`, `rg` and `tar` do not follow the `.@` links, so they see one link per
//! folder and build nothing. Each request runs on its own thread, and a file's views are built
//! outside the lock. Prototype limits, against the spec: the `sel:` term runs the duckeye CLI;
//! YAML and XLSX are read through a Python stand-in, because this container has no `yaml` or
//! `excel` DuckDB extension; the log reader is the spike's own line parser, not duck_hunt; a
//! subset of the formats in section 5. Tests: `./test.sh` (T1 to T9).

mod edit;
mod layout;

use duckdb::Connection;
use fuser::{
    FileAttr, FileType, Filesystem, MountOption, ReplyAttr, ReplyData, ReplyDirectory, ReplyEmpty, ReplyEntry, ReplyOpen, ReplyWrite, Request, TimeOrNow,
};
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// `--write`: which views take writes.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Write {
    Off,
    Edit,
    Views,
}

const TTL: Duration = Duration::from_secs(1);
const DOT: &str = ".@";
const HITS_MAX: usize = 60;
const BLOCK_MAX: usize = 600;
const LIST_MAX: usize = 30;
const STAND_IN: &str = include_str!("../tools/data_stand_in.py");

// ---------------------------------------------------------------------------------------
// Models

#[derive(Clone, Copy, PartialEq, Debug)]
enum Data {
    Csv,
    Parquet,
    Json,
    Yaml,
    Xlsx,
    /// D16 step 1 (spec 4.11): a database file, attached read-only.
    Duckdb,
    Sqlite,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Model {
    /// A document, read into blocks by this table function (markdown, or panduck's readers).
    Doc(&'static str),
    Ast(&'static str),
    Log,
    Data(Data),
}

const DOC_READERS: [(&str, &str); 6] = [
    (".md", "read_markdown_blocks"),
    (".markdown", "read_markdown_blocks"),
    (".docx", "read_docx_blocks"),
    (".odt", "read_odt_blocks"),
    (".epub", "read_epub_blocks"),
    (".rst", "read_rst_blocks"),
];

fn model_of(name: &str) -> Option<Model> {
    let l = name.to_ascii_lowercase();
    if l.starts_with('.') {
        return None;
    }
    if l.ends_with(".log") {
        return Some(Model::Log);
    }
    for (ext, d) in [
        (".csv", Data::Csv),
        (".tsv", Data::Csv),
        (".parquet", Data::Parquet),
        (".pq", Data::Parquet),
        (".json", Data::Json),
        (".jsonl", Data::Json),
        (".ndjson", Data::Json),
        (".yaml", Data::Yaml),
        (".yml", Data::Yaml),
        (".xlsx", Data::Xlsx),
        (".duckdb", Data::Duckdb),
        (".sqlite", Data::Sqlite),
        (".sqlite3", Data::Sqlite),
    ] {
        if l.ends_with(ext) {
            return Some(Model::Data(d));
        }
    }
    for (ext, reader) in DOC_READERS {
        if l.ends_with(ext) {
            return Some(Model::Doc(reader));
        }
    }
    let lang = duckeye_core::reader::language_of(name);
    duckeye_core::classes::definitions_sql(lang).map(|_| Model::Ast(lang))
}

/// A `-f` value (`log`, `log:FMT`, `doc:FMT`, `data:FMT`, `ast:LANG`) as a model: the value of
/// a pin in `.duckeye-formats` (D12, spec 4.7) or of an `as/` path (D11, spec 4.6).
fn model_of_fmt(v: &str) -> Result<Model, String> {
    let (fam, sub) = match v.split_once(':') {
        Some((f, s)) => (f.to_ascii_lowercase(), s.to_string()),
        None => (v.to_ascii_lowercase(), String::new()),
    };
    let subl = sub.to_ascii_lowercase();
    match fam.as_str() {
        "log" => Ok(Model::Log),
        "doc" => {
            let ext = match subl.as_str() {
                "" | "markdown" | "md" => ".md",
                "docx" | "odt" | "epub" | "rst" => return Ok(Model::Doc(DOC_READERS.iter().find(|(e, _)| e[1..] == subl).map(|(_, r)| *r).unwrap_or("read_markdown_blocks"))),
                _ => return Err(format!("doc:{sub}: duckeyefs reads doc as markdown, docx, odt, epub or rst")),
            };
            Ok(Model::Doc(DOC_READERS.iter().find(|(e, _)| *e == ext).map(|(_, r)| *r).unwrap_or("read_markdown_blocks")))
        }
        "data" => match subl.as_str() {
            "csv" | "tsv" => Ok(Model::Data(Data::Csv)),
            "parquet" | "pq" => Ok(Model::Data(Data::Parquet)),
            "json" | "jsonl" | "ndjson" => Ok(Model::Data(Data::Json)),
            "yaml" | "yml" => Ok(Model::Data(Data::Yaml)),
            "xlsx" => Ok(Model::Data(Data::Xlsx)),
            "duckdb" => Ok(Model::Data(Data::Duckdb)),
            "sqlite" | "sqlite3" => Ok(Model::Data(Data::Sqlite)),
            _ => Err(format!("data:{sub}: duckeyefs reads data as csv, tsv, parquet, json, jsonl, yaml, xlsx, duckdb or sqlite")),
        },
        "ast" => {
            if sub.is_empty() {
                return Err("ast needs a language: ast:LANG".into());
            }
            let by_ext = duckeye_core::reader::language_of(&format!("x.{sub}"));
            let lang: &'static str = if duckeye_core::classes::definitions_sql(by_ext).is_some() { by_ext } else { Box::leak(subl.clone().into_boxed_str()) };
            duckeye_core::classes::definitions_sql(lang).map(|_| Model::Ast(lang)).ok_or_else(|| format!("ast:{sub}: no definitions query for this language"))
        }
        _ => Err(format!("{v}: the families are log, doc, data and ast")),
    }
}

/// D12 (spec 4.7): the `-f` value pinned to `rel` (relative to `root`). The nearest
/// `.duckeye-formats` up the tree that has a matching line wins; in one file, the last
/// matching line wins. A pattern with no `/` matches the file name at any depth.
fn pin_of(root: &Path, rel: &Path) -> Option<String> {
    let name = rel.file_name()?.to_string_lossy().to_string();
    let mut dir = rel.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    loop {
        if let Some(t) = read_pins(&root.join(&dir).join(PIN_FILE)) {
            let sub = rel.strip_prefix(&dir).map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            let mut hit = None;
            for line in t.lines() {
                let l = line.trim();
                if l.is_empty() || l.starts_with('#') {
                    continue;
                }
                let mut it = l.split_whitespace();
                let (Some(pat), Some(val)) = (it.next(), it.next()) else { continue };
                let pat = pat.trim_start_matches("./");
                if glob(pat, &sub) || (!pat.contains('/') && glob(pat, &name)) {
                    hit = Some(val.to_string());
                }
            }
            if hit.is_some() {
                return hit;
            }
        }
        if dir.as_os_str().is_empty() {
            return None;
        }
        dir = dir.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    }
}

const PIN_FILE: &str = ".duckeye-formats";

/// A `.duckeye-formats` file's text, cached by its time and size, so a folder listing does
/// not read the same file once per entry. A change shows on the next lookup.
fn read_pins(f: &Path) -> Option<String> {
    use std::sync::{Mutex, OnceLock};
    type Cache = HashMap<PathBuf, ((i64, u64), String)>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let md = fs::metadata(f).ok()?;
    let st = stamp_of(&md);
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some((s, t)) = cache.lock().ok()?.get(f) {
        if *s == st {
            return Some(t.clone());
        }
    }
    let t = fs::read_to_string(f).ok()?;
    cache.lock().ok()?.insert(f.to_path_buf(), (st, t.clone()));
    Some(t)
}

/// The model of a file: its pin if it has one, else its extension (spec 4.7: a pin wins over
/// the extension). A pin that names no model still gives the file a companion, which shows
/// the error.
fn model_for(root: &Path, rel: &Path) -> Option<Result<Model, String>> {
    let name = rel.file_name()?.to_string_lossy().to_string();
    if name.starts_with('.') {
        return None;
    }
    match pin_of(root, rel) {
        Some(v) => Some(model_of_fmt(&v).map_err(|e| format!("pinned in {PIN_FILE}: {e}"))),
        None if name.to_ascii_lowercase().ends_with(".db") => db_kind(&root.join(rel)).map(|d| Ok(Model::Data(d))),
        None => model_of(&name).map(Ok),
    }
}

/// A `.db` file is data when its first bytes say SQLite or DuckDB (spec 4.11); otherwise it
/// has no companion.
fn db_kind(abs: &Path) -> Option<Data> {
    use std::io::Read;
    let mut b = [0u8; 16];
    fs::File::open(abs).ok()?.read_exact(&mut b).ok()?;
    if &b == b"SQLite format 3\0" {
        Some(Data::Sqlite)
    } else if &b[8..12] == b"DUCK" {
        Some(Data::Duckdb)
    } else {
        None
    }
}

fn model_name(m: Model) -> &'static str {
    match m {
        Model::Doc(_) => "doc",
        Model::Ast(_) => "ast",
        Model::Log => "log",
        Model::Data(_) => "data",
    }
}

// ---------------------------------------------------------------------------------------
// A companion's contents

/// One unit: a section, code block or table of a document; a definition in code; a column or
/// sheet of data. Its path is `MODEL/KIND/KEY`.
#[derive(Clone)]
struct Unit {
    kind: &'static str,
    key: String,
    /// The outline's `kind` column: heading, function, method, struct, column ...
    okind: String,
    level: i64,
    name: String,
    start: Option<i64>,
    end: Option<i64>,
    words: Option<i64>,
    parent: Option<usize>,
    /// In the outline (fields, code blocks and tables are not).
    listed: bool,
}

/// One searchable block: a paragraph or code fence of a document, a line of code, a log
/// entry, a row of data.
struct Block {
    unit: Option<usize>,
    start: Option<i64>,
    end: Option<i64>,
    text: String,
    /// Data rows and log entries: the cells.
    cells: Vec<String>,
}

struct Comp {
    stamp: (i64, u64),
    model: &'static str,
    /// Listed views, by path inside the companion.
    files: BTreeMap<String, Vec<u8>>,
    /// Views that answer a read by name but are not listed: formats, short keys, queries.
    hidden: BTreeMap<String, Vec<u8>>,
    units: Vec<Unit>,
    blocks: Vec<Block>,
    /// Data: the column names, for hits.
    cols: Vec<String>,
    /// Data: the FROM that reads the rows, and each sheet's FROM.
    from: String,
    sheets: Vec<(String, String)>,
    /// A folder's companion: its files with a model, relative to the source root.
    kids: Vec<PathBuf>,
    /// The source path, absolute.
    src: String,
    /// D13: symlinks at the companion's top, name to target (`sec` -> `doc/sec`).
    links: BTreeMap<String, String>,
    /// D12: the pin this companion was built with, so a changed pin rebuilds it.
    pin: Option<String>,
    /// D16: a database file's ATTACH options (`READ_ONLY` or `TYPE sqlite, READ_ONLY`).
    attach: Option<String>,
    /// `--write`: the views that take writes.
    writable: BTreeMap<String, edit::Span>,
}

impl Comp {
    fn new(model: &'static str, src: &str) -> Comp {
        Comp {
            stamp: (0, 0),
            model,
            files: BTreeMap::new(),
            hidden: BTreeMap::new(),
            units: Vec::new(),
            blocks: Vec::new(),
            cols: Vec::new(),
            from: String::new(),
            sheets: Vec::new(),
            kids: Vec::new(),
            src: src.to_string(),
            links: BTreeMap::new(),
            pin: None,
            attach: None,
            writable: BTreeMap::new(),
        }
    }
    fn unit_path(&self, i: usize) -> String {
        let u = &self.units[i];
        // D16: a database's schemas and objects sit straight under data/ (data/SCHEMA/OBJECT).
        if u.kind == "schema" || u.kind == "object" {
            return format!("{}/{}", self.model, u.key);
        }
        format!("{}/{}/{}", self.model, u.kind, u.key)
    }
    fn is_dir(&self, p: &str) -> bool {
        let pre = format!("{p}/");
        self.files.range(pre.clone()..).next().is_some_and(|(k, _)| k.starts_with(&pre))
    }
    fn children(&self, dir: &str) -> Vec<(String, bool)> {
        let pre = if dir.is_empty() { String::new() } else { format!("{dir}/") };
        let mut out: Vec<(String, bool)> = Vec::new();
        for k in self.files.keys() {
            let Some(rest) = k.strip_prefix(&pre) else { continue };
            let (name, is_dir) = match rest.split_once('/') {
                Some((n, _)) => (n, true),
                None => (rest, false),
            };
            if !out.iter().any(|(n, _)| n == name) {
                out.push((name.to_string(), is_dir));
            }
        }
        out
    }
    fn ancestors(&self, i: usize) -> Vec<usize> {
        let mut v = vec![i];
        let mut c = self.units[i].parent;
        while let Some(p) = c {
            v.push(p);
            c = self.units[p].parent;
        }
        v
    }
}

// ---------------------------------------------------------------------------------------
// Text helpers

fn es<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn lit(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o += "\\\"",
            '\\' => o += "\\\\",
            '\n' => o += "\\n",
            '\t' => o += "\\t",
            '\r' => o += "\\r",
            c if (c as u32) < 0x20 => o += &format!("\\u{:04x}", c as u32),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn tsv_cell(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r")
}

fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

type Rows = Vec<Vec<Option<String>>>;

fn render_tsv(cols: &[String], rows: &Rows) -> String {
    let mut s = cols.iter().map(|c| tsv_cell(c)).collect::<Vec<_>>().join("\t") + "\n";
    for r in rows {
        s += &(r.iter().map(|c| tsv_cell(c.as_deref().unwrap_or(""))).collect::<Vec<_>>().join("\t") + "\n");
    }
    s
}
fn render_csv(cols: &[String], rows: &Rows) -> String {
    let mut s = cols.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(",") + "\n";
    for r in rows {
        s += &(r.iter().map(|c| csv_cell(c.as_deref().unwrap_or(""))).collect::<Vec<_>>().join(",") + "\n");
    }
    s
}
fn render_md(cols: &[String], rows: &Rows) -> String {
    let mut s = format!("| {} |\n", cols.iter().map(|c| md_cell(c)).collect::<Vec<_>>().join(" | "));
    s += &format!("|{}\n", "---|".repeat(cols.len().max(1)));
    for r in rows {
        s += &format!("| {} |\n", r.iter().map(|c| md_cell(c.as_deref().unwrap_or(""))).collect::<Vec<_>>().join(" | "));
    }
    s
}
/// JSON Lines with every value a string (or null).
fn render_jsonl(cols: &[String], rows: &Rows) -> String {
    let mut s = String::new();
    for r in rows {
        let f: Vec<String> = cols
            .iter()
            .zip(r)
            .map(|(k, v)| format!("{}:{}", json_str(k), v.as_deref().map(json_str).unwrap_or_else(|| "null".into())))
            .collect();
        s += &format!("{{{}}}\n", f.join(","));
    }
    s
}

/// Put a table's views: `name` listed as the bare TSV when `bare` is set, else `name.tsv`
/// listed; `.json`, `.md` (and `.csv` if asked) by name.
fn put_table(c: &mut Comp, name: &str, cols: &[String], rows: &Rows, bare: bool, csv: bool) {
    let tsv = render_tsv(cols, rows);
    if bare {
        c.files.insert(name.to_string(), tsv.clone().into_bytes());
        c.hidden.insert(format!("{name}.tsv"), tsv.into_bytes());
    } else {
        c.files.insert(format!("{name}.tsv"), tsv.into_bytes());
    }
    c.hidden.insert(format!("{name}.json"), render_jsonl(cols, rows).into_bytes());
    c.hidden.insert(format!("{name}.md"), render_md(cols, rows).into_bytes());
    if csv {
        c.hidden.insert(format!("{name}.csv"), render_csv(cols, rows).into_bytes());
    }
}

/// D14 (spec 4.9): put a `row` column first, numbering rows from 1. A table that already has
/// a column named `row` gets `_row`.
fn numbered_rows(cols: &[String], rows: &Rows) -> (Vec<String>, Rows) {
    let name = if cols.iter().any(|c| c == "row") { "_row" } else { "row" };
    let mut nc = vec![name.to_string()];
    nc.extend(cols.iter().cloned());
    let nr = rows
        .iter()
        .enumerate()
        .map(|(n, r)| {
            let mut v = vec![Some((n + 1).to_string())];
            v.extend(r.iter().cloned());
            v
        })
        .collect();
    (nc, nr)
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn opt(n: Option<i64>) -> Option<String> {
    n.map(|n| n.to_string())
}

/// Run a query, every column as text.
fn query(db: &Connection, sql: &str) -> Result<(Vec<String>, Rows), String> {
    let mut st = db.prepare(sql).map_err(es)?;
    let mut rows = st.query([]).map_err(es)?;
    let cols = rows.as_ref().map(|s| s.column_names()).unwrap_or_default();
    let n = cols.len();
    let mut out = Vec::new();
    while let Some(r) = rows.next().map_err(es)? {
        let mut v = Vec::with_capacity(n);
        for i in 0..n {
            v.push(r.get::<_, Option<String>>(i).map_err(es)?);
        }
        out.push(v);
    }
    Ok((cols, out))
}

fn slug(title: &str) -> String {
    let mut s = String::new();
    for c in title.chars().flat_map(|c| c.to_lowercase()) {
        if c.is_alphanumeric() {
            s.push(c);
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
    }
    let s: String = s.trim_end_matches('-').chars().take(48).collect();
    let s = s.trim_end_matches('-').to_string();
    if s.is_empty() { "section".into() } else { s }
}

fn unique(name: String, used: &mut HashMap<String, u32>) -> String {
    let n = used.entry(name.clone()).or_insert(0);
    *n += 1;
    if *n == 1 { name } else { format!("{name}~{n}") }
}

/// Escape a column or sheet name for one path part: `/` is `%2F`, `%` is `%25`.
fn pct(s: &str) -> String {
    s.replace('%', "%25").replace('/', "%2F")
}
fn unpct(s: &str) -> String {
    s.replace("%2F", "/").replace("%2f", "/").replace("%25", "%")
}

fn numbered(lines: &[&str], a: usize, z: usize) -> String {
    let mut s = String::new();
    for n in a.max(1)..=z.min(lines.len()) {
        s += &format!("{n:>6}\t{}\n", lines.get(n - 1).unwrap_or(&""));
    }
    s
}

fn clip(t: &str) -> String {
    if t.chars().count() > BLOCK_MAX {
        t.chars().take(BLOCK_MAX).collect::<String>() + " ..."
    } else {
        t.to_string()
    }
}

/// `*` and `?` glob, case ignored.
fn glob(pat: &str, s: &str) -> bool {
    fn go(p: &[char], s: &[char]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some('*'), _) => go(&p[1..], s) || (!s.is_empty() && go(p, &s[1..])),
            (Some('?'), Some(_)) => go(&p[1..], &s[1..]),
            (Some(a), Some(b)) if a == b => go(&p[1..], &s[1..]),
            _ => false,
        }
    }
    let p: Vec<char> = pat.to_lowercase().chars().collect();
    let s: Vec<char> = s.to_lowercase().chars().collect();
    go(&p, &s)
}

fn lang_ext(lang: &str) -> Option<&'static str> {
    Some(match lang.to_ascii_lowercase().as_str() {
        "sh" | "bash" | "shell" | "console" | "zsh" => ".sh",
        "python" | "py" => ".py",
        "rust" | "rs" => ".rs",
        "go" | "golang" => ".go",
        "js" | "javascript" => ".js",
        "ts" | "typescript" => ".ts",
        "sql" => ".sql",
        "json" => ".json",
        "yaml" | "yml" => ".yaml",
        "toml" => ".toml",
        "c" => ".c",
        "cpp" | "c++" => ".cpp",
        "java" => ".java",
        "html" => ".html",
        _ => return None,
    })
}

fn file_name(p: &str) -> String {
    Path::new(p).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

// ---------------------------------------------------------------------------------------
// Outline

const OUTLINE_COLS: [&str; 9] = ["file", "kind", "level", "name", "start", "end", "lines", "words_incl_subsections", "unit"];

fn outline_row(c: &Comp, i: usize, file: &str) -> Vec<Option<String>> {
    let u = &c.units[i];
    let lines = match (u.start, u.end) {
        (Some(a), Some(z)) => Some((z - a + 1).to_string()),
        _ => None,
    };
    vec![
        Some(file.to_string()),
        Some(u.okind.clone()),
        Some(u.level.to_string()),
        Some(u.name.clone()),
        opt(u.start),
        opt(u.end),
        lines,
        opt(u.words),
        Some(c.unit_path(i)),
    ]
}

fn outline_rows(c: &Comp, file: &str) -> Rows {
    if c.model == "data" {
        if let Some(b) = c.hidden.get("_outline_order") {
            return String::from_utf8_lossy(b).split(',').filter_map(|s| s.parse().ok()).map(|i| outline_row(c, i, file)).collect();
        }
    }
    (0..c.units.len()).filter(|&i| c.units[i].listed).map(|i| outline_row(c, i, file)).collect()
}

fn outline_md(rows: &Rows) -> String {
    let mut s = String::new();
    let mut last_file = None;
    for r in rows {
        let file = r[0].clone().unwrap_or_default();
        if last_file.as_ref() != Some(&file) {
            s += &format!("{file}\n");
            last_file = Some(file);
        }
        let lvl: usize = r[2].as_deref().unwrap_or("1").parse().unwrap_or(1);
        let range = match (&r[4], &r[5]) {
            (Some(a), Some(z)) => format!(" L{a}-{z}"),
            _ => String::new(),
        };
        s += &format!(
            "{}- {} {}{range} → {}\n",
            "  ".repeat(lvl),
            r[1].as_deref().unwrap_or(""),
            r[3].as_deref().unwrap_or(""),
            r[8].as_deref().unwrap_or("")
        );
    }
    if s.is_empty() { "(no units)\n".into() } else { s }
}

fn put_outline(c: &mut Comp, rows: &Rows) {
    let cols = strs(&OUTLINE_COLS);
    c.files.insert("outline.tsv".into(), render_tsv(&cols, rows).into_bytes());
    c.hidden.insert("outline.json".into(), render_jsonl(&cols, rows).into_bytes());
    c.hidden.insert("outline.md".into(), outline_md(rows).into_bytes());
}

// ---------------------------------------------------------------------------------------
// doc

const SECTIONS_SQL: &str = "\
WITH d AS MATERIALIZED (SELECT duck_blocks_reorder(list(b)) AS blocks FROM READER(?) b), \
t AS (SELECT row_number() OVER (ORDER BY r.element_order) AS n, r.title, r.level, r.element_order \
      FROM d, duck_blocks_toc_rows(d.blocks) r), \
s AS (SELECT t.*, (SELECT min(u.element_order) FROM t u WHERE u.element_order > t.element_order AND u.level <= t.level) AS stop FROM t) \
SELECT s.n, s.title, s.level::INTEGER, s.element_order::BIGINT, \
       duck_blocks_to_md(list_filter(d.blocks, lambda x: x.element_order >= s.element_order AND (s.stop IS NULL OR x.element_order < s.stop))) \
FROM s, d ORDER BY n";

const WHOLE_SQL: &str = "SELECT duck_blocks_to_md(list(b)) FROM READER(?) b";
/// D14 (spec 4.9): block numbers for a document with no source lines. Each block that holds
/// text is numbered from 1 in document order, as `duckeye -n` numbers it; a container (a
/// list, an EPUB section) holds no text and takes no number.
const BLOCK_NUMS_SQL: &str = "SELECT element_order::BIGINT, CASE WHEN kind = 'block' AND content IS NOT NULL \
THEN count(*) FILTER (WHERE kind = 'block' AND content IS NOT NULL) OVER (ORDER BY element_order) END::BIGINT \
FROM READER(?) ORDER BY element_order";
/// The same blocks as markdown with each number written as `¶N`, as `duckeye -n -t md` writes
/// it: in front of a paragraph's, heading's or list item's text, else as a paragraph of its own
/// before the block. NUMS is a MAP literal from element_order to block number (from
/// BLOCK_NUMS_SQL: a window here, under a later list(), MEASURED gives NULL lists), and RANGES a
/// VALUES list of (view, first element_order, stop or -1). DOCX and ODT drop the Word style
/// class, as the CLI's -t md does.
const MARKED_SQL: &str = "WITH r AS (SELECT kind, element_type, content, level, encoding, \
  CASE WHEN DROPCLASS THEN map_from_entries(list_filter(map_entries(attributes), lambda e: e.key <> 'class')) ELSE attributes END AS attributes, \
  element_order, (NUMS)[element_order] AS n FROM READER(?)), \
u AS (SELECT element_order AS eo, 0 AS j, kind, 'paragraph' AS element_type, '¶' || n AS content, level, 'text' AS encoding, \
        map_from_entries([]::STRUCT(key VARCHAR, value VARCHAR)[]) AS attributes, element_order FROM r \
      WHERE n IS NOT NULL AND NOT (encoding = 'text' AND element_type IN ('paragraph', 'heading', 'list_item')) \
      UNION ALL \
      SELECT element_order, 1, kind, element_type, CASE WHEN n IS NOT NULL AND encoding = 'text' \
        AND element_type IN ('paragraph', 'heading', 'list_item') THEN '¶' || n || ' ' || content ELSE content END, \
        level, encoding, attributes, element_order FROM r), \
d AS MATERIALIZED (SELECT list({'kind': kind, 'element_type': element_type, 'content': content, 'level': level, \
  'encoding': encoding, 'attributes': attributes, 'element_order': element_order} ORDER BY eo, j) AS blocks FROM u), \
g(i, a, z) AS (VALUES RANGES) \
SELECT g.i::BIGINT, duck_blocks_to_md(list_filter(d.blocks, lambda x: x.element_order >= g.a AND (g.z < 0 OR x.element_order < g.z))) \
FROM g, d ORDER BY g.i";
/// The bodies of panduck's `links` and `images` views (panduck 0.15 SQL; 0.17 reads the same
/// rows through `doc_links` and `doc_images`), over a CTE `b` of the reader's rows. The test
/// `markdown_direct_views_match_panduck` compares their rows with the views' rows.
/// A link with nested inline text (`[**bold** link](z)`) has no content of its own: its text is
/// the content of the rows below it (deeper level, up to the next row of its level or less),
/// joined, as panduck 0.17's `doc_links` gives it. Image rows add nothing (a badge link has no
/// text). One pass: `g` is the last link row before each row, and a row belongs to that link
/// while the least level seen since the link stays deeper than the link's own.
const LINKS_DIRECT: &str = "SELECT COALESCE(l.content, a.t) AS text, l.attributes['href'] AS address, l.attributes['title'] AS title \
FROM b l LEFT JOIN (SELECT g, string_agg(content, '' ORDER BY element_order) AS t FROM (\
SELECT g, element_order, content, element_type, first_value(level) OVER w AS ll, \
min(CASE WHEN element_order > g THEN level END) OVER w AS m FROM (\
SELECT element_order, content, element_type, level, \
last_value(CASE WHEN element_type = 'link' THEN element_order END IGNORE NULLS) OVER (ORDER BY element_order) AS g FROM b) \
WHERE g IS NOT NULL WINDOW w AS (PARTITION BY g ORDER BY element_order)) \
WHERE element_order > g AND m > ll AND element_type <> 'image' GROUP BY g) a ON a.g = l.element_order \
WHERE l.element_type = 'link' ORDER BY l.element_order";
const IMAGES_DIRECT: &str = "SELECT content AS alt, attributes['src'] AS address, attributes['title'] AS title \
FROM b WHERE element_type = 'image' ORDER BY element_order";
/// Panduck 0.17 gives metadata rows for a markdown file only when its first line is `---`: not
/// for `+++` front matter, a leading blank line, or a `---` rule in the body (the test checks).
/// A UTF-8 BOM before the `---` does not count against it: panduck reads past it.
fn has_front_matter(lines: &[&str]) -> bool {
    lines.first().is_some_and(|l| l.trim_start_matches('\u{FEFF}').trim_end() == "---")
}
const CODE_SQL: &str = "SELECT element_order::BIGINT, coalesce(attributes['language'], ''), content FROM READER(?) \
WHERE kind = 'block' AND element_type = 'code' ORDER BY element_order";

fn anchor(md: &str) -> Option<String> {
    let first = md.lines().find(|l| !l.trim().is_empty())?;
    let i = first.find("{#")? + 2;
    let id: String = first[i..].chars().take_while(|c| *c != '}' && !c.is_whitespace()).collect();
    if id.is_empty() { None } else { Some(id) }
}

fn bare_title(t: &str) -> &str {
    t.split(" {").next().unwrap_or(t).trim()
}

/// ATX headings and code fences of a markdown source: (line, level, text) and (open, close).
fn scan_md(lines: &[&str]) -> (Vec<(usize, i64, String)>, Vec<(usize, usize)>) {
    let mut heads = Vec::new();
    let mut fences = Vec::new();
    let mut open: Option<(usize, String)> = None;
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim_start();
        let fence = if t.starts_with("```") { Some('`') } else if t.starts_with("~~~") { Some('~') } else { None };
        if let Some((a, mark)) = &open {
            let ch = mark.chars().next().unwrap();
            if t.starts_with(mark.as_str()) && t.trim_start_matches(ch).trim().is_empty() {
                fences.push((*a, i + 1));
                open = None;
            }
            continue;
        }
        if let Some(f) = fence {
            let n = t.chars().take_while(|c| *c == f).count();
            open = Some((i + 1, f.to_string().repeat(n)));
            continue;
        }
        if l.starts_with('#') {
            let lvl = l.chars().take_while(|c| *c == '#').count();
            if lvl <= 6 && l[lvl..].starts_with([' ', '\t']) {
                let text = l[lvl..].trim().trim_end_matches('#').trim();
                heads.push((i + 1, lvl as i64, bare_title(text).to_string()));
            }
        }
    }
    if let Some((a, _)) = open {
        fences.push((a, lines.len()));
    }
    (heads, fences)
}

/// Pipe tables of a markdown source, outside code fences: the line of each table's header
/// row (its first data row is two lines on). A header is a line with a `|` whose next line
/// is a delimiter row (`|---|:--:|`).
fn md_tables(lines: &[&str], fences: &[(usize, usize)]) -> Vec<usize> {
    let fenced = |n: usize| fences.iter().any(|f| f.0 <= n && n <= f.1);
    let delim = |l: &str| {
        let t = l.trim().trim_matches('|');
        !t.is_empty() && t.contains('-') && t.split('|').all(|c| {
            let c = c.trim().trim_start_matches(':').trim_end_matches(':');
            !c.is_empty() && c.chars().all(|ch| ch == '-')
        })
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < lines.len() {
        let n = i + 1;
        if !fenced(n) && lines[i].contains('|') && delim(lines[i + 1]) && (i == 0 || lines[i - 1].trim().is_empty() || !lines[i - 1].contains('|')) {
            out.push(n);
            i += 2;
            while i < lines.len() && lines[i].contains('|') && !lines[i].trim().is_empty() {
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    out
}

/// The markdown reader refuses a file whose name does not end in `.md` or `.markdown`, so a
/// file read as markdown under another name (`as/doc/fmt/markdown/`, a `doc:markdown` pin) is
/// read through a `doc.md` link to it in the cache.
fn md_name(path: &str) -> Result<String, String> {
    let l = path.to_ascii_lowercase();
    if l.ends_with(".md") || l.ends_with(".markdown") {
        return Ok(path.to_string());
    }
    let dir = cache_dir(path)?;
    let link = dir.join("doc.md");
    link_to(&link, &fs::canonicalize(path).map_err(es)?).map_err(es)?;
    Ok(link.to_string_lossy().into_owned())
}

/// Make `link` a link to `target`, with no moment when it is missing or wrong: a new link
/// under a name of its own is renamed over it, so builds of one file at once all read it.
fn link_to(link: &Path, target: &Path) -> std::io::Result<()> {
    if fs::read_link(link).ok().as_deref() == Some(target) {
        return Ok(());
    }
    let n = ATTACH_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = link.with_extension(format!("tmp{}-{n}", std::process::id()));
    std::os::unix::fs::symlink(target, &tmp)?;
    fs::rename(&tmp, link).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// panduck's ATTACH reads its path as a glob, so a name with `*`, `?` or `[` would also read
/// the files that it matches. Such a file is attached through a plain-named link to it in the
/// cache (as `md_name` does for another extension), or not at all if the link cannot be made.
/// The link keeps the file's own extension, as panduck picks its reader by it; an extension
/// with a glob character in it, or none, gives `.md`. Any other name is attached as it is.
fn attach_name_in(tmp: &Path, path: &str) -> Option<String> {
    if !path.contains(['*', '?', '[']) {
        return Some(path.to_string());
    }
    // No link, no ATTACH: never the raw name, which panduck would read as a glob.
    let dir = cache_dir_in(tmp, path).ok()?;
    let ext = Path::new(path).extension().and_then(|e| e.to_str()).filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or("md");
    let link = dir.join(format!("attach.{ext}"));
    link_to(&link, &fs::canonicalize(path).ok()?).ok()?;
    Some(link.to_string_lossy().into_owned())
}

fn attach_name(path: &str) -> Option<String> {
    attach_name_in(&std::env::temp_dir(), path)
}

/// Every build attaches its file under a name of its own: all connections of the server share
/// one database, so a fixed name would be another build's attachment.
static ATTACH_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn build_doc(db: &Connection, reader: &str, path: &str) -> Result<Comp, String> {
    let mut c = Comp::new("doc", path);
    let rd = if reader == "read_markdown_blocks" { md_name(path)? } else { path.to_string() };
    let rd = rd.as_str();
    let rows: Vec<(i64, String, i32, i64, Option<String>)> = {
        let mut st = db.prepare_cached(&SECTIONS_SQL.replace("READER", reader)).map_err(es)?;
        let r = st
            .query_map([rd], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .map_err(es)?
            .collect::<Result<_, _>>()
            .map_err(es)?;
        r
    };
    let lined = reader == "read_markdown_blocks";
    let text = if lined { fs::read_to_string(path).map_err(es)? } else { String::new() };
    let lines: Vec<&str> = text.lines().collect();
    let (heads, fences) = if lined { scan_md(&lines) } else { (Vec::new(), Vec::new()) };
    // D14 (spec 4.9): with no source lines, a section's start and end are block numbers.
    let bnums: Vec<(i64, Option<i64>)> = if lined {
        Vec::new()
    } else {
        let mut st = db.prepare_cached(&BLOCK_NUMS_SQL.replace("READER", reader)).map_err(es)?;
        let r = st.query_map([rd], |r| Ok((r.get(0)?, r.get(1)?))).map_err(es)?.collect::<Result<_, _>>().map_err(es)?;
        r
    };
    // Each section's stop: the element_order of the next heading at its level or above.
    let stops: Vec<Option<i64>> = (0..rows.len())
        .map(|k| rows[k + 1..].iter().find(|r| r.2 <= rows[k].2).map(|r| r.3))
        .collect();

    // Keys: the {#id}, else the slug; a key used twice takes its parent's key in front.
    let base = |title: &str, md: &str| anchor(md).unwrap_or_else(|| slug(bare_title(title)));
    let mut count: HashMap<String, u32> = HashMap::new();
    for (_, title, _, _, md) in &rows {
        *count.entry(base(title, md.as_deref().unwrap_or(""))).or_insert(0) += 1;
    }
    let mut used = HashMap::new();
    let mut stack: Vec<(i32, usize)> = Vec::new();
    let mut hpos = 0usize;
    let mut sec_orders: Vec<(i64, usize)> = Vec::new();
    let mut sec_md: Vec<String> = Vec::new();
    for (ri, (_, title, level, eo, md)) in rows.into_iter().enumerate() {
        let md = md.unwrap_or_default();
        let b = base(&title, &md);
        while stack.last().is_some_and(|(l, _)| *l >= level) {
            stack.pop();
        }
        let parent = stack.last().map(|(_, i)| *i);
        let key = match parent {
            Some(p) if count.get(&b).copied().unwrap_or(0) > 1 => format!("{}.{b}", c.units[p].key),
            _ => b,
        };
        let key = unique(key, &mut used);
        let t = bare_title(&title).to_string();
        // Source lines: the next ATX heading with this title.
        let (mut start, mut end) = (None, None);
        if lined {
            let want = slug(&t);
            if let Some(k) = (hpos..heads.len()).find(|&k| slug(&heads[k].2) == want) {
                let lv = heads[k].1;
                let stop = heads[k + 1..].iter().find(|h| h.1 <= lv).map(|h| h.0 - 1).unwrap_or(lines.len());
                let mut z = stop;
                while z > heads[k].0 && lines[z - 1].trim().is_empty() {
                    z -= 1;
                }
                start = Some(heads[k].0 as i64);
                end = Some(z as i64);
                hpos = k + 1;
            }
        } else {
            let inside = bnums.iter().filter(|(o, _)| *o >= eo && stops[ri].is_none_or(|z| *o < z));
            let ns: Vec<i64> = inside.filter_map(|(_, n)| *n).collect();
            start = ns.first().copied();
            end = ns.last().copied();
        }
        c.units.push(Unit {
            kind: "sec",
            key,
            okind: "heading".into(),
            level: level as i64,
            name: t,
            start,
            end,
            words: Some(md.split_whitespace().count() as i64),
            parent,
            listed: true,
        });
        let i = c.units.len() - 1;
        stack.push((level, i));
        sec_orders.push((eo, i));
        sec_md.push(md);
    }
    // With no source lines, the bare views carry block numbers: view 0 is the whole
    // document (doc/lines), view k + 1 the k-th section.
    let mut marked: HashMap<i64, String> = HashMap::new();
    if !lined && bnums.iter().any(|(_, n)| n.is_some()) {
        let mut ranges = vec!["(0, -1, -1)".to_string()];
        for (k, (eo, _)) in sec_orders.iter().enumerate() {
            let z = stops.get(k).copied().flatten().unwrap_or(-1);
            ranges.push(format!("({}, {eo}, {z})", k + 1));
        }
        let nums = bnums.iter().filter_map(|(o, n)| n.map(|n| format!("{o}: {n}"))).collect::<Vec<_>>().join(", ");
        let drop = matches!(reader, "read_docx_blocks" | "read_odt_blocks");
        let sql = MARKED_SQL
            .replace("READER", reader)
            .replace("NUMS", &format!("MAP {{{nums}}}"))
            .replace("DROPCLASS", if drop { "true" } else { "false" })
            .replace("RANGES", &ranges.join(", "));
        let mut st = db.prepare(&sql).map_err(es)?;
        let r: Vec<(i64, Option<String>)> = st.query_map([rd], |r| Ok((r.get(0)?, r.get(1)?))).map_err(es)?.collect::<Result<_, _>>().map_err(es)?;
        for (i, m) in r {
            marked.insert(i, m.unwrap_or_default());
        }
    }
    // Section views.
    for (k, (_, i)) in sec_orders.iter().enumerate() {
        let u = c.units[*i].clone();
        let p = format!("doc/sec/{}", u.key);
        let bare = match (u.start, u.end, lined) {
            (Some(a), Some(z), true) => numbered(&lines, a as usize, z as usize),
            _ => marked.get(&(k as i64 + 1)).cloned().unwrap_or_else(|| sec_md[k].clone()),
        };
        c.files.insert(p.clone(), bare.into_bytes());
        c.hidden.insert(format!("{p}.md"), sec_md[k].clone().into_bytes());
        c.hidden.insert(
            format!("{p}.json"),
            format!(
                "{{\"key\":{},\"level\":{},\"title\":{},\"start\":{},\"end\":{},\"text\":{}}}\n",
                json_str(&u.key),
                u.level,
                json_str(&u.name),
                u.start.map_or("null".into(), |n| n.to_string()),
                u.end.map_or("null".into(), |n| n.to_string()),
                json_str(&sec_md[k])
            )
            .into_bytes(),
        );
    }
    let sec_of = |eo: i64| sec_orders.iter().rev().find(|(o, _)| *o <= eo).map(|(_, i)| *i);
    // Code blocks.
    let code: Vec<(i64, String, String)> = {
        let mut st = db.prepare_cached(&CODE_SQL.replace("READER", reader)).map_err(es)?;
        let r = st
            .query_map([rd], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<String>>(2)?.unwrap_or_default())))
            .map_err(es)?
            .collect::<Result<_, _>>()
            .map_err(es)?;
        r
    };
    let fences_match = lined && fences.len() == code.len();
    let mut cused = HashMap::new();
    for (n, (eo, lang, body)) in code.iter().enumerate() {
        let sec = sec_of(*eo);
        let base = sec.map(|i| c.units[i].key.clone()).unwrap_or_else(|| "_top".into());
        let key = unique(base, &mut cused);
        let (start, end) = if fences_match { (Some(fences[n].0 as i64), Some(fences[n].1 as i64)) } else { (None, None) };
        let p = format!("doc/code/{key}");
        let bare = match (start, end) {
            (Some(a), Some(z)) if z > a + 1 => numbered(&lines, a as usize + 1, z as usize - 1),
            _ => body.clone(),
        };
        c.files.insert(p.clone(), bare.into_bytes());
        let raw = if body.ends_with('\n') { body.clone() } else { format!("{body}\n") };
        c.hidden.insert(format!("{p}.md"), format!("```{lang}\n{raw}```\n").into_bytes());
        c.hidden.insert(
            format!("{p}.json"),
            format!(
                "{{\"key\":{},\"language\":{},\"start\":{},\"end\":{},\"text\":{}}}\n",
                json_str(&key),
                json_str(lang),
                start.map_or("null".into(), |n| n.to_string()),
                end.map_or("null".into(), |n| n.to_string()),
                json_str(body)
            )
            .into_bytes(),
        );
        if let Some(x) = lang_ext(lang) {
            c.hidden.insert(format!("{p}{x}"), raw.clone().into_bytes());
        }
        c.units.push(Unit {
            kind: "code",
            key,
            okind: "code".into(),
            level: 0,
            name: lang.clone(),
            start,
            end,
            words: None,
            parent: sec,
            listed: false,
        });
    }
    // Tables, links, images, metadata: panduck's ATTACH views. Only the tables of a Markdown
    // file need the ATTACH: its links, images and metadata are read from the reader itself.
    let an = format!("dkf_doc{}", ATTACH_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let attached = attach_name(rd).is_some_and(|a| db.execute_batch(&format!("ATTACH {} AS {an} (TYPE panduck, READ_ONLY)", lit(&a))).is_ok());
    if !attached && rd.contains(['*', '?', '[']) {
        let why = cache_dir(rd).err().unwrap_or_else(|| "the link to the file could not be made".into());
        c.files.insert("doc/error.txt".into(), if lined { format!("tables are not read: {why}\n") } else { format!("tables, links, images and metadata are not read: {why}\n") }.into_bytes());
    }
    if attached || lined {
        // Not attached: the name is not ours, so no query on it and no DETACH.
        let tabs = if attached { query(db, &format!("SELECT view, coalesce(title, ''), element_order::VARCHAR FROM {an}.tables ORDER BY n")).map(|r| r.1).unwrap_or_default() } else { Vec::new() };
        // D14: a table's rows carry their source lines in `.json` when the file has lines and
        // its pipe tables match panduck's tables one for one.
        let theads = if lined { md_tables(&lines, &fences) } else { Vec::new() };
        let tlines = theads.len() == tabs.len();
        for (tn, t) in tabs.into_iter().enumerate() {
            let view = t[0].clone().unwrap_or_default();
            let eo: i64 = t[2].as_deref().unwrap_or("0").parse().unwrap_or(0);
            if let Ok((cols, rows)) = query(db, &format!("SELECT COLUMNS(*)::VARCHAR FROM {an}.\"{}\"", view.replace('"', "\"\""))) {
                // D14 (spec 4.9): a `row` column first, from 1.
                let (ncols, nrows) = numbered_rows(&cols, &rows);
                let p = format!("doc/table/{view}");
                put_table(&mut c, &p, &ncols, &nrows, true, true);
                if tlines {
                    let head = theads[tn];
                    let mut jc = ncols.clone();
                    jc.push(if ncols.iter().any(|c| c == "line") { "_line".into() } else { "line".into() });
                    let jr: Rows = nrows
                        .iter()
                        .enumerate()
                        .map(|(n, r)| {
                            let mut v = r.clone();
                            v.push(Some((head + 2 + n).to_string()));
                            v
                        })
                        .collect();
                    c.hidden.insert(format!("{p}.json"), render_jsonl(&jc, &jr).into_bytes());
                }
                c.units.push(Unit {
                    kind: "table",
                    key: view.clone(),
                    okind: "table".into(),
                    level: 0,
                    name: t[1].clone().unwrap_or_default(),
                    start: None,
                    end: None,
                    words: Some(rows.len() as i64),
                    parent: sec_of(eo),
                    listed: false,
                });
            }
        }
        // Each panduck view costs about 60 ms on its own, whatever the file. For markdown,
        // panduck reads the file with `read_markdown_blocks`, so these three are the views'
        // own queries over that reader, at 2 ms. Other formats keep the panduck views.
        let side = if lined { Some(format!("WITH b AS (SELECT * FROM read_markdown_blocks({})) ", lit(rd))) } else { None };
        for (name, view, direct) in [
            ("links", "SELECT text, address, title FROM dkf_doc.links ORDER BY element_order", LINKS_DIRECT),
            ("images", "SELECT alt, address, title FROM dkf_doc.images ORDER BY element_order", IMAGES_DIRECT),
            ("metadata", "SELECT key, value FROM dkf_doc.metadata", ""),
        ] {
            // Metadata has no direct query: panduck's view is a table function that costs about
            // 150 ms, so a markdown file without front matter (no rows) does not run it.
            if lined && name == "metadata" && !(attached && has_front_matter(&lines)) {
                continue;
            }
            let sql = match &side {
                Some(w) if name != "metadata" => format!("{w}{direct}"),
                _ => view.replace("dkf_doc", &an),
            };
            if let Ok((cols, rows)) = query(db, &sql) {
                if !rows.is_empty() {
                    put_table(&mut c, &format!("doc/{name}"), &cols, &rows, false, false);
                }
            }
        }
        if attached {
            let _ = db.execute_batch(&format!("DETACH {an}"));
        }
    }
    let whole: Option<String> =
        db.prepare_cached(&WHOLE_SQL.replace("READER", reader)).and_then(|mut s| s.query_row([rd], |r| r.get(0))).map_err(es)?;
    c.files.insert("doc.md".into(), whole.unwrap_or_default().into_bytes());
    // D14 (spec 4.9): the whole file by its lines, numbered like cat -n, the bytes of
    // `duckeye -n FILE`. A bare `doc` cannot sit beside the `doc/` folder, so it is `doc/lines`.
    if lined {
        c.files.insert("doc/lines".into(), numbered(&lines, 1, lines.len()).into_bytes());
    } else if let Some(m) = marked.get(&0) {
        // No source lines: the whole document by its blocks, as `duckeye -n -t md FILE`.
        c.files.insert("doc/lines".into(), m.clone().into_bytes());
    }

    // Blocks for search.
    if lined {
        let code_at = |n: usize| -> Option<usize> {
            c.units.iter().position(|u| u.kind == "code" && u.start.is_some_and(|a| a as usize <= n) && u.end.is_some_and(|z| n <= z as usize))
        };
        let sec_at = |n: usize| -> Option<usize> {
            let mut best: Option<usize> = None;
            for (i, u) in c.units.iter().enumerate() {
                if u.kind == "sec" && u.start.is_some_and(|a| a as usize <= n) && best.is_none_or(|b| c.units[b].start < u.start) {
                    best = Some(i);
                }
            }
            best
        };
        let mut spans = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            let n = i + 1;
            if let Some(f) = fences.iter().find(|f| f.0 == n) {
                spans.push((n, f.1));
                i = f.1;
                continue;
            }
            if lines[i].trim().is_empty() {
                i += 1;
                continue;
            }
            if heads.iter().any(|h| h.0 == n) {
                spans.push((n, n));
                i += 1;
                continue;
            }
            let mut z = n;
            while z < lines.len() && !lines[z].trim().is_empty() && !heads.iter().any(|h| h.0 == z + 1) && !fences.iter().any(|f| f.0 == z + 1) {
                z += 1;
            }
            spans.push((n, z));
            i = z;
        }
        let mut blocks = Vec::new();
        for (a, z) in spans {
            blocks.push(Block { unit: code_at(a).or_else(|| sec_at(a)), start: Some(a as i64), end: Some(z as i64), text: lines[a - 1..z].join("\n"), cells: vec![] });
        }
        c.blocks = blocks;
    } else {
        for (k, (_, i)) in sec_orders.iter().enumerate() {
            let mut seen = false;
            for chunk in sec_md[k].split("\n\n") {
                let t = chunk.trim();
                if t.is_empty() {
                    continue;
                }
                if t.starts_with('#') {
                    if seen {
                        break;
                    }
                    seen = true;
                }
                c.blocks.push(Block { unit: Some(*i), start: None, end: None, text: t.to_string(), cells: Vec::new() });
            }
        }
    }
    let rows = outline_rows(&c, &file_name(path));
    put_outline(&mut c, &rows);
    Ok(c)
}

// ---------------------------------------------------------------------------------------
// ast

/// duckeye-core's definitions rule (classes::definitions_cte), with the semantic type kept.
/// Over `dkf_ast`, the temporary table `build_ast` fills: one parse serves every query.
fn defs_sql() -> String {
    String::from(
        "WITH a AS (SELECT * FROM dkf_ast), \
     d0 AS (SELECT node_id, parent_id, descendant_count, name, type, start_line, end_line, split_part(peek, chr(10), 1) AS sig, \
            semantic_type_to_string(semantic_type) AS st, type ILIKE '%function%' OR type ILIKE '%method%' AS callable FROM a \
            WHERE is_definition(semantic_type) AND is_construct(flags) AND coalesce(name, '') <> '' AND depth > 0), \
     d1 AS (SELECT * FROM d0 c WHERE NOT EXISTS (SELECT 1 FROM d0 p WHERE p.node_id < c.node_id AND c.node_id <= p.node_id + p.descendant_count \
            AND ((c.st = 'DEFINITION_VARIABLE' AND p.st = 'DEFINITION_FUNCTION') \
              OR (p.name = c.name AND p.start_line = c.start_line AND p.st IN ('DEFINITION_VARIABLE', 'DEFINITION_FUNCTION'))))), \
     d AS (SELECT c.* REPLACE (coalesce(w.start_line, c.start_line) AS start_line, \
            (c.callable OR EXISTS (SELECT 1 FROM d0 x WHERE x.node_id > c.node_id AND x.node_id <= c.node_id + c.descendant_count \
                AND x.name = c.name AND x.start_line = c.start_line AND x.callable AND c.st = 'DEFINITION_VARIABLE')) AS callable) \
           FROM d1 c LEFT JOIN a w ON w.node_id = c.parent_id AND w.type = 'decorated_definition'), \
     n AS (SELECT d.*, (SELECT count(*) FROM d p WHERE p.node_id < d.node_id AND d.node_id <= p.node_id + p.descendant_count) AS nest FROM d) \
     SELECT name, type, trim(sig), start_line::BIGINT, end_line::BIGINT, nest::BIGINT, st, callable FROM n ORDER BY start_line, node_id"
    )
}

fn go_receiver(sig: &str) -> Option<String> {
    let inside = sig.trim_start().strip_prefix("func")?.trim_start().strip_prefix('(')?;
    let inside = inside.split(')').next()?;
    let ty = inside.split_whitespace().last()?.trim_start_matches('*');
    let ty = ty.split('[').next()?;
    if ty.is_empty() { None } else { Some(ty.to_string()) }
}

fn short_kind(ty: &str) -> String {
    let t = ty.to_ascii_lowercase();
    for (h, k) in [
        ("method", "method"),
        ("function", "function"),
        ("macro", "macro"),
        ("lambda", "function"),
        ("class", "class"),
        ("struct", "struct"),
        ("enum_variant", "variant"),
        ("enum", "enum"),
        ("impl", "impl"),
        ("trait", "trait"),
        ("interface", "interface"),
        ("type", "type"),
        ("field", "field"),
        ("const", "constant"),
        ("static", "static"),
        ("package", "package"),
        ("mod", "module"),
        ("namespace", "namespace"),
    ] {
        if t.contains(h) {
            return k.into();
        }
    }
    "variable".into()
}

fn build_ast(db: &Connection, path: &str, lang: &str) -> Result<Comp, String> {
    let mut c = Comp::new("ast", path);
    db.execute_batch(&format!("CREATE OR REPLACE TEMP TABLE dkf_ast AS SELECT * FROM read_ast({}, '{lang}')", lit(path))).map_err(es)?;
    let rows: Vec<(String, String, String, i64, i64, i64, String, bool)> = {
        let mut st = db.prepare(&defs_sql()).map_err(es)?;
        let r = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))
            .map_err(es)?
            .collect::<Result<_, _>>()
            .map_err(es)?;
        r
    };
    let text = fs::read_to_string(path).map_err(es)?;
    let lines: Vec<&str> = text.lines().collect();
    let ext = Path::new(path).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut used = HashMap::new();
    let mut stack: Vec<(usize, Option<usize>, String)> = Vec::new(); // (nest, unit, own name)
    for (name, ty, sig, start, end, nest, st, callable) in rows {
        let nest = nest.max(0) as usize;
        if ty.to_ascii_lowercase().contains("parameter") {
            continue;
        }
        while stack.last().is_some_and(|(n, _, _)| *n >= nest) {
            stack.pop();
        }
        let parent = stack.iter().rev().find_map(|(_, u, _)| *u);
        let kind: &'static str = if st == "DEFINITION_FUNCTION" || callable {
            "fn"
        } else if st == "DEFINITION_CLASS" {
            "type"
        } else if st == "DEFINITION_MODULE" {
            "mod"
        } else {
            "var"
        };
        let parent_is_type = parent.is_some_and(|p| c.units[p].kind == "type");
        // A variable gets a file at the top level or as a field of a type.
        let keep = kind != "var" || (stack.is_empty() || (parent_is_type && stack.last().is_some_and(|(_, u, _)| *u == parent)));
        let mut own = name.replace('/', "_");
        if nest == 0 && lang == "go" {
            if let Some(r) = go_receiver(&sig) {
                own = format!("{r}.{own}");
            }
        }
        let chain: Vec<String> = stack.iter().map(|(_, _, n)| n.clone()).chain([own.clone()]).collect();
        if !keep {
            stack.push((nest, None, own));
            continue;
        }
        let key = unique(format!("{kind}:{}", chain.join(".")), &mut used);
        let key = key.split_once(':').map(|(_, k)| k.to_string()).unwrap_or(key);
        let mut okind = short_kind(&ty);
        if kind == "fn" && (parent_is_type || (lang == "go" && ty.contains("method"))) {
            okind = "method".into();
        }
        let listed = !(kind == "var" && parent_is_type);
        c.units.push(Unit {
            kind,
            key: key.clone(),
            okind: okind.clone(),
            level: nest as i64 + 1,
            name: chain.join("."),
            start: Some(start),
            end: Some(end.max(start)),
            words: None,
            parent,
            listed,
        });
        let i = c.units.len() - 1;
        stack.push((nest, Some(i), own));
        let (a, z) = (start.max(1) as usize, end.max(start) as usize);
        let p = format!("ast/{kind}/{key}");
        c.files.insert(p.clone(), numbered(&lines, a, z).into_bytes());
        let raw = lines.get(a - 1..z.min(lines.len())).unwrap_or(&[]).join("\n") + "\n";
        let lang_tag = ext.trim_start_matches('.');
        c.hidden.insert(format!("{p}.md"), format!("# {key}\n\n{okind}, lines {a}-{z}.\n\n```{lang_tag}\n{raw}```\n").into_bytes());
        c.hidden.insert(
            format!("{p}.json"),
            format!("{{\"key\":{},\"kind\":{},\"start\":{a},\"end\":{z},\"text\":{}}}\n", json_str(&key), json_str(&okind), json_str(&raw)).into_bytes(),
        );
        if !ext.is_empty() {
            c.hidden.insert(format!("{p}{ext}"), raw.into_bytes());
        }
    }
    // A type view starts with a count of its fields, so a reader need not count lines.
    for i in 0..c.units.len() {
        if c.units[i].kind != "type" {
            continue;
        }
        let fields: Vec<String> = c
            .units
            .iter()
            .filter(|u| u.parent == Some(i) && u.kind == "var")
            .map(|u| u.name.rsplit('.').next().unwrap_or(&u.name).to_string())
            .collect();
        if fields.is_empty() {
            continue;
        }
        let u = &c.units[i];
        let head = format!(
            "# {}: {}, lines {}-{}, {} field{}: {}\n",
            u.key,
            u.okind,
            u.start.unwrap_or(0),
            u.end.unwrap_or(0),
            fields.len(),
            if fields.len() == 1 { "" } else { "s" },
            fields.join(", ")
        );
        let p = format!("ast/type/{}", u.key);
        if let Some(body) = c.files.get_mut(&p) {
            let mut b = head.clone().into_bytes();
            b.extend_from_slice(body);
            *body = b;
        }
        if let Some(md) = c.hidden.get_mut(&format!("{p}.md")) {
            let t = String::from_utf8_lossy(md).replacen(&format!("lines {}", u.start.unwrap_or(0)), &format!("{} fields: {}. Lines {}", fields.len(), fields.join(", "), u.start.unwrap_or(0)), 1);
            *md = t.into_bytes();
        }
    }
    // imports.tsv
    if let Ok((_, rows)) = query(
        db,
        "SELECT start_line::VARCHAR, split_part(peek, chr(10), 1) FROM dkf_ast \
         WHERE semantic_type_to_string(semantic_type) LIKE 'EXTERNAL_IMPORT%' AND is_construct(flags) ORDER BY start_line",
    ) {
        if !rows.is_empty() {
            put_table(&mut c, "ast/imports", &strs(&["line", "text"]), &rows, false, false);
        }
    }
    let _ = db.execute_batch("DROP TABLE dkf_ast");
    // Blocks: one per line, in its innermost unit.
    let spans: Vec<(i64, i64, usize)> = c.units.iter().enumerate().map(|(i, u)| (u.start.unwrap(), u.end.unwrap(), i)).collect();
    for (k, l) in lines.iter().enumerate() {
        let n = k as i64 + 1;
        let unit = spans.iter().filter(|(a, z, _)| *a <= n && n <= *z).min_by_key(|(a, z, _)| z - a).map(|(_, _, i)| *i);
        c.blocks.push(Block { unit, start: Some(n), end: Some(n), text: l.to_string(), cells: Vec::new() });
    }
    let rows = outline_rows(&c, &file_name(path));
    put_outline(&mut c, &rows);
    Ok(c)
}

// ---------------------------------------------------------------------------------------
// log

const LEVELS: [&str; 8] = ["TRACE", "DEBUG", "INFO", "NOTICE", "WARN", "WARNING", "ERROR", "FATAL"];
const LOG_COLS: [&str; 6] = ["file", "line", "time", "level", "source", "message"];

/// D11: a log read with a duck_hunt format, through the CLI (`duckeye -f log:FMT --tsv`), so
/// the view and the CLI agree (D10).
fn build_log_fmt(cli: &str, path: &str, fmt: &str) -> Result<Comp, String> {
    let mut parts = cli.split_whitespace();
    let prog = parts.next().unwrap_or("duckeye");
    let o = Command::new(prog).args(parts).arg("-f").arg(format!("log:{fmt}")).arg("--tsv").arg(path).output().map_err(|e| format!("cannot run {prog} for -f log:{fmt}: {e}"))?;
    if !o.status.success() {
        return Err(String::from_utf8_lossy(&o.stderr).trim().to_string());
    }
    let file = file_name(path);
    let rows: Rows = String::from_utf8_lossy(&o.stdout)
        .lines()
        .skip(1)
        .map(|l| {
            let mut v: Vec<Option<String>> = l.splitn(6, '\t').map(|x| Some(x.to_string())).collect();
            v.resize(6, Some(String::new()));
            v[0] = Some(file.clone());
            v
        })
        .collect();
    Ok(log_comp(path, rows))
}

fn build_log(path: &str) -> Result<Comp, String> {
    let text = fs::read_to_string(path).map_err(es)?;
    let file = file_name(path);
    let mut rows: Rows = Vec::new();
    for (i, l) in text.lines().enumerate() {
        let mut it = l.splitn(4, ' ');
        let (t, lv) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
        if t.starts_with(|c: char| c.is_ascii_digit()) && LEVELS.contains(&lv) {
            let src = it.next().unwrap_or("").trim_end_matches(':').to_string();
            let msg = it.next().unwrap_or("").to_string();
            rows.push(vec![Some(file.clone()), Some((i + 1).to_string()), Some(t.into()), Some(lv.into()), Some(src), Some(msg)]);
        } else if let Some(Some(m)) = rows.last_mut().map(|r| &mut r[5]) {
            m.push_str(" | ");
            m.push_str(l.trim());
        }
    }
    Ok(log_comp(path, rows))
}

fn log_comp(path: &str, rows: Rows) -> Comp {
    let mut c = Comp::new("log", path);
    let cols = strs(&LOG_COLS);
    c.files.insert("log.tsv".into(), render_tsv(&cols, &rows).into_bytes());
    c.hidden.insert("log.json".into(), render_jsonl(&cols, &rows).into_bytes());
    let mut by: [BTreeMap<String, Rows>; 2] = [BTreeMap::new(), BTreeMap::new()];
    for r in &rows {
        by[0].entry(r[3].clone().unwrap_or_default().to_lowercase()).or_default().push(r.clone());
        by[1].entry(r[4].clone().unwrap_or_default().to_lowercase()).or_default().push(r.clone());
    }
    let mut md = format!("{} entries\n\n| level | entries |\n|---|---|\n", rows.len());
    for (k, v) in &by[0] {
        md += &format!("| {k} | {} |\n", v.len());
    }
    md += "\n| source | entries |\n|---|---|\n";
    for (k, v) in &by[1] {
        md += &format!("| {k} | {} |\n", v.len());
    }
    c.hidden.insert("log.md".into(), md.into_bytes());
    for (d, m) in ["level", "source"].iter().zip(by.iter()) {
        for (k, v) in m {
            let name = if k.is_empty() { "_none".to_string() } else { pct(k) };
            put_table(&mut c, &format!("log/{d}/{name}"), &cols, v, true, false);
        }
    }
    for r in rows {
        let line: i64 = r[1].as_deref().unwrap_or("0").parse().unwrap_or(0);
        let cells: Vec<String> = r.iter().map(|v| v.clone().unwrap_or_default()).collect();
        let text = format!("{} {} {}: {}", cells[2], cells[3], cells[4], cells[5]);
        c.blocks.push(Block { unit: None, start: Some(line), end: Some(line), text, cells });
    }
    put_outline(&mut c, &Vec::new());
    c
}

// ---------------------------------------------------------------------------------------
// data

/// A private folder of the stand-in cache: a real directory (not followed if it is a link),
/// ours, with no group or other bits. Made 0700; one of ours that is wider is tightened to 0700;
/// a link, a non-directory or another user's directory is refused. The check and the later use
/// are two steps, so a swap in between is not stopped: the folder being ours and 0700 closes it.
fn private_dir(d: &Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    match fs::DirBuilder::new().mode(0o700).create(d) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(es(e)),
    }
    let md = fs::symlink_metadata(d).map_err(es)?;
    if !md.file_type().is_dir() {
        return Err(format!("{}: not a directory (or a link): refused", d.display()));
    }
    if md.uid() != unsafe { libc::geteuid() } {
        return Err(format!("{}: owned by another user: refused", d.display()));
    }
    if md.mode() & 0o077 != 0 {
        fs::set_permissions(d, fs::Permissions::from_mode(0o700)).map_err(es)?;
    }
    Ok(())
}

/// The base of the stand-in cache under `tmp`. Every user of the cache (`md_name`, `stand_in`,
/// `attach_name`) goes through here, by `cache_dir_in`.
fn cache_base_in(tmp: &Path) -> Result<PathBuf, String> {
    cache_base_at(tmp, Path::new("/tmp"))
}

fn cache_base_at(tmp: &Path, fallback: &Path) -> Result<PathBuf, String> {
    // A TMPDIR that does not exist yet is made, with normal permissions, as before. One that is
    // a dangling link or a plain file is not followed or replaced: the cache goes to the
    // fallback folder, under the same checks.
    let tmp = match fs::create_dir_all(tmp) {
        Ok(()) => tmp,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists || e.raw_os_error() == Some(libc::ENOTDIR) => fallback,
        Err(e) => return Err(es(e)),
    };
    let b = tmp.join("duckeyefs-cache");
    private_dir(&b)?;
    Ok(b)
}

/// The folder of one file in the cache, made, and checked like the base.
fn cache_dir_in(tmp: &Path, path: &str) -> Result<PathBuf, String> {
    let md = fs::metadata(path).ok();
    let stamp = md.map(|m| format!("{}-{}", m.mtime_nsec() + m.mtime() * 1_000_000_000, m.len())).unwrap_or_default();
    let mut h: u64 = 1469598103934665603;
    for b in format!("{path}|{stamp}").bytes() {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    let d = cache_base_in(tmp)?.join(format!("{h:016x}"));
    private_dir(&d)?;
    Ok(d)
}

fn cache_dir(path: &str) -> Result<PathBuf, String> {
    cache_dir_in(&std::env::temp_dir(), path)
}

fn stand_in(kind: &str, path: &str) -> Result<Vec<(String, String)>, String> {
    let out = cache_dir(path)?;
    let o = Command::new("python3").args(["-I", "-c", STAND_IN, kind, path]).arg(&out).output().map_err(es)?;
    if !o.status.success() {
        return Err(String::from_utf8_lossy(&o.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(|l| match l.split_once('\t') {
            Some((a, b)) => (a.to_string(), b.to_string()),
            None => (String::new(), l.to_string()),
        })
        .collect())
}

/// The table expression for a data file, and the sheets of a workbook.
fn data_from(d: Data, path: &str) -> Result<(String, Vec<(String, String)>), String> {
    Ok(match d {
        Data::Csv => (format!("read_csv({})", lit(path)), vec![]),
        Data::Parquet => (format!("read_parquet({})", lit(path)), vec![]),
        Data::Json => (format!("read_json({})", lit(path)), vec![]),
        Data::Yaml => {
            let f = stand_in("yaml", path)?;
            (format!("read_json({}, format = 'newline_delimited')", lit(&f[0].1)), vec![])
        }
        Data::Duckdb | Data::Sqlite => return Err("a database file has no single table".into()),
        Data::Xlsx => {
            let f = stand_in("xlsx", path)?;
            let sheets: Vec<(String, String)> = f.iter().map(|(n, p)| (n.clone(), format!("read_csv({})", lit(p)))).collect();
            (sheets.first().map(|s| s.1.clone()).ok_or("the workbook has no sheets")?, sheets)
        }
    })
}

/// A SQL identifier, quoted.
fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// D16 step 1 (spec 4.11): a `.duckdb` or `.sqlite` file, attached read-only. Listing runs
/// its views: a view can load an installed extension by name, and then reach the network.
/// Each table and view is a folder `data/SCHEMA/OBJECT/` with the views of a data file;
/// `data/overview.md` lists the catalog. Table macros are listed only (executables come with catalog files).
/// `open_db` turns extension autoload and autoinstall off once, so no build downloads one.
fn build_db(db: &Connection, d: Data, path: &str) -> Result<Comp, String> {
    let mut c = Comp::new("data", path);
    let opts = if d == Data::Sqlite { "TYPE sqlite, READ_ONLY" } else { "READ_ONLY" };
    // A name of this build's own: a build detaches only what it attached.
    let an = format!("dkf_db{}", ATTACH_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let load = if d == Data::Sqlite {
        db.execute_batch("LOAD sqlite").map_err(|e| format!("reading a SQLite file needs the sqlite extension (INSTALL sqlite): {}", es(e)))
    } else {
        Ok(())
    };
    let res = load.and_then(|_| db.execute_batch(&format!("ATTACH {} AS {an} ({opts})", lit(path))).map_err(es)).and_then(|_| db_views(db, &mut c, d, &an));
    let _ = db.execute_batch(&format!("DETACH DATABASE IF EXISTS {an}"));
    res?;
    c.attach = Some(opts.into());
    let rows = outline_rows(&c, &file_name(path));
    put_outline(&mut c, &rows);
    Ok(c)
}

fn db_views(db: &Connection, c: &mut Comp, d: Data, an: &str) -> Result<(), String> {
    let (_, objs) = query(
        db,
        &format!("SELECT table_schema, table_name, CASE WHEN table_type = 'VIEW' THEN 'view' ELSE 'table' END, coalesce(TABLE_COMMENT, '') \
FROM information_schema.tables WHERE table_catalog = '{an}' ORDER BY 1, 2"),
    )?;
    let (_, macros) = if d == Data::Duckdb {
        query(
            db,
            &format!("SELECT schema_name, function_name, function_type, coalesce(array_to_string(parameters, ', '), ''), coalesce(comment, '') \
FROM duckdb_functions() WHERE database_name = '{an}' AND function_type IN ('macro', 'table_macro') ORDER BY 1, 2"),
        )?
    } else {
        (vec![], vec![])
    };
    let mut schemas: Vec<String> = objs.iter().chain(macros.iter()).map(|r| r[0].clone().unwrap_or_default()).collect();
    schemas.dedup();
    schemas.sort();
    schemas.dedup();
    let kind = if d == Data::Sqlite { "SQLite" } else { "DuckDB" };
    let nt = objs.iter().filter(|r| r[2].as_deref() == Some("table")).count();
    let mut ov = format!(
        "# {}\n\n{kind} database, read only. {} schema(s), {nt} table(s), {} view(s), {} macro(s).\n",
        file_name(&c.src),
        schemas.len(),
        objs.len() - nt,
        macros.len()
    );
    for sch in &schemas {
        c.units.push(Unit {
            kind: "schema",
            key: pct(sch),
            okind: "schema".into(),
            level: 1,
            name: sch.clone(),
            start: None,
            end: None,
            words: None,
            parent: None,
            listed: true,
        });
        let si = c.units.len() - 1;
        ov += &format!("\n## {sch}\n\n| object | kind | rows | columns | comment |\n|---|---|---|---|---|\n");
        for o in objs.iter().filter(|r| r[0].as_deref() == Some(sch.as_str())) {
            let name = o[1].clone().unwrap_or_default();
            let okind = o[2].clone().unwrap_or_default();
            let comment = o[3].clone().unwrap_or_default();
            let pre = format!("data/{}/{}", pct(sch), pct(&name));
            let from = format!("{an}.{}.{}", ident(sch), ident(&name));
            let (ncols, nrows) = match db_object(db, c, &pre, &from) {
                Ok(n) => (n.0.to_string(), n.1.to_string()),
                Err(e) => {
                    c.files.insert(format!("{pre}/error.txt"), format!("{e}\n").into_bytes());
                    ("?".into(), "?".into())
                }
            };
            let rows_txt = if okind == "table" { nrows.clone() } else { "-".into() };
            ov += &format!("| {} | {okind} | {rows_txt} | {ncols} | {} |\n", md_cell(&name), md_cell(&comment));
            c.units.push(Unit {
                kind: "object",
                key: format!("{}/{}", pct(sch), pct(&name)),
                okind,
                level: 2,
                name,
                start: None,
                end: None,
                words: nrows.parse().ok(),
                parent: Some(si),
                listed: true,
            });
        }
        let ms: Vec<&Vec<Option<String>>> = macros.iter().filter(|r| r[0].as_deref() == Some(sch.as_str())).collect();
        if !ms.is_empty() {
            ov += "\nMacros (listed only; running them comes with catalog files):\n\n| macro | kind | parameters | comment |\n|---|---|---|---|\n";
            for m in ms {
                ov += &format!(
                    "| {} | {} | {} | {} |\n",
                    md_cell(m[1].as_deref().unwrap_or("")),
                    m[2].as_deref().unwrap_or("").replace('_', " "),
                    md_cell(m[3].as_deref().unwrap_or("")),
                    md_cell(m[4].as_deref().unwrap_or(""))
                );
            }
        }
        // D13: each schema is linked at the companion's top, unless the name is reserved.
        let key = pct(sch);
        if !RESERVED_TOP.contains(&key.as_str()) {
            c.links.insert(key.clone(), format!("data/{key}"));
        }
    }
    c.files.insert("data/overview.md".into(), ov.into_bytes());
    Ok(())
}

/// One table or view of a database: `PRE/schema.tsv`, `profile.json`, `data.tsv` (and the
/// hidden `.csv .md .json`), `col/NAME`. Returns the column and row counts.
fn db_object(db: &Connection, c: &mut Comp, pre: &str, from: &str) -> Result<(usize, usize), String> {
    let (_, schema) = query(db, &format!("SELECT column_name, column_type, \"null\" FROM (DESCRIBE {from})"))?;
    put_table(c, &format!("{pre}/schema"), &strs(&["column", "type", "null"]), &schema, false, false);
    let cols: Vec<String> = schema.iter().map(|r| r[0].clone().unwrap_or_default()).collect();
    let (_, rows) = query(db, &format!("SELECT COLUMNS(*)::VARCHAR FROM {from}"))?;
    let (_, prof) = query(db, &format!("SELECT coalesce(json_group_array(to_json(t)), '[]')::VARCHAR FROM (SUMMARIZE {from}) t"))?;
    c.files.insert(format!("{pre}/profile.json"), format!("{}\n", prof.first().and_then(|r| r[0].clone()).unwrap_or_else(|| "[]".into())).into_bytes());
    let (ncols, nrows) = numbered_rows(&cols, &rows);
    c.files.insert(format!("{pre}/data.tsv"), render_tsv(&ncols, &nrows).into_bytes());
    c.hidden.insert(format!("{pre}/data.csv"), render_csv(&ncols, &nrows).into_bytes());
    c.hidden.insert(format!("{pre}/data.md"), render_md(&ncols, &nrows).into_bytes());
    c.hidden.insert(format!("{pre}/data.json"), render_jsonl(&ncols, &nrows).into_bytes());
    for (j, col) in cols.iter().enumerate() {
        let p = format!("{pre}/col/{}", pct(col));
        let mut bare = String::new();
        let mut tsv = String::from("row\tvalue\n");
        for (n, r) in rows.iter().enumerate() {
            let v = r[j].as_deref().unwrap_or("");
            bare += &format!("{}\n", tsv_cell(v));
            tsv += &format!("{}\t{}\n", n + 1, tsv_cell(v));
        }
        c.files.insert(p.clone(), bare.into_bytes());
        c.hidden.insert(format!("{p}.tsv"), tsv.into_bytes());
    }
    let unit = Some(c.units.len());
    for (n, r) in rows.iter().enumerate() {
        let cells: Vec<String> = r.iter().map(|v| v.clone().unwrap_or_default()).collect();
        c.blocks.push(Block { unit, start: Some(n as i64 + 1), end: Some(n as i64 + 1), text: cells.join(" "), cells });
    }
    Ok((cols.len(), rows.len()))
}

fn build_data(db: &Connection, d: Data, path: &str) -> Result<Comp, String> {
    if matches!(d, Data::Duckdb | Data::Sqlite) {
        return build_db(db, d, path);
    }
    let mut c = Comp::new("data", path);
    let (mut from, sheets) = data_from(d, path)?;
    let mut load = db.execute_batch(&format!("CREATE OR REPLACE TEMP TABLE dkf_data AS SELECT * FROM {from}"));
    if let Err(e) = &load {
        if d == Data::Csv && duckeye_core::data::needs_latin1(&e.to_string()) {
            from = format!("read_csv({}, encoding = 'latin-1')", lit(path));
            load = db.execute_batch(&format!("CREATE OR REPLACE TEMP TABLE dkf_data AS SELECT * FROM {from}"));
        }
    }
    load.map_err(es)?;
    let (_, schema) = query(db, "SELECT column_name, column_type, \"null\" FROM (DESCRIBE dkf_data)")?;
    let cols: Vec<String> = schema.iter().map(|r| r[0].clone().unwrap_or_default()).collect();
    let (_, rows) = query(db, "SELECT COLUMNS(*)::VARCHAR FROM dkf_data")?;
    let (_, json) = query(db, "SELECT to_json(t)::VARCHAR FROM dkf_data t")?;
    let (scols, summary) = query(db, "SELECT COLUMNS(*)::VARCHAR FROM (SUMMARIZE dkf_data)")?;
    let _ = db.execute_batch("DROP TABLE IF EXISTS dkf_data");
    // D14: a `row` column first, the data row from 1 (header not counted).
    let (ncols, nrows) = numbered_rows(&cols, &rows);
    c.files.insert("data.tsv".into(), render_tsv(&ncols, &nrows).into_bytes());
    c.hidden.insert("data.csv".into(), render_csv(&ncols, &nrows).into_bytes());
    c.hidden.insert("data.md".into(), render_md(&ncols, &nrows).into_bytes());
    let rk = json_str(&ncols[0]);
    c.hidden.insert(
        "data.json".into(),
        json.iter()
            .enumerate()
            .map(|(n, r)| {
                let o = r[0].clone().unwrap_or_default();
                match o.strip_prefix('{') {
                    Some(rest) if rest.trim_start().starts_with('}') => format!("{{{rk}:{}}}\n", n + 1),
                    Some(rest) => format!("{{{rk}:{},{rest}\n", n + 1),
                    None => o + "\n",
                }
            })
            .collect::<String>()
            .into_bytes(),
    );
    put_table(&mut c, "data/schema", &strs(&["column", "type", "null"]), &schema, false, false);
    put_table(&mut c, "data/summary", &scols, &summary, false, false);
    for (j, col) in cols.iter().enumerate() {
        let key = pct(col);
        let p = format!("data/col/{key}");
        let mut bare = String::new();
        let mut tsv = String::from("row\tvalue\n");
        let mut js = String::new();
        for (n, r) in rows.iter().enumerate() {
            let v = r[j].as_deref();
            bare += &format!("{}\n", tsv_cell(v.unwrap_or("")));
            tsv += &format!("{}\t{}\n", n + 1, tsv_cell(v.unwrap_or("")));
            js += &format!("{{\"row\":{},\"value\":{}}}\n", n + 1, v.map(json_str).unwrap_or_else(|| "null".into()));
        }
        c.files.insert(p.clone(), bare.into_bytes());
        c.hidden.insert(format!("{p}.tsv"), tsv.into_bytes());
        c.hidden.insert(format!("{p}.json"), js.into_bytes());
        c.units.push(Unit {
            kind: "col",
            key,
            okind: schema[j][1].clone().unwrap_or_else(|| "column".into()),
            level: if sheets.len() > 1 { 2 } else { 1 },
            name: col.clone(),
            start: None,
            end: None,
            words: None,
            parent: None,
            listed: true,
        });
    }
    let ncols = c.units.len();
    if sheets.len() > 1 {
        for (k, (name, sfrom)) in sheets.iter().enumerate() {
            let (scols, srows) = query(db, &format!("SELECT COLUMNS(*)::VARCHAR FROM {sfrom}"))?;
            let words = srows.len() as i64;
            let (scols, srows) = numbered_rows(&scols, &srows);
            put_table(&mut c, &format!("data/sheet/{}", pct(name)), &scols, &srows, true, true);
            c.units.push(Unit {
                kind: "sheet",
                key: pct(name),
                okind: "sheet".into(),
                level: 1,
                name: name.clone(),
                start: None,
                end: None,
                words: Some(words),
                parent: None,
                listed: true,
            });
            if k == 0 {
                let s = c.units.len() - 1;
                for u in c.units.iter_mut().take(ncols) {
                    u.parent = Some(s);
                }
            }
        }
    }
    for (n, r) in rows.iter().enumerate() {
        let cells: Vec<String> = r.iter().map(|v| v.clone().unwrap_or_default()).collect();
        c.blocks.push(Block { unit: None, start: Some(n as i64 + 1), end: Some(n as i64 + 1), text: cells.join(" "), cells });
    }
    c.cols = cols;
    c.from = from;
    c.sheets = sheets;
    // The outline: the first sheet, its columns under it, then the other sheets.
    let mut order: Vec<usize> = Vec::new();
    if c.units.len() > ncols {
        order.push(ncols);
        order.extend(0..ncols);
        order.extend(ncols + 1..c.units.len());
    } else {
        order.extend(0..ncols);
    }
    c.hidden.insert("_outline_order".into(), order.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",").into_bytes());
    let rows = outline_rows(&c, &file_name(path));
    put_outline(&mut c, &rows);
    Ok(c)
}

// ---------------------------------------------------------------------------------------
// README.md files and bin/ verbs

fn examples(c: &Comp, kind: &str, n: usize) -> Vec<String> {
    c.units.iter().enumerate().filter(|(_, u)| u.kind == kind).take(n).map(|(i, _)| c.unit_path(i)).collect()
}

fn kind_counts(c: &Comp) -> Vec<(&'static str, usize)> {
    let mut v: Vec<(&'static str, usize)> = Vec::new();
    for u in &c.units {
        match v.iter_mut().find(|(k, _)| *k == u.kind) {
            Some(e) => e.1 += 1,
            None => v.push((u.kind, 1)),
        }
    }
    v
}

const KIND_MEANS: [(&str, &str); 9] = [
    ("sec", "sections: a heading and everything under it"),
    ("code", "fenced code blocks, keyed by their section"),
    ("table", "tables, keyed by panduck's view name"),
    ("fn", "functions and methods"),
    ("type", "classes, structs, enums, impls, traits, interfaces"),
    ("var", "top-level variables and constants, and fields of types"),
    ("mod", "modules and packages"),
    ("col", "columns: one value a line, in row order"),
    ("sheet", "the workbook's sheets, each a table"),
];

/// The kind folders of every model: the names D13 may link at a companion's top.
const LINK_KINDS: [&str; 11] = ["sec", "code", "table", "fn", "type", "var", "mod", "level", "source", "col", "sheet"];
/// Names at a companion's top that always win over a D13 link (spec 4.8).
const RESERVED_TOP: [&str; 13] = [
    "README.md", "outline.tsv", "outline.json", "outline.md", "error.txt", "dynamic", "bin", "as", ".duckeye", "doc", "ast", "log",
    "data",
];

/// D13: link each kind folder of the default model at the companion's top, unless the name
/// is reserved or already a view there (a whole-file view such as `log.tsv`, or any other).
fn top_links(c: &mut Comp) {
    let top: Vec<String> = c.children("").into_iter().map(|(n, _)| n).collect();
    let m = c.model;
    for (k, is_dir) in c.children(m) {
        if !is_dir || !LINK_KINDS.contains(&k.as_str()) || RESERVED_TOP.contains(&k.as_str()) || top.contains(&k) {
            continue;
        }
        c.links.insert(k.clone(), format!("{m}/{k}"));
    }
}

fn readmes(c: &mut Comp, name: &str, bin: bool, src_ext: &str) {
    let m = c.model;
    let mut s = format!("# .@/{name}/\n\nduckeye's views of `{name}` ({m} model). Paths are relative to this folder.\n\n## Views\n\n");
    s += "- `outline.tsv` (also `.json`, `.md`): one row per unit: file kind level name start end lines words_incl_subsections unit. \
The `unit` column is the path to read.\n";
    match m {
        "doc" => {
            s += "- `doc.md`: the whole document as markdown.\n";
            // cat -n's layout starts every numbered file this way; block numbers do not.
            if c.files.get("doc/lines").is_some_and(|b| b.is_empty() || b.starts_with(b"     1\t")) {
                s += "- `doc/lines`: the whole file by its lines, numbered like `cat -n` (the same bytes as `duckeye -n`).\n";
            } else if c.files.contains_key("doc/lines") {
                s += "- `doc/lines`: this file has no source lines, so each block that holds text starts with `¶N`, its number in the \
document from 1, as `duckeye -n` numbers it. The bare `doc/sec/KEY` views carry the same numbers, and `outline.tsv` \
gives `start` and `end` as block numbers.\n";
            }
        }
        "log" => s += "- `log.tsv` (also `.json`; `log.md` gives counts): one row per entry: file line time level source message. \
Stack lines are joined to their entry with ` | `.\n",
        "data" if c.attach.is_some() => {
            s += "- `data/overview.md`: the schemas, their tables and views (row counts for tables), and the macros.\n\
- `data/SCHEMA/OBJECT/`: one folder a table or view: `schema.tsv`, `profile.json` (SUMMARIZE, one object a column), \
`data.tsv` (also `.csv`, `.json`, `.md`) and `col/NAME`. Each schema is also linked at this folder's top.\n";
        }
        "data" => s += &format!("- `data.tsv` (also `.csv`, `.json`, `.md`): all {} rows.\n", c.blocks.len()),
        _ => {}
    }
    for (k, n) in kind_counts(c).into_iter().filter(|(k, _)| *k != "schema" && *k != "object") {
        let mean = KIND_MEANS.iter().find(|(a, _)| *a == k).map(|(_, b)| *b).unwrap_or("");
        let ex = examples(c, k, 3).iter().map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", ");
        s += &format!("- `{m}/{k}/` ({n}): {mean}. For example {ex}.\n");
    }
    let fixed: Vec<String> =
        c.files.keys().filter(|k| k.starts_with(&format!("{m}/")) && k.ends_with(".tsv") && k.matches('/').count() == 1).cloned().collect();
    for f in &fixed {
        s += &format!("- `{f}`\n");
    }
    if m == "log" {
        let lv: Vec<String> = c.files.keys().filter(|k| k.starts_with("log/level/")).cloned().collect();
        let so: Vec<String> = c.files.keys().filter(|k| k.starts_with("log/source/")).take(4).cloned().collect();
        s += &format!(
            "- `log/level/LEVEL` and `log/source/SOURCE`: the entries with that level or source, in lower case: {}.\n",
            lv.iter().chain(so.iter()).map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", ")
        );
    }
    if m != "log" {
        s += "\n## Keys\n\nA key need not be whole: a read tries the exact key, then a key that ends with `.KEY`, then a key that holds \
it (case ignored). Several matches give a list of paths. `MODEL/KEY` with no kind folder looks across every kind.\n";
    }
    s += "\n## Formats\n\n";
    match m {
        "doc" => s += "`doc/sec/KEY` gives the section with source line numbers (markdown) or as markdown; `KEY.md` as markdown, \
`KEY.json` as one row. `doc/code/KEY.md` is the fenced block, `KEY.sh` (or `.py` ...) the bare code. `doc/table/KEY` is TSV; \
`.csv`, `.md`, `.json` too.\n",
        "ast" => s += &format!(
            "`ast/KIND/KEY` gives the code with file line numbers; `KEY.md` a header and fenced code; `KEY.json` one row; \
`KEY{src_ext}` the bare code.\n"
        ),
        "data" if c.attach.is_some() => s += "`data/SCHEMA/OBJECT/col/NAME` is one value a line; `NAME.tsv` adds the row number. \
A `/` in a name is `%2F`. Tables: `.tsv`, `.csv`, `.md`, `.json`. The file is attached read-only and no extension is loaded for it, so a \
view that reads a remote path gives `error.txt` instead.\n",
        "data" => s += "`data/col/NAME` is one value a line; `NAME.tsv` adds the row number; `NAME.json` is JSON Lines. A `/` in a name \
is `%2F`. Tables: `.tsv`, `.csv`, `.md`, `.json`.\n",
        _ => s += "Tables: `.tsv`, `.json`.\n",
    }
    s += "\n## Queries: `dynamic/`\n\nEach path part is one `field:value` term; the parts AND together; the last part names the result: \
`hits`, `hits.md`, `hits.json` or `units.tsv`. Fields: `text:WORDS` (every word, case ignored), `sel:SELECTOR` (or a part that starts \
with `.`, `#` or `[`), `kind:K`, `name:GLOB`, `in:KEY`, `lines:A-B`, `level:L`, `source:S`. Quote the path in a shell.\n\n";
    let w = c
        .blocks
        .iter()
        .flat_map(|b| b.text.split(|ch: char| !ch.is_alphanumeric()))
        .find(|w| w.len() > 5 && w.chars().all(|ch| ch.is_alphabetic()))
        .unwrap_or("word")
        .to_lowercase();
    s += &format!("- `dynamic/text:{w}/hits`\n");
    match m {
        "ast" => {
            if let Some(p) = examples(c, "fn", 1).first() {
                let k = p.rsplit('/').next().unwrap_or("");
                s += &format!("- `dynamic/kind:fn/name:{}*/units.tsv`\n- `dynamic/in:{k}/text:{w}/hits`\n", k.chars().take(3).collect::<String>());
            }
        }
        "doc" => {
            if let Some(p) = examples(c, "sec", 2).last() {
                s += &format!("- `dynamic/in:{}/text:{w}/hits`\n", p.rsplit('/').next().unwrap_or(""));
            }
        }
        "data" => {
            if let Some(col) = c.cols.first() {
                s += &format!(
                    "- `dynamic/in:{}/text:{w}/hits` (rows whose `{col}` holds the word)\n- `dynamic/lines:1-10/hits` (rows 1 to 10)\n",
                    pct(col)
                );
            }
        }
        "log" => s += "- `dynamic/level:error/hits`\n",
        _ => {}
    }
    if bin {
        s += "\n## Verbs: `bin/`\n\n- `bin/search WORDS...`: `dynamic/text:WORDS/hits`. `-k KIND` adds `kind:KIND`; `-f md|json|units` picks the result.\n";
        if matches!(m, "doc" | "ast") {
            s += "- `bin/select SELECTOR`: `dynamic/sel:SELECTOR/hits`, a duckeye CSS selector such as `.fn#name`.\n";
        }
        s += "- `bin/duckeye ARGS...`: the duckeye CLI on this file.\n";
        let views = match m {
            "doc" => "`blocks`, `sections`, `code`, `tables`, `links` and one view per table (panduck)",
            "ast" => "`ast` (read_ast), `outline`, `fn`, `type`, `var`, `mod`",
            "log" => "`log` (the log.tsv rows)",
            _ if c.attach.is_some() => "the database's own schemas, tables and views, read only",
            _ => "`data` (the rows, typed), `schema`, `outline`, and one view per sheet",
        };
        let ex = if c.attach.is_some() { "SHOW ALL TABLES" } else { "FROM outline LIMIT 5" };
        s += &format!("- `bin/duckdb [-c SQL]`: DuckDB with this file as database `f`, already in use: {views}. Example: `bin/duckdb -c '{ex}'`.\n");
    }
    c.files.insert("README.md".into(), s.into_bytes());
    // The model folder's own README.md.
    if c.files.keys().any(|k| k.starts_with(&format!("{m}/"))) {
        let mut r = format!("# {m}/ of `{name}`\n\n");
        if c.attach.is_some() {
            r += "Read `overview.md` first. One folder a schema; in it, one folder a table or view.\n\n";
        }
        for (k, n) in kind_counts(c) {
            let ex = examples(c, k, 3).iter().map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", ");
            r += &format!("- `{k}/` ({n}): {ex}\n");
        }
        for f in c.files.keys().filter(|k| k.starts_with(&format!("{m}/")) && k.matches('/').count() == 1) {
            r += &format!("- `{f}`\n");
        }
        if m == "data" && c.attach.is_none() {
            r += &format!("\n{} rows, {} columns. First columns:\n\n", c.blocks.len(), c.cols.len());
            if let Some(schema) = c.files.get("data/schema.tsv") {
                for l in String::from_utf8_lossy(schema).lines().skip(1).take(5) {
                    r += &format!("- {}\n", l.replace('\t', " "));
                }
            }
        }
        if m == "ast" {
            r += "\nNote: `ast/type/` holds what the selector `.class` finds; sitting_duck's `.type` selects type references.\n";
        }
        c.files.insert(format!("{m}/README.md"), r.into_bytes());
    }
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn verbs(c: &mut Comp, cli: &str, duckdb: &str, src: &[String], lang: Option<&str>) {
    let pick = "f=hits; k=\nwhile getopts f:k: o; do case $o in\n  f) case $OPTARG in md) f=hits.md;; json) f=hits.json;; units) f=units.tsv;; *) f=hits;; esac;;\n  \
k) k=\"kind:$OPTARG/\";;\n  *) exit 64;; esac; done; shift $((OPTIND - 1))\nd=\"$(dirname \"$0\")/../dynamic\"\n";
    c.files.insert(
        "bin/search".into(),
        format!(
            "#!/bin/sh\n# bin/search [-k KIND] [-f md|json|units] WORDS...: cat dynamic/text:WORDS/hits\n{pick}\
[ $# -gt 0 ] || {{ echo 'usage: bin/search [-k KIND] [-f md|json|units] WORDS...' >&2; exit 64; }}\n\
w=$(printf '%s' \"$*\" | sed 's/%/%25/g; s#/#%2F#g')\nexec cat \"$d/${{k}}text:$w/$f\"\n"
        )
        .into_bytes(),
    );
    if matches!(c.model, "doc" | "ast" | "folder") {
        c.files.insert(
            "bin/select".into(),
            format!(
                "#!/bin/sh\n# bin/select [-f md|json|units] SELECTOR: cat dynamic/sel:SELECTOR/hits\n{pick}\
[ $# -eq 1 ] || {{ echo 'usage: bin/select [-f md|json|units] SELECTOR' >&2; exit 64; }}\n\
s=$(printf '%s' \"$1\" | sed 's/%/%25/g; s#/#%2F#g')\nexec cat \"$d/${{k}}sel:$s/$f\"\n"
            )
            .into_bytes(),
        );
    }
    let files = src.iter().map(|s| sh_quote(s)).collect::<Vec<_>>().join(" ");
    c.files.insert(
        "bin/duckeye".into(),
        format!("#!/bin/sh\n# bin/duckeye ARGS...: the duckeye CLI on this file\nexec {cli} \"$@\" {files}\n").into_bytes(),
    );
    if src.len() != 1 {
        return;
    }
    let s = lit(&src[0]);
    let outline = "CREATE VIEW outline AS SELECT * FROM read_csv('$C/outline.tsv', delim = '\\t', header = true, quote = '', escape = '');";
    let setup = match c.model {
        // A stock duckdb loads no extensions by itself, so the doc and ast setups load the ones
        // they use (installed by `duckeye --init`); a LOAD of one already loaded does nothing.
        "doc" => {
            // panduck picks its reader by the file's name; a file read as markdown under
            // another name goes through its doc.md link.
            let l = src[0].to_ascii_lowercase();
            let s = if DOC_READERS.iter().any(|(e, _)| l.ends_with(e)) { s.clone() } else { md_name(&src[0]).map(|p| lit(&p)).unwrap_or_else(|_| s.clone()) };
            format!("LOAD markdown; LOAD duck_block_utils; LOAD panduck; ATTACH {s} AS f (TYPE panduck, READ_ONLY); USE f;")
        }
        "ast" => format!(
            "LOAD sitting_duck; ATTACH ':memory:' AS f; USE f; CREATE VIEW ast AS SELECT * FROM read_ast({s}, '{}'); {outline} \
CREATE VIEW fn AS FROM outline WHERE unit LIKE 'ast/fn/%'; CREATE VIEW type AS FROM outline WHERE unit LIKE 'ast/type/%'; \
CREATE VIEW var AS FROM outline WHERE unit LIKE 'ast/var/%'; CREATE VIEW mod AS FROM outline WHERE unit LIKE 'ast/mod/%';",
            lang.unwrap_or("")
        ),
        "log" => "ATTACH ':memory:' AS f; USE f; CREATE VIEW log AS SELECT * FROM read_csv('$C/log.tsv', delim = '\\t', header = true, quote = '', escape = '');".into(),
        _ if c.attach.is_some() => format!("ATTACH {s} AS f ({}); USE f;", c.attach.as_deref().unwrap_or("READ_ONLY")),
        _ => {
            let mut v = format!("ATTACH ':memory:' AS f; USE f; CREATE VIEW data AS SELECT * FROM {}; CREATE VIEW schema AS SELECT * FROM (DESCRIBE data); {outline}", c.from);
            for (n, f) in &c.sheets {
                v += &format!(" CREATE VIEW \"{}\" AS SELECT * FROM {f};", n.replace('"', "\"\""));
            }
            v
        }
    };
    // For sh's double quotes: escape " \ ` and $, but keep $C (the companion folder, quoted for SQL).
    let setup = setup.replace('\\', "\\\\").replace('"', "\\\"").replace('`', "\\`").replace('$', "\\$").replace("\\$C", "$C");
    c.files.insert(
        "bin/duckdb".into(),
        format!(
            "#!/bin/sh\n# bin/duckdb [ARGS...]: DuckDB with this file attached as database f, and USE f\n\
C=$(cd \"$(dirname \"$0\")/..\" && pwd | sed \"s/'/''/g\")\nexec {duckdb} -no-agent -cmd \"{setup}\" \"$@\"\n"
        )
        .into_bytes(),
    );
}

const DYNAMIC_README: &str = "# dynamic/\n\nA query is a path: `dynamic/TERM/TERM/.../RESULT`. Each part is one `field:value` term, and the \
parts AND together, in any order. RESULT is `hits` (each match with a header line), `hits.md`, `hits.json` (JSON Lines) or `units.tsv` \
(one row per unit matched, the outline's columns).\n\n\
| Term | Matches |\n|---|---|\n\
| `text:WORDS` | blocks that hold every word, case ignored; space or `+` between words. A block is a paragraph, list item, table or \
code fence of a document, a line of code, a log entry, or a row of data |\n\
| `sel:SELECTOR` | each match of a duckeye CSS selector; a part that starts with `.`, `#` or `[` is one |\n\
| `kind:K` | units of one kind folder: fn type var mod sec code table col sheet |\n\
| `name:GLOB` | units whose key matches (`*`, `?`), case ignored |\n\
| `in:KEY` | only inside that unit (data: only that column) |\n\
| `lines:A-B` | blocks that overlap lines A to B (data: rows A to B) |\n\
| `level:L`, `source:S` | log entries |\n\n\
Escapes: `/` is `%2F`, `%` is `%25`. A part with no field is an error: read `error.txt` in that folder.\n";

// ---------------------------------------------------------------------------------------
// dynamic/: parsing and running a query

#[derive(Default, Debug)]
struct Terms {
    text: Vec<String>,
    sel: Option<String>,
    kind: Option<String>,
    name: Option<String>,
    inkey: Option<String>,
    lines: Option<(i64, i64)>,
    level: Option<String>,
    source: Option<String>,
}

const RESULTS: [&str; 4] = ["hits", "hits.md", "hits.json", "units.tsv"];

fn parse_terms(parts: &[&str]) -> Result<Terms, String> {
    let mut t = Terms::default();
    for p in parts {
        if p.starts_with(['.', '#', '[']) {
            t.sel = Some(unpct(p));
            continue;
        }
        let Some((f, v)) = p.split_once(':') else {
            return Err(format!("`{p}` has no field. Use text:{p} to search for it.\n"));
        };
        let v = unpct(v);
        match f {
            "text" => t.text.extend(v.split([' ', '+']).filter(|w| !w.is_empty()).map(|w| w.to_lowercase())),
            "sel" => t.sel = Some(v),
            "kind" => t.kind = Some(v),
            "name" => t.name = Some(v),
            "in" => t.inkey = Some(v),
            "level" => t.level = Some(v.to_lowercase()),
            "source" => t.source = Some(v.to_lowercase()),
            "lines" => {
                let (a, z) = v.split_once('-').unwrap_or((v.as_str(), v.as_str()));
                match (a.parse(), z.parse()) {
                    (Ok(a), Ok(z)) => t.lines = Some((a, z)),
                    _ => return Err(format!("`lines:{v}` is not two numbers: use lines:A-B.\n")),
                }
            }
            _ => return Err(format!("`{f}:` is not a field.\n")),
        }
    }
    Ok(t)
}

const FIELDS_HELP: &str = "Fields: text: sel: kind: name: in: lines: level: source:. Read dynamic/README.md.\n";

/// One match.
struct Hit {
    unit: Option<usize>,
    start: Option<i64>,
    end: Option<i64>,
    text: String,
    cells: Vec<String>,
}

enum Res {
    Hits(Vec<Hit>),
    /// A selector's output from the CLI.
    Raw(String),
}

/// Units that match a key, by the three steps of the spec: exact, suffix, part.
fn resolve(c: &Comp, kind: Option<&str>, key: &str) -> Vec<usize> {
    let pool: Vec<usize> = (0..c.units.len()).filter(|&i| kind.is_none_or(|k| c.units[i].kind == k)).collect();
    let exact: Vec<usize> = pool.iter().copied().filter(|&i| c.units[i].key == key).collect();
    if !exact.is_empty() {
        return exact;
    }
    let tail = format!(".{key}");
    // A database object's key is SCHEMA/OBJECT, so `items` finds `main/items` (D16).
    let slash = format!("/{key}");
    let suf: Vec<usize> = pool.iter().copied().filter(|&i| c.units[i].key.ends_with(&tail) || c.units[i].key.ends_with(&slash)).collect();
    if !suf.is_empty() {
        return suf;
    }
    let lo = key.to_lowercase();
    let part: Vec<usize> = pool.iter().copied().filter(|&i| c.units[i].key.to_lowercase().contains(&lo)).collect();
    if !part.is_empty() {
        return part;
    }
    // Last try: letters and digits only, so a guess such as `rc<t>,-the-reference` finds `rct-the-reference-...`.
    let bare = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect::<String>();
    let want = bare(key);
    if want.len() < 3 {
        return Vec::new();
    }
    pool.iter().copied().filter(|&i| bare(&c.units[i].key).contains(&want)).collect()
}

fn match_list(c: &Comp, key: &str, hits: &[usize]) -> Vec<u8> {
    let mut s = format!("# {} units match {key}; read one of these:\n", hits.len());
    for &i in hits.iter().take(LIST_MAX) {
        s += &format!("{}\n", c.unit_path(i));
    }
    if hits.len() > LIST_MAX {
        s += &format!("# ... {} more\n", hits.len() - LIST_MAX);
    }
    s.into_bytes()
}

fn run_terms(c: &Comp, t: &Terms, cli: &str) -> Result<Res, String> {
    if let Some(sel) = &t.sel {
        if c.model == "data" || c.model == "log" {
            return Err("sel: is not for data or logs; use bin/duckdb.\n".into());
        }
        let mut parts = cli.split_whitespace();
        let prog = parts.next().unwrap_or("duckeye");
        let mut cmd = Command::new(prog);
        cmd.args(parts).arg("-Q").arg(sel);
        if c.model == "ast" {
            cmd.arg("-n");
        }
        let o = cmd.arg(&c.src).output().map_err(es)?;
        let out = String::from_utf8_lossy(&o.stdout).to_string();
        if !o.status.success() && out.trim().is_empty() {
            return Err(format!("the selector failed: {}\n", String::from_utf8_lossy(&o.stderr).trim()));
        }
        return Ok(Res::Raw(if out.trim().is_empty() { "no matches\n".into() } else { out }));
    }
    if (t.level.is_some() || t.source.is_some()) && c.model != "log" {
        return Err("level: and source: are for logs.\n".into());
    }
    // `in:` names a column in a data file, and a schema or table in a database (D16).
    let data = c.model == "data" && c.attach.is_none();
    let anchor = match &t.inkey {
        Some(k) if !data => {
            let r = resolve(c, None, k);
            match r.len() {
                0 => return Err(format!("in:{k} matches no unit.\n")),
                1 => Some(r[0]),
                _ => return Err(format!("in:{k} matches {} units; use one of their keys:\n{}", r.len(), String::from_utf8_lossy(&match_list(c, k, &r)))),
            }
        }
        _ => None,
    };
    let data_col = match &t.inkey {
        Some(k) if data => Some(c.cols.iter().position(|x| x == k || x.eq_ignore_ascii_case(k)).ok_or(format!("in:{k} is not a column.\n"))?),
        _ => None,
    };
    let unit_ok = |i: usize| -> bool {
        let u = &c.units[i];
        t.kind.as_ref().is_none_or(|k| u.kind == k)
            && t.name.as_ref().is_none_or(|g| glob(g, &u.key))
            && anchor.is_none_or(|a| c.ancestors(i).contains(&a))
    };
    let filtering = t.kind.is_some() || t.name.is_some() || anchor.is_some();
    let block_terms = !t.text.is_empty() || t.lines.is_some() || t.level.is_some() || t.source.is_some() || data_col.is_some();
    if !block_terms {
        // A unit query: the units that pass the filter.
        let hits = (0..c.units.len())
            .filter(|&i| filtering && unit_ok(i))
            .map(|i| Hit { unit: Some(i), start: c.units[i].start, end: c.units[i].end, text: String::new(), cells: vec![] })
            .collect();
        return Ok(Res::Hits(hits));
    }
    let mut hits = Vec::new();
    for b in &c.blocks {
        if let Some((a, z)) = t.lines {
            match (b.start, b.end) {
                (Some(s), Some(e)) if s <= z && e >= a => {}
                _ => continue,
            }
        }
        if !t.text.is_empty() {
            let hay = match data_col {
                Some(j) => b.cells.get(j).cloned().unwrap_or_default().to_lowercase(),
                None => b.text.to_lowercase(),
            };
            if !t.text.iter().all(|w| hay.contains(w.as_str())) {
                continue;
            }
        }
        if let Some(l) = &t.level {
            if b.cells.get(3).map(|s| s.to_lowercase()).as_ref() != Some(l) {
                continue;
            }
        }
        if let Some(s) = &t.source {
            if b.cells.get(4).map(|x| x.to_lowercase()).as_ref() != Some(s) {
                continue;
            }
        }
        let unit = if filtering && !data {
            match b.unit.and_then(|u| c.ancestors(u).into_iter().find(|&i| unit_ok(i))) {
                Some(u) => Some(u),
                None => continue,
            }
        } else {
            b.unit
        };
        hits.push(Hit { unit, start: b.start, end: b.end, text: b.text.clone(), cells: b.cells.clone() });
    }
    Ok(Res::Hits(hits))
}

fn range(a: Option<i64>, z: Option<i64>) -> String {
    match (a, z) {
        (Some(a), Some(z)) if a == z => format!(" L{a}"),
        (Some(a), Some(z)) => format!(" L{a}-{z}"),
        _ => String::new(),
    }
}

/// The header line of a hit, without the colon.
/// D16: hits in a database: rows of different tables, so each line is `OBJECT:ROW` and the
/// row's cells, as grep prints a file and a line.
fn render_db(c: &Comp, hits: &[Hit]) -> BTreeMap<&'static str, Vec<u8>> {
    let mut out = BTreeMap::new();
    let file = file_name(&c.src);
    let path = |h: &Hit| h.unit.map(|i| c.unit_path(i)).unwrap_or_default();
    let rows: Vec<&Hit> = hits.iter().filter(|h| !h.cells.is_empty()).collect();
    let units: Vec<usize> = hits.iter().filter(|h| h.cells.is_empty()).filter_map(|h| h.unit).collect();
    let mut text = String::new();
    let mut md = String::new();
    let mut js = String::new();
    for h in &rows {
        let at = format!("{}:{}", path(h), h.start.unwrap_or(0));
        text += &format!("{at}\t{}\n", h.cells.iter().map(|x| tsv_cell(x)).collect::<Vec<_>>().join("\t"));
        md += &format!("- `{at}`: {}\n", md_cell(&h.cells.join(" | ")));
        js += &format!(
            "{{\"unit\":{},\"row\":{},\"cells\":[{}]}}\n",
            json_str(&path(h)),
            h.start.unwrap_or(0),
            h.cells.iter().map(|x| json_str(x)).collect::<Vec<_>>().join(",")
        );
    }
    for &i in &units {
        text += &format!("{}\n", c.unit_path(i));
    }
    let none = text.is_empty();
    out.insert("hits", if none { b"no matches\n".to_vec() } else { text.into_bytes() });
    out.insert("hits.md", if md.is_empty() { b"no matches\n".to_vec() } else { md.into_bytes() });
    out.insert("hits.json", js.into_bytes());
    let urows: Rows = units.iter().map(|&i| outline_row(c, i, &file)).collect();
    out.insert("units.tsv", render_tsv(&strs(&OUTLINE_COLS), &urows).into_bytes());
    out
}

fn hit_head(c: &Comp, h: &Hit) -> String {
    match c.model {
        "log" => format!("log{}", range(h.start, h.end)),
        "data" if !h.cells.is_empty() => format!("data row {}", h.start.unwrap_or(0)),
        _ => match h.unit {
            Some(i) => {
                let u = &c.units[i];
                let mut s = format!("{}{}", c.unit_path(i), range(h.start, h.end));
                if c.model == "ast" && (u.start != h.start || u.end != h.end) && !h.text.is_empty() {
                    s += &format!(" (unit{})", range(u.start, u.end));
                }
                s
            }
            None => format!("(top level){}", range(h.start, h.end)),
        },
    }
}

fn hit_text(c: &Comp, h: &Hit) -> String {
    if h.text.is_empty() && h.cells.is_empty() {
        // A unit hit: its bare view, clipped.
        if let Some(i) = h.unit {
            let b = c.files.get(&c.unit_path(i)).map(|v| String::from_utf8_lossy(v).to_string()).unwrap_or_default();
            return clip(&b);
        }
    }
    match c.model {
        "ast" => format!("{}\t{}", h.start.unwrap_or(0), h.text),
        "data" | "log" if !h.cells.is_empty() => h.cells.join("\t"),
        // A markdown block keeps its source line numbers.
        "doc" if h.start.is_some() => {
            let a = h.start.unwrap_or(1);
            clip(&h.text.lines().enumerate().map(|(k, l)| format!("{}\t{l}", a + k as i64)).collect::<Vec<_>>().join("\n"))
        }
        _ => clip(&h.text),
    }
}

/// A single data file's result: hits as a TSV table with a `row` column.
fn render_data(c: &Comp, hits: &[Hit]) -> BTreeMap<&'static str, Vec<u8>> {
    if c.attach.is_some() {
        return render_db(c, hits);
    }
    let mut out = BTreeMap::new();
    let mut cols = vec!["row".to_string()];
    cols.extend(c.cols.iter().cloned());
    let rows: Rows = hits
        .iter()
        .filter(|h| !h.cells.is_empty())
        .map(|h| std::iter::once(opt(h.start)).chain(h.cells.iter().map(|x| Some(x.clone()))).collect())
        .collect();
    let units: Vec<usize> = hits.iter().filter(|h| h.cells.is_empty()).filter_map(|h| h.unit).collect();
    let file = file_name(&c.src);
    let text = if !units.is_empty() {
        units.iter().map(|&i| c.unit_path(i) + "\n").collect()
    } else if rows.is_empty() {
        "no matches\n".to_string()
    } else {
        render_tsv(&cols, &rows)
    };
    out.insert("hits", text.into_bytes());
    out.insert("hits.md", if rows.is_empty() { b"no matches\n".to_vec() } else { render_md(&cols, &rows).into_bytes() });
    let mut j = String::new();
    for h in hits.iter().filter(|h| !h.cells.is_empty()) {
        let f: Vec<String> = std::iter::once(format!("\"row\":{}", h.start.unwrap_or(0)))
            .chain(c.cols.iter().zip(&h.cells).map(|(k, v)| format!("{}:{}", json_str(k), json_str(v))))
            .collect();
        j += &format!("{{{}}}\n", f.join(","));
    }
    out.insert("hits.json", j.into_bytes());
    let urows: Rows = units.iter().map(|&i| outline_row(c, i, &file)).collect();
    out.insert("units.tsv", render_tsv(&strs(&OUTLINE_COLS), &urows).into_bytes());
    out
}

/// Render the four result files. Each part's `file` prefixes its headers (folder queries).
fn render_result(parts: &[(&Comp, String, Res)]) -> BTreeMap<&'static str, Vec<u8>> {
    if let [(c, f, Res::Hits(hits))] = parts {
        if c.model == "data" && f.is_empty() {
            return render_data(c, hits);
        }
    }
    let mut out = BTreeMap::new();
    let mut text = String::new();
    let mut md = String::new();
    let mut js = String::new();
    let mut units: Rows = Vec::new();
    let mut n = 0usize;
    let mut more = 0usize;
    for (c, file, res) in parts {
        let pre = if file.is_empty() { String::new() } else { format!("{file} ") };
        match res {
            Res::Raw(s) => {
                if !file.is_empty() {
                    if s.trim() == "no matches" {
                        continue;
                    }
                    text += &format!("== {file}\n");
                }
                text += s;
                md += &format!("```\n{s}```\n");
            }
            Res::Hits(hits) => {
                let mut seen: Vec<usize> = Vec::new();
                for h in hits {
                    if let Some(u) = h.unit {
                        if !seen.contains(&u) {
                            seen.push(u);
                        }
                    }
                    if n >= HITS_MAX {
                        more += 1;
                        continue;
                    }
                    n += 1;
                    let head = format!("{pre}{}", hit_head(c, h));
                    let body = hit_text(c, h);
                    text += &format!("{head}:\n{body}\n\n");
                    md += &format!("### {head}\n\n{}\n\n", if c.model == "doc" { body.clone() } else { format!("```\n{body}\n```") });
                    js += &format!(
                        "{{\"file\":{},\"unit\":{},\"start\":{},\"end\":{},\"text\":{}}}\n",
                        json_str(if file.is_empty() { &c.src } else { file }),
                        h.unit.map(|i| json_str(&c.unit_path(i))).unwrap_or_else(|| "null".into()),
                        h.start.map_or("null".into(), |x| x.to_string()),
                        h.end.map_or("null".into(), |x| x.to_string()),
                        json_str(&body)
                    );
                }
                let f = if file.is_empty() { file_name(&c.src) } else { file.clone() };
                seen.sort();
                for i in seen {
                    units.push(outline_row(c, i, &f));
                }
            }
        }
    }
    if text.is_empty() {
        text = "no matches\n".into();
    }
    if more > 0 {
        text += &format!("# {more} more matches; add a term to narrow it\n");
    }
    out.insert("hits", text.into_bytes());
    out.insert("hits.md", md.into_bytes());
    out.insert("hits.json", js.into_bytes());
    out.insert("units.tsv", render_tsv(&strs(&OUTLINE_COLS), &units).into_bytes());
    out
}

// ---------------------------------------------------------------------------------------
// The file system

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Node {
    /// A real file or folder, by its path under the source ("" is the root).
    Real(PathBuf),
    /// `DIR/.@` in mount mode: a symbolic link to `.__duckeye/KEY`.
    Link(PathBuf),
    /// `.__duckeye/` at the mount root, in mount mode: it answers keys and lists nothing.
    Store,
    /// The companions of the entries of `DIR`: `.__duckeye/KEY/` in mount mode, `DIR/.@/` in the server.
    Dot(PathBuf),
    /// A path inside the companion of a file or folder ("" is the companion itself).
    View(PathBuf, String),
    /// The server root's `README.md`.
    Readme,
    /// D12: `DIR/.@/.duckeye/` and below ("" is the folder itself): `bin/set-format` and `config`.
    Meta(PathBuf, String),
}

enum Ent {
    File(u64, bool),
    Dir,
    /// A D13 link at a companion's top: the length of its target.
    Link(usize),
}

const STORE: &str = ".__duckeye";

#[derive(Clone)]
struct Cfg {
    /// Linked mode: the server answers absolute paths, and `mnt` is its own mount point.
    serve: bool,
    mnt: PathBuf,
    show: bool,
    bin: bool,
    cli: String,
    duckdb: String,
    log: Option<PathBuf>,
    log_stderr: bool,
    max_file: u64,
    cache: u64,
    write: Write,
    layout: layout::Layout,
    /// Set once the extensions are loaded; see `load_exts`.
    ext: std::sync::Arc<std::sync::OnceLock<()>>,
}

fn log_line(cfg: &Cfg, msg: &str) {
    if cfg.log_stderr {
        eprintln!("duckeyefs: {msg}");
    }
    if let Some(p) = &cfg.log {
        use std::io::Write;
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "{msg}");
        }
    }
}

struct Core {
    src: PathBuf,
    cfg: Cfg,
    /// A real `.__duckeye` at the mount root turns the companions off.
    off: bool,
    db: Connection,
    inos: HashMap<Node, u64>,
    nodes: Vec<Node>,
    comps: HashMap<PathBuf, Comp>,
    /// D11: companions built under `as/`, by file and model spec.
    as_comps: HashMap<(PathBuf, String), Comp>,
    /// Last use of each companion, for `--cache-mb`.
    used: HashMap<PathBuf, u64>,
    tick: u64,
    /// Files whose companion a thread is building now.
    building: std::collections::HashSet<PathBuf>,
    uid: u32,
    gid: u32,
    /// The targets of the requests in progress; `insert` drops nothing under them.
    holding: Vec<PathBuf>,
    /// `--write`: the files open for writing, by handle number.
    handles: HashMap<u64, edit::Handle>,
    next_fh: u64,
}

fn stamp_of(md: &fs::Metadata) -> (i64, u64) {
    (md.mtime() * 1_000_000_000 + md.mtime_nsec(), md.len())
}

fn comp_bytes(c: &Comp) -> u64 {
    c.files.iter().chain(c.hidden.iter()).map(|(k, v)| (k.len() + v.len()) as u64).sum()
}

/// The key of folder `rel` in `.__duckeye/`: `%2F` and the path, with `%` as `%25` and `/` as `%2F`.
fn store_key(rel: &Path) -> String {
    let p = rel.to_string_lossy();
    format!("%2F{}", p.replace('%', "%25").replace('/', "%2F"))
}

fn store_unkey(key: &str) -> Option<PathBuf> {
    let k = key.strip_prefix("%2F")?;
    let (mut out, mut i) = (String::new(), 0);
    let b = k.as_bytes();
    while i < b.len() {
        if k[i..].starts_with("%2F") {
            out.push('/');
            i += 3;
        } else if k[i..].starts_with("%25") {
            out.push('%');
            i += 3;
        } else if b[i] == b'%' {
            return None;
        } else {
            let ch = k[i..].chars().next()?;
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    if out.starts_with('/') || out.split('/').any(|s| s == ".." || s == "." || (s.is_empty() && !out.is_empty())) {
        return None;
    }
    Some(PathBuf::from(out))
}

/// The views of one file, built outside the file system's lock.
fn build_model(db: &Connection, model: Model, p: &str) -> Result<Comp, String> {
    match model {
        Model::Doc(r) => build_doc(db, r, p),
        Model::Ast(l) => build_ast(db, p, l),
        Model::Log => build_log(p),
        Model::Data(d) => build_data(db, d, p),
    }
}

/// D11 (spec 4.6): a file read as MODEL, or as MODEL:SUB (`spec`). The views keep the model's
/// own layout; `as/MODEL/X` reads `X`, then `MODEL/X`, of this companion.
fn build_as(db: &Connection, cfg: &Cfg, p: &str, spec: &str, md: &fs::Metadata) -> Comp {
    let name = file_name(p);
    load_exts(db, cfg);
    let mut c = if md.len() > cfg.max_file {
        Err(format!("the file is {} MB, more than --max-file-mb {}", md.len() >> 20, cfg.max_file >> 20))
    } else if let Some(sub) = spec.strip_prefix("log:") {
        build_log_fmt(&cfg.cli, p, sub)
    } else {
        model_of_fmt(spec).and_then(|m| build_model(db, m, p))
    }
    .unwrap_or_else(|e| {
        let model = model_of_fmt(spec).map(model_name).unwrap_or("none");
        let mut c = Comp::new(model, p);
        c.files.insert("error.txt".into(), format!("{e}\n").into_bytes());
        // The table is empty with its header, so a script that reads it still parses.
        if model == "log" {
            c.files.insert("log.tsv".into(), render_tsv(&strs(&LOG_COLS), &Vec::new()).into_bytes());
        }
        c
    });
    if !c.files.contains_key("error.txt") {
        let ext = Path::new(&name).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        readmes(&mut c, &name, false, &ext);
    } else {
        c.files.insert("README.md".into(), format!("# as/{spec}/ of `{name}`\n\nThe reader failed: see error.txt.\n").into_bytes());
    }
    c.files.retain(|k, _| !k.starts_with("dynamic/") && !k.starts_with("bin/"));
    c.stamp = stamp_of(md);
    c
}

/// The models `as/` lists, and the formats `as/MODEL/fmt/` lists.
const AS_MODELS: [&str; 4] = ["doc", "ast", "log", "data"];
fn as_formats(db: &Connection, cfg: &Cfg, model: &str) -> Vec<String> {
    let v: &[&str] = match model {
        "doc" => &["markdown", "docx", "odt", "epub", "rst"],
        "data" => &["csv", "tsv", "parquet", "json", "jsonl", "yaml", "xlsx", "duckdb", "sqlite"],
        "ast" => &["py", "rs", "go", "js", "ts", "c", "cpp", "java", "rb", "sh", "sql", "lua", "php", "swift", "kt", "cs", "zig"],
        "log" => {
            load_exts(db, cfg);
            return query(db, "SELECT format FROM duck_hunt_formats() ORDER BY 1")
                .map(|(_, r)| r.into_iter().filter_map(|x| x[0].clone()).collect())
                .unwrap_or_default();
        }
        _ => &[],
    };
    v.iter().filter(|f| model_of_fmt(&format!("{model}:{f}")).is_ok()).map(|f| f.to_string()).collect()
}

/// Where a path under a companion falls in `as/` (spec 4.6).
enum AsPath {
    Root,
    Model(String),
    Fmt(String),
    /// The model spec (`log` or `log:pytest_json`) and the path inside it.
    In(String, String),
}

fn as_path(p: &str) -> Option<AsPath> {
    let rest = if p == "as" { return Some(AsPath::Root) } else { p.strip_prefix("as/")? };
    let (m, rest) = rest.split_once('/').unwrap_or((rest, ""));
    if !AS_MODELS.contains(&m) {
        return None;
    }
    if rest.is_empty() {
        return Some(AsPath::Model(m.into()));
    }
    if rest == "fmt" {
        return Some(AsPath::Fmt(m.into()));
    }
    if let Some(r) = rest.strip_prefix("fmt/") {
        let (sub, inner) = r.split_once('/').unwrap_or((r, ""));
        if sub.is_empty() || model_of_fmt(&format!("{m}:{sub}")).is_err() && m != "log" {
            return None;
        }
        return Some(AsPath::In(format!("{m}:{sub}"), inner.into()));
    }
    Some(AsPath::In(m.into(), rest.into()))
}

/// Test support: a build of `probe-*` counts the builds that run at once (by source root) and
/// takes 100 ms; a build of `boom-*` panics.
#[cfg(test)]
static PROBE: std::sync::Mutex<BTreeMap<String, (usize, usize)>> = std::sync::Mutex::new(BTreeMap::new());

#[cfg(test)]
struct ProbeGuard(Option<String>);

#[cfg(test)]
impl Drop for ProbeGuard {
    fn drop(&mut self) {
        if let Some(k) = &self.0 {
            PROBE.lock().unwrap().get_mut(k).unwrap().0 -= 1;
        }
    }
}

#[cfg(test)]
fn test_probe(root: &Path, name: &str) -> ProbeGuard {
    if name.starts_with("boom-") {
        panic!("a build that panics, for a test");
    }
    if !name.starts_with("probe-") {
        return ProbeGuard(None);
    }
    let k = root.to_string_lossy().to_string();
    {
        let mut m = PROBE.lock().unwrap();
        let e = m.entry(k.clone()).or_default();
        e.0 += 1;
        e.1 = e.1.max(e.0);
    }
    std::thread::sleep(Duration::from_millis(100));
    ProbeGuard(Some(k))
}

fn build_file(db: &Connection, cfg: &Cfg, root: &Path, rel: &Path, abs: &Path, md: &fs::Metadata) -> Option<Comp> {
    let name = rel.file_name()?.to_string_lossy().to_string();
    #[cfg(test)]
    let _probe = test_probe(root, &name);
    let pin = pin_of(root, rel);
    let p = abs.to_string_lossy().to_string();
    let Some(found) = model_for(root, rel) else {
        // D11: a file with no model still has a companion, with `as/` to read it as one.
        let mut c = Comp::new("none", &p);
        c.files.insert(
            "README.md".into(),
            format!(
                "# .@/{name}/\n\nduckeye has no default model for `{name}`. Read it as one under `as/`:\n\n\
- `as/log/log.tsv`, `as/log/fmt/FORMAT/log.tsv` (a duck_hunt format)\n\
- `as/doc/fmt/markdown/doc.md`\n- `as/data/fmt/jsonl/data.tsv` (also csv, tsv, json, parquet, yaml, xlsx)\n\
- `as/ast/fmt/LANG/outline.tsv`\n\nOr pin a format: `duckeyefs set -f FORMAT {name}` (`.@/.duckeye/bin/set-format`).\n"
            )
            .into_bytes(),
        );
        c.stamp = stamp_of(md);
        c.pin = pin;
        return Some(c);
    };
    let model = match found {
        Ok(m) => m,
        Err(e) => {
            let mut c = Comp::new("none", &p);
            c.files.insert("error.txt".into(), format!("{e}\n").into_bytes());
            c.files.insert("README.md".into(), format!("# .@/{name}/\n\nduckeye could not read this file: see error.txt.\n").into_bytes());
            c.stamp = stamp_of(md);
            c.pin = pin;
            return Some(c);
        }
    };
    let t = Instant::now();
    let built = if md.len() > cfg.max_file {
        Err(format!("the file is {} MB, more than --max-file-mb {}", md.len() >> 20, cfg.max_file >> 20))
    } else {
        if !matches!(model, Model::Log) {
            load_exts(db, cfg);
        }
        build_model(db, model, &p)
    };
    let st = stamp_of(md);
    let mut c = match built {
        Ok(c) => c,
        Err(e) => {
            log_line(cfg, &format!("error in {}: {}", rel.display(), e.lines().next().unwrap_or("")));
            let mut c = Comp::new(model_name(model), &p);
            c.files.insert("error.txt".into(), format!("{e}\n").into_bytes());
            c.files.insert("README.md".into(), format!("# .@/{name}/\n\nduckeye could not read this file: see error.txt.\n").into_bytes());
            c.stamp = st;
            c.pin = pin;
            return Some(c);
        }
    };
    c.stamp = st;
    c.pin = pin;
    let ext = Path::new(&name).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    readmes(&mut c, &name, cfg.bin, &ext);
    c.files.insert("dynamic/README.md".into(), DYNAMIC_README.as_bytes().to_vec());
    if cfg.bin {
        let lang = if let Model::Ast(l) = model { Some(l) } else { None };
        verbs(&mut c, &cfg.cli, &cfg.duckdb, &[p.clone()], lang);
    }
    top_links(&mut c);
    if cfg.write != Write::Off {
        if let Some(lang) = edit::lang_of(model) {
            edit::editable(&mut c, lang, cfg.write);
        }
    }
    log_line(cfg, &format!("built {} views of {} in {:.1} ms", c.files.len() + c.hidden.len(), rel.display(), t.elapsed().as_secs_f64() * 1e3));
    Some(c)
}

impl Core {
    fn ino(&mut self, n: Node) -> u64 {
        if let Some(i) = self.inos.get(&n) {
            return *i;
        }
        self.nodes.push(n.clone());
        let i = self.nodes.len() as u64;
        self.inos.insert(n, i);
        i
    }
    fn node(&self, ino: u64) -> Option<Node> {
        self.nodes.get((ino as usize).wrapping_sub(1)).cloned()
    }
    fn abs(&self, rel: &Path) -> PathBuf {
        self.src.join(rel)
    }
    /// The server refuses its own mount point, `/proc`, `/sys` and `/dev`.
    fn refused(&self, rel: &Path) -> bool {
        if !self.cfg.serve {
            return false;
        }
        let a = self.abs(rel);
        a.starts_with(&self.cfg.mnt) || ["/proc", "/sys", "/dev"].iter().any(|d| a.starts_with(d))
    }
    /// A real folder, not a link to one.
    fn real_dir(&self, rel: &Path) -> bool {
        !self.refused(rel) && fs::symlink_metadata(self.abs(rel)).is_ok_and(|m| m.is_dir())
    }
    /// Whether folder `dir` gets a `.@`: companions are on and it has no real `.@`.
    fn dot_here(&self, dir: &Path) -> bool {
        !self.off && fs::symlink_metadata(self.abs(&dir.join(self.cfg.layout.entry()))).is_err()
    }

    /// What the generated link `dir/name` shows: a folder, or in layout c also a file.
    fn link_of(&self, dir: &Path, name: &str) -> Option<PathBuf> {
        if !self.dot_here(dir) || !self.real_dir(dir) {
            return None;
        }
        let entry = self.cfg.layout.entry();
        // Layout b also answers to `.@` (not listed), so layout a's paths work as a fallback (#161).
        if name == entry || (self.cfg.layout == layout::Layout::B && name == DOT) {
            return Some(dir.to_path_buf());
        }
        let file = name.strip_suffix(entry).filter(|f| self.cfg.layout == layout::Layout::C && !f.starts_with('.'))?;
        let real = fs::symlink_metadata(self.abs(&dir.join(name))).is_ok();
        let file = dir.join(file);
        (!real && self.abs(&file).is_file()).then_some(file)
    }

    /// Whether a companion is a database's, whose `data/` holds its own names.
    fn is_db(&self, rel: &Path) -> bool {
        self.comps.get(rel).is_some_and(|c| c.attach.is_some())
    }

    /// Layout b: a real entry named like the folder's own companion (`folder`) wins the name, as
    /// a real `README.md` does. The folder's own companion is then at `.@/.@/` (#161).
    fn folder_shadowed(&self, dir: &Path) -> bool {
        let c = dir.join(self.cfg.layout.folder());
        self.cfg.layout == layout::Layout::B
            && fs::symlink_metadata(self.abs(&c)).is_ok()
            && self.has_comp(&c)
            && (!self.abs(&c).is_dir() || (self.real_dir(&c) && self.dot_here(&c)))
    }

    /// The target of the link `p` at a companion's top, in the layout's names.
    fn top_target(&self, rel: &Path, p: &str) -> Option<String> {
        let t = self.comps.get(rel)?.links.get(p)?;
        Some(if self.cfg.layout.plain() { layout::outer_path(t, self.is_db(rel)) } else { t.clone() })
    }

    /// Files under `rel` (or `rel` itself) whose companion is missing or out of date.
    fn stale(&self, rel: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        if self.abs(rel).is_dir() {
            self.walk(rel, &mut files);
        } else {
            files.push(rel.to_path_buf());
        }
        files
            .into_iter()
            .filter(|f| match fs::metadata(self.abs(f)) {
                Ok(md) => model_for(&self.src, f).is_some() && !self.fresh(f, &md),
                Err(_) => false,
            })
            .collect()
    }

    fn touch(&mut self, rel: &Path) {
        self.tick += 1;
        self.used.insert(rel.to_path_buf(), self.tick);
    }

    fn insert(&mut self, rel: PathBuf, mut c: Comp) {
        if self.cfg.layout.plain() {
            layout::readmes(&mut c, self.cfg.layout);
        }
        self.touch(&rel);
        self.comps.insert(rel.clone(), c);
        let mut total: u64 = self.comps.values().map(comp_bytes).sum();
        if total <= self.cfg.cache {
            return;
        }
        // Never a view that a request in progress needs: a folder's view needs all of its
        // files at once, so a smaller cache would drop and build them without end.
        let free = |p: &Path| p != rel && !self.holding.iter().any(|h| p.starts_with(h));
        let mut order: Vec<(u64, PathBuf)> = self.used.iter().filter(|(p, _)| free(p)).map(|(p, t)| (*t, p.clone())).collect();
        order.sort();
        for (_, p) in order {
            if total <= self.cfg.cache {
                break;
            }
            if let Some(c) = self.comps.remove(&p) {
                total -= comp_bytes(&c);
                log_line(&self.cfg, &format!("dropped {} from the cache", p.display()));
            }
            self.used.remove(&p);
        }
    }

    /// Files under `dir` (relative to the source root) that have a model; names starting with `.` left out.
    fn walk(&self, dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = fs::read_dir(self.abs(dir)) else { return };
        let mut names: Vec<(String, bool)> = rd.flatten().map(|e| (e.file_name().to_string_lossy().to_string(), e.file_type().is_ok_and(|t| t.is_dir()))).collect();
        names.sort();
        for (n, d) in names {
            if n.starts_with('.') {
                continue;
            }
            let rel = dir.join(&n);
            if d {
                self.walk(&rel, out);
            } else if model_for(&self.src, &rel).is_some() {
                out.push(rel);
            }
        }
    }

    /// Whether `rel` has a companion: a folder, or a file with a model.
    fn has_comp(&self, rel: &Path) -> bool {
        let a = self.abs(rel);
        if a.is_dir() {
            return true;
        }
        // D11: every regular file has a companion (one with no model lists README.md and as/).
        a.is_file() && !rel.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
    }

    /// Whether the built companion of file `rel` is current: same size and time, same pin.
    fn fresh(&self, rel: &Path, md: &fs::Metadata) -> bool {
        self.comps.get(rel).is_some_and(|c| c.stamp == stamp_of(md) && c.pin == pin_of(&self.src, rel))
    }

    fn ensure(&mut self, rel: &Path) -> bool {
        let abs = self.abs(rel);
        let Ok(md) = fs::metadata(&abs) else { return false };
        if md.is_dir() {
            let mut kids = Vec::new();
            self.walk(rel, &mut kids);
            let mut st = (0i64, kids.len() as u64);
            for k in &kids {
                if !self.ensure(k) {
                    continue;
                }
                if let Ok(m) = fs::metadata(self.abs(k)) {
                    st.0 = st.0.max(stamp_of(&m).0);
                    st.1 += m.len();
                }
                // A changed pin changes a file's model, so the folder's views too.
                if let Some(c) = self.comps.get(k) {
                    st.1 = st.1.wrapping_add(c.pin.as_deref().map_or(0, |v| v.bytes().map(u64::from).sum::<u64>() << 32));
                }
            }
            if self.comps.get(rel).is_some_and(|c| c.stamp == st) {
                self.touch(rel);
                return true;
            }
            let t = Instant::now();
            let c = self.build_folder(rel, &kids, st);
            log_line(&self.cfg, &format!("built folder {} ({} files) in {:.1} ms", rel.display(), kids.len(), t.elapsed().as_secs_f64() * 1e3));
            self.insert(rel.to_path_buf(), c);
            return true;
        }
        if self.fresh(rel, &md) {
            self.touch(rel);
            return true;
        }
        match build_file(&self.db, &self.cfg, &self.src, rel, &abs, &md) {
            Some(c) => {
                self.insert(rel.to_path_buf(), c);
                true
            }
            None => false,
        }
    }

    fn build_folder(&self, rel: &Path, kids: &[PathBuf], st: (i64, u64)) -> Comp {
        let mut c = Comp::new("folder", &self.abs(rel).to_string_lossy());
        c.stamp = st;
        c.kids = kids.to_vec();
        let mut rows: Rows = Vec::new();
        let mut logs: Rows = Vec::new();
        let mut models: BTreeMap<&str, usize> = BTreeMap::new();
        for k in kids {
            let Some(kc) = self.comps.get(k) else { continue };
            *models.entry(kc.model).or_insert(0) += 1;
            let f = k.strip_prefix(rel).unwrap_or(k).to_string_lossy().to_string();
            rows.extend(outline_rows(kc, &f));
            if kc.model == "log" {
                if let Some(b) = kc.files.get("log.tsv") {
                    for l in String::from_utf8_lossy(b).lines().skip(1) {
                        let mut v: Vec<Option<String>> = l.split('\t').map(|x| Some(x.to_string())).collect();
                        v[0] = Some(f.clone());
                        logs.push(v);
                    }
                }
            }
        }
        put_outline(&mut c, &rows);
        if self.has_log(kids) {
            let cols = strs(&LOG_COLS);
            c.files.insert("log.tsv".into(), render_tsv(&cols, &logs).into_bytes());
            c.hidden.insert("log.json".into(), render_jsonl(&cols, &logs).into_bytes());
        }
        let name = format!("`{}`", self.abs(rel).components().collect::<PathBuf>().display());
        let mut s = format!("# Folder companion of {name}\n\nTables and queries over every file under this folder that duckeye reads ({} files, recursive).\n\n", kids.len());
        for (m, n) in &models {
            s += &format!("- {m}: {n} files\n");
        }
        let ex = kids.first().map(|k| k.strip_prefix(rel).unwrap_or(k).to_path_buf()).unwrap_or_default();
        let ex_parent = ex.parent().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
        let ex_name = ex.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
        let ex_path = if ex_parent.is_empty() { format!("../{ex_name}/") } else { format!("../{ex_parent}/{ex_name}/") };
        s += "\n## Views\n\n- `outline.tsv` (also `.json`, `.md`): every file's outline, one header; the `file` column is relative to this folder, \
and `unit` is relative to that file's companion.\n";
        if !logs.is_empty() {
            s += "- `log.tsv` (also `.json`): every log's entries.\n";
        }
        s += &format!(
            "- `dynamic/TERMS/hits`: a query over every file; each header starts with the file. See `dynamic/README.md`.\n\n\
This companion is the `.@/` inside the folder's own `.@/`. The folder's files and subfolders sit next to it: for example \
`{ex_path}` holds a file's `README.md`, `outline.tsv` and the rest.\n"
        );
        if self.cfg.bin {
            s += "\n## Verbs\n\n- `bin/search WORDS...`: `dynamic/text:WORDS/hits` over every file.\n- `bin/select SELECTOR`: over every code file and document.\n\
- `bin/duckeye ARGS...`: the CLI on every file.\n";
        }
        c.files.insert("README.md".into(), s.into_bytes());
        c.files.insert("dynamic/README.md".into(), DYNAMIC_README.as_bytes().to_vec());
        if self.cfg.bin {
            let files: Vec<String> = kids.iter().map(|k| self.abs(k).to_string_lossy().to_string()).collect();
            verbs(&mut c, &self.cfg.cli, &self.cfg.duckdb, &files, None);
        }
        c
    }

    /// Make sure `p` inside the companion of `rel` exists as a file (in files or hidden) or a folder.
    fn entry(&mut self, rel: &Path, p: &str) -> Option<Ent> {
        if p.is_empty() {
            return self.has_comp(rel).then_some(Ent::Dir);
        }
        if !self.ensure(rel) {
            return None;
        }
        if let Some(a) = as_path(p) {
            return self.as_entry(rel, p, a);
        }
        if let Some(t) = self.top_target(rel, p) {
            return Some(Ent::Link(t.len()));
        }
        if self.cfg.layout.plain() && p != "dynamic/README.md" && p.starts_with("dynamic/") && p.ends_with("/README.md") {
            self.comps.get_mut(rel)?.hidden.insert(p.to_string(), layout::RESULTS_README.into());
        }
        {
            let c = self.comps.get(rel)?;
            if let Some(b) = c.files.get(p).or_else(|| c.hidden.get(p)) {
                if p.starts_with('_') {
                    return None;
                }
                return Some(Ent::File(b.len() as u64, p.starts_with("bin/") && !p.ends_with(".md")));
            }
            if c.is_dir(p) {
                return Some(Ent::Dir);
            }
        }
        if let Some(q) = p.strip_prefix("dynamic/") {
            return self.dynamic(rel, q);
        }
        // A unit by key: MODEL/KIND/KEY[.fmt] or MODEL/KEY[.fmt].
        let c = self.comps.get(rel)?;
        let (m, rest) = p.split_once('/')?;
        if m != c.model {
            return None;
        }
        let kinds: Vec<&str> = KIND_MEANS.iter().map(|(k, _)| *k).collect();
        let (kind, key) = match rest.split_once('/') {
            Some((k, key)) if kinds.contains(&k) => (Some(k), key),
            Some(_) => return None,
            None => (None, rest),
        };
        if key.contains('/') {
            return None;
        }
        let key_un = if m == "data" { pct(&unpct(key)) } else { key.to_string() };
        let mut found = resolve(c, kind, &key_un);
        let mut fmt = String::new();
        if found.first().is_none_or(|&i| c.units[i].key != key_un) {
            // Not an exact key: take a known format off the end and try again.
            if let Some((base, f)) = key_un.rsplit_once('.') {
                let r = resolve(c, kind, base);
                if r.len() == 1 && c.hidden.contains_key(&format!("{}.{f}", c.unit_path(r[0]))) {
                    found = r;
                    fmt = format!(".{f}");
                }
            }
        }
        let bytes = match found.len() {
            0 => return None,
            1 => {
                let up = c.unit_path(found[0]) + &fmt;
                c.files.get(&up).or_else(|| c.hidden.get(&up))?.clone()
            }
            _ => match_list(c, key, &found),
        };
        let n = bytes.len() as u64;
        self.comps.get_mut(rel)?.hidden.insert(p.to_string(), bytes);
        Some(Ent::File(n, false))
    }

    /// The companion `as/SPEC/` of file `rel`, built on first use and rebuilt when the file changes.
    fn as_comp(&mut self, rel: &Path, spec: &str) -> Option<&Comp> {
        let md = fs::metadata(self.abs(rel)).ok()?;
        if !md.is_file() {
            return None;
        }
        let key = (rel.to_path_buf(), spec.to_string());
        if self.as_comps.get(&key).is_none_or(|c| c.stamp != stamp_of(&md)) {
            let t = Instant::now();
            let c = build_as(&self.db, &self.cfg, &self.abs(rel).to_string_lossy(), spec, &md);
            log_line(&self.cfg, &format!("built as/{spec} of {} in {:.1} ms", rel.display(), t.elapsed().as_secs_f64() * 1e3));
            self.as_comps.insert(key.clone(), c);
        }
        self.as_comps.get(&key)
    }

    /// The listing of an `as/` folder, or None when it is not one.
    fn as_list(&mut self, rel: &Path, p: &str) -> Option<Vec<(String, bool)>> {
        if !fs::metadata(self.abs(rel)).is_ok_and(|m| m.is_file()) {
            return None;
        }
        Some(match as_path(p)? {
            AsPath::Root => AS_MODELS.iter().map(|m| (m.to_string(), true)).collect(),
            AsPath::Fmt(m) => as_formats(&self.db, &self.cfg, &m).into_iter().map(|f| (f, true)).collect(),
            AsPath::Model(m) => {
                let mut v = self.as_inner_list(rel, &m, "")?;
                v.push(("fmt".into(), true));
                v
            }
            AsPath::In(spec, inner) => self.as_inner_list(rel, &spec, &inner)?,
        })
    }

    fn as_inner_list(&mut self, rel: &Path, spec: &str, inner: &str) -> Option<Vec<(String, bool)>> {
        let model = spec.split(':').next().unwrap_or(spec).to_string();
        let c = self.as_comp(rel, spec)?;
        let mut v = c.children(inner);
        if inner.is_empty() {
            // The model folder's own views are shown at as/MODEL/, without "MODEL/".
            v.retain(|(n, _)| *n != model);
            for e in c.children(&model) {
                if !v.iter().any(|(n, _)| *n == e.0) {
                    v.push(e);
                }
            }
        } else if v.is_empty() {
            v = c.children(&format!("{model}/{inner}"));
        }
        if v.is_empty() && !inner.is_empty() {
            return None;
        }
        Some(v)
    }

    fn as_entry(&mut self, rel: &Path, p: &str, a: AsPath) -> Option<Ent> {
        if !fs::metadata(self.abs(rel)).is_ok_and(|m| m.is_file()) {
            return None;
        }
        let (spec, inner) = match a {
            AsPath::Root | AsPath::Model(_) => return Some(Ent::Dir),
            AsPath::Fmt(m) => {
                let _ = m;
                return Some(Ent::Dir);
            }
            AsPath::In(spec, inner) => (spec, inner),
        };
        if let Some(sub) = spec.strip_prefix("log:") {
            let known = as_formats(&self.db, &self.cfg, "log");
            if !known.is_empty() && !known.iter().any(|f| f == sub) {
                return None;
            }
        }
        if inner.is_empty() {
            return Some(Ent::Dir);
        }
        let model = spec.split(':').next().unwrap_or(&spec).to_string();
        let c = self.as_comp(rel, &spec)?;
        let alt = format!("{model}/{inner}");
        let bytes = c.files.get(&inner).or_else(|| c.hidden.get(&inner)).or_else(|| c.files.get(&alt)).or_else(|| c.hidden.get(&alt)).cloned();
        match bytes {
            Some(b) => {
                let n = b.len() as u64;
                self.comps.get_mut(rel)?.hidden.insert(p.to_string(), b);
                Some(Ent::File(n, false))
            }
            None if c.is_dir(&inner) || c.is_dir(&alt) => Some(Ent::Dir),
            None => None,
        }
    }

    /// `dynamic/` below a companion: `q` is the part after `dynamic/`.
    fn dynamic(&mut self, rel: &Path, q: &str) -> Option<Ent> {
        let parts: Vec<&str> = q.split('/').collect();
        let (terms, result) = match parts.last() {
            Some(l) if RESULTS.contains(l) || *l == "error.txt" => (&parts[..parts.len() - 1], Some(*l)),
            _ => (&parts[..], None),
        };
        if terms.is_empty() {
            return None;
        }
        let folder = format!("dynamic/{}", terms.join("/"));
        let parsed = parse_terms(terms);
        let Some(result) = result else { return Some(Ent::Dir) };
        match (&parsed, result) {
            (Err(_), "error.txt") | (Ok(_), _) => {}
            _ => return None,
        }
        let files: BTreeMap<&str, Vec<u8>> = match parsed {
            Err(e) => BTreeMap::from([("error.txt", format!("{e}{FIELDS_HELP}").into_bytes())]),
            Ok(t) => {
                let c = self.comps.get(rel)?;
                let mut parts: Vec<(&Comp, String, Res)> = Vec::new();
                let mut err = None;
                if c.model == "folder" {
                    for k in &c.kids {
                        let Some(kc) = self.comps.get(k) else { continue };
                        if kc.files.contains_key("error.txt") {
                            continue;
                        }
                        let f = k.strip_prefix(rel).unwrap_or(k).to_string_lossy().to_string();
                        // A term a model does not take skips that file.
                        if let Ok(r) = run_terms(kc, &t, &self.cfg.cli) {
                            parts.push((kc, f, r));
                        }
                    }
                } else {
                    match run_terms(c, &t, &self.cfg.cli) {
                        Ok(r) => parts.push((c, String::new(), r)),
                        Err(e) => err = Some(e),
                    }
                }
                match err {
                    Some(e) => BTreeMap::from([("error.txt", format!("{e}{FIELDS_HELP}").into_bytes())]),
                    None => render_result(&parts),
                }
            }
        };
        let want = files.get(result).map(|b| b.len() as u64);
        let c = self.comps.get_mut(rel)?;
        for (k, v) in files {
            c.hidden.insert(format!("{folder}/{k}"), v);
        }
        want.map(|n| Ent::File(n, false))
    }

    fn attr_real(&self, ino: u64, md: &fs::Metadata) -> FileAttr {
        let kind = if md.file_type().is_symlink() {
            FileType::Symlink
        } else if md.is_dir() {
            FileType::Directory
        } else {
            FileType::RegularFile
        };
        FileAttr {
            ino,
            size: md.len(),
            blocks: md.blocks(),
            atime: md.accessed().unwrap_or(UNIX_EPOCH),
            mtime: md.modified().unwrap_or(UNIX_EPOCH),
            ctime: md.modified().unwrap_or(UNIX_EPOCH),
            crtime: md.modified().unwrap_or(UNIX_EPOCH),
            kind,
            perm: if md.file_type().is_symlink() { 0o777 } else { (md.mode() & 0o555) as u16 },
            nlink: 1,
            uid: md.uid(),
            gid: md.gid(),
            rdev: 0,
            blksize: 4096,
            flags: 0,
        }
    }
    fn attr_view(&self, ino: u64, dir: bool, size: u64, mtime: SystemTime, exec: bool) -> FileAttr {
        FileAttr {
            ino,
            size,
            blocks: size.div_ceil(512),
            atime: mtime,
            mtime,
            ctime: mtime,
            crtime: mtime,
            kind: if dir { FileType::Directory } else { FileType::RegularFile },
            perm: if dir || exec { 0o555 } else { 0o444 },
            nlink: if dir { 2 } else { 1 },
            uid: self.uid,
            gid: self.gid,
            rdev: 0,
            blksize: 4096,
            flags: 0,
        }
    }

    fn attr_link(&self, ino: u64, len: usize, mtime: SystemTime) -> FileAttr {
        let mut a = self.attr_view(ino, false, len as u64, mtime, false);
        a.kind = FileType::Symlink;
        a.perm = 0o777;
        a
    }

    /// Where the link for `rel` points in mount mode: up to the root, then `.__duckeye/KEY`,
    /// then for a file its name, and in layout c for a folder its own companion.
    fn link_target(&self, rel: &Path) -> String {
        let file = self.cfg.layout == layout::Layout::C && self.abs(rel).is_file();
        let dir = if file { rel.parent().unwrap_or(Path::new("")) } else { rel };
        let tail = match rel.file_name() {
            Some(n) if file => format!("/{}", n.to_string_lossy()),
            _ if self.cfg.layout == layout::Layout::C => format!("/{}", layout::Layout::C.folder()),
            _ => String::new(),
        };
        let up = "../".repeat(dir.components().count());
        format!("{up}{STORE}/{}{tail}", store_key(dir))
    }

    fn attr_of(&mut self, ino: u64, n: &Node) -> Option<FileAttr> {
        match n {
            Node::Real(rel) => {
                if self.refused(rel) {
                    return None;
                }
                fs::symlink_metadata(self.abs(rel)).ok().map(|md| self.attr_real(ino, &md))
            }
            Node::Link(dir) => {
                let m = fs::metadata(self.abs(dir)).ok()?.modified().ok()?;
                Some(self.attr_link(ino, self.link_target(dir).len(), m))
            }
            Node::Store => {
                let m = fs::metadata(&self.src).ok()?.modified().ok()?;
                Some(self.attr_view(ino, true, 0, m, false))
            }
            Node::Readme => Some(self.attr_view(ino, false, SERVE_README.len() as u64, UNIX_EPOCH, false)),
            Node::Meta(dir, p) => {
                let m = fs::metadata(self.abs(dir)).ok()?.modified().ok()?;
                if Core::meta_dir(p) {
                    return Some(self.attr_view(ino, true, 0, m, false));
                }
                let b = self.meta_file(dir, p)?;
                Some(self.attr_view(ino, false, b.len() as u64, m, p.starts_with("bin/")))
            }
            Node::Dot(dir) => {
                let m = fs::metadata(self.abs(dir)).ok()?.modified().ok()?;
                Some(self.attr_view(ino, true, 0, m, false))
            }
            Node::View(rel, p) => {
                let m = fs::metadata(self.abs(rel)).ok()?.modified().ok()?;
                match self.entry(rel, p)? {
                    Ent::Dir => Some(self.attr_view(ino, true, 0, m, false)),
                    Ent::File(n, x) => {
                        let mut a = self.attr_view(ino, false, n, m, x);
                        if self.writable(&Node::View(rel.clone(), p.clone())).is_some() {
                            a.perm = 0o644;
                        }
                        Some(a)
                    }
                    Ent::Link(n) => Some(self.attr_link(ino, n, m)),
                }
            }
        }
    }

    fn do_lookup(&mut self, parent: u64, name: &str) -> Result<FileAttr, i32> {
        let pn = self.node(parent).ok_or(libc::ENOENT)?;
        let child = match pn {
            Node::Real(dir) => {
                if self.cfg.serve {
                    if dir.as_os_str().is_empty() && name == "README.md" {
                        Node::Readme
                    } else if name == DOT {
                        if !self.real_dir(&dir) {
                            return Err(libc::ENOENT);
                        }
                        Node::Dot(dir)
                    } else {
                        // The server answers folders only, and never a real file.
                        let c = dir.join(name);
                        if !self.real_dir(&c) {
                            return Err(libc::ENOENT);
                        }
                        Node::Real(c)
                    }
                } else if let Some(t) = self.link_of(&dir, name) {
                    Node::Link(t)
                } else if name == STORE && dir.as_os_str().is_empty() && !self.off {
                    Node::Store
                } else {
                    Node::Real(dir.join(name))
                }
            }
            Node::Store => {
                let p = store_unkey(name).ok_or(libc::ENOENT)?;
                if !self.real_dir(&p) || !self.dot_here(&p) {
                    return Err(libc::ENOENT);
                }
                Node::Dot(p)
            }
            Node::Dot(dir) => {
                // `.@/.@/` is the folder's own companion (its tables over every file under it).
                // `.@/SUB/` is the folder `SUB` as a folder: the companions of its entries, the
                // same node as `SUB/.@/`. Real names never start with `.`, so they never clash
                // with `.@` or `.duckeye`.
                let c = dir.join(name);
                if name == self.cfg.layout.folder() && !self.folder_shadowed(&dir) {
                    Node::View(dir, String::new())
                } else if self.cfg.layout == layout::Layout::B && name == DOT {
                    // The fallback: `.@/.@/` is the folder's own companion, as in layout a, even
                    // when a real file named `folder` wins that name.
                    Node::View(dir, String::new())
                } else if name == ".duckeye" && self.cfg.bin {
                    Node::Meta(dir, String::new())
                } else if self.cfg.layout == layout::Layout::B && name == "README.md" && !self.abs(&c).exists() {
                    Node::Meta(dir, name.into())
                } else if name.starts_with('.') || !self.has_comp(&c) {
                    return Err(libc::ENOENT);
                } else if self.abs(&c).is_dir() {
                    // A folder with a real `.@` has no companions, as at `SUB/.@`.
                    if !self.real_dir(&c) || !self.dot_here(&c) {
                        return Err(libc::ENOENT);
                    }
                    Node::Dot(c)
                } else {
                    Node::View(c, String::new())
                }
            }
            Node::View(rel, p) => {
                let name = if self.cfg.layout.plain() {
                    self.ensure(&rel);
                    layout::inner(&p, name, self.is_db(&rel))
                } else {
                    name
                };
                let p = layout::join(&p, name);
                Node::View(rel, p)
            }
            Node::Meta(dir, p) => Node::Meta(dir, if p.is_empty() { name.to_string() } else { format!("{p}/{name}") }),
            Node::Link(_) | Node::Readme => return Err(libc::ENOTDIR),
        };
        let ino = self.ino(child.clone());
        self.attr_of(ino, &child).ok_or(libc::ENOENT)
    }

    fn do_getattr(&mut self, ino: u64) -> Result<FileAttr, i32> {
        let n = self.node(ino).ok_or(libc::ENOENT)?;
        // An open file has the size of what is written to it, even after a rename in the source.
        if let Some(len) = self.handles.values().find(|h| h.ino == ino).map(|h| h.buf.len()) {
            let mut a = self.attr_view(ino, false, len as u64, SystemTime::now(), false);
            a.perm = 0o644;
            return Ok(a);
        }
        self.attr_of(ino, &n).ok_or(libc::ENOENT)
    }

    fn do_readlink(&mut self, ino: u64) -> Result<Vec<u8>, i32> {
        match self.node(ino).ok_or(libc::ENOENT)? {
            Node::Link(dir) => Ok(self.link_target(&dir).into_bytes()),
            Node::View(rel, p) if matches!(self.entry(&rel, &p), Some(Ent::Link(_))) => {
                self.top_target(&rel, &p).map(String::into_bytes).ok_or(libc::EINVAL)
            }
            Node::Real(rel) if !self.cfg.serve => {
                use std::os::unix::ffi::OsStrExt;
                fs::read_link(self.abs(&rel)).map(|t| t.as_os_str().as_bytes().to_vec()).map_err(|e| e.raw_os_error().unwrap_or(libc::EINVAL))
            }
            _ => Err(libc::EINVAL),
        }
    }

    fn do_read(&mut self, ino: u64, offset: i64, size: u32, fh: u64) -> Result<Vec<u8>, i32> {
        let n = self.node(ino).ok_or(libc::ENOENT)?;
        let slice = |b: &[u8]| {
            let a = (offset as usize).min(b.len());
            let z = (a + size as usize).min(b.len());
            b[a..z].to_vec()
        };
        if let Some(h) = self.handles.get(&fh) {
            return Ok(slice(&h.buf));
        }
        match n {
            Node::Real(rel) if !self.cfg.serve => {
                let mut buf = vec![0u8; size as usize];
                match fs::File::open(self.abs(&rel)).and_then(|f| f.read_at(&mut buf, offset as u64)) {
                    Ok(k) => Ok(buf[..k].to_vec()),
                    Err(e) => Err(e.raw_os_error().unwrap_or(libc::EIO)),
                }
            }
            Node::Readme => Ok(slice(SERVE_README.as_bytes())),
            Node::Meta(dir, p) => self.meta_file(&dir, &p).map(|b| slice(&b)).ok_or(libc::EISDIR),
            Node::View(rel, p) => {
                if !matches!(self.entry(&rel, &p), Some(Ent::File(..))) {
                    return Err(libc::ENOENT);
                }
                let c = self.comps.get(&rel).ok_or(libc::ENOENT)?;
                c.files.get(&p).or_else(|| c.hidden.get(&p)).map(|b| slice(b)).ok_or(libc::ENOENT)
            }
            _ => Err(libc::EISDIR),
        }
    }

    /// The names at the top of a folder's companion, with no file built. From the companion
    /// when every file is already built; else from the files' models: `log.tsv` is there when
    /// a file is a log (a log that builds with no entries would make it differ: not checked).
    /// Whether a folder of these files has a `log.tsv`, told from the names, so the listing
    /// before a build and the views after it agree. Its logs may hold no entry.
    fn has_log(&self, kids: &[PathBuf]) -> bool {
        kids.iter().any(|k| matches!(model_for(&self.src, k), Some(Ok(Model::Log))))
    }

    fn folder_list(&mut self, rel: &Path) -> Vec<(String, bool)> {
        if self.stale(rel).is_empty() && self.ensure(rel) {
            if let Some(c) = self.comps.get(rel) {
                return c.children("");
            }
        }
        let mut kids = Vec::new();
        self.walk(rel, &mut kids);
        let mut v = vec![("README.md".to_string(), false)];
        if self.cfg.bin {
            v.push(("bin".into(), true));
        }
        v.push(("dynamic".into(), true));
        if self.has_log(&kids) {
            v.push(("log.tsv".into(), false));
        }
        v.push(("outline.tsv".into(), false));
        v
    }

    fn do_readdir(&mut self, ino: u64) -> Result<Vec<(u64, FileType, String)>, i32> {
        let n = self.node(ino).ok_or(libc::ENOENT)?;
        let mut entries: Vec<(Node, FileType, String)> = Vec::new();
        match &n {
            Node::Real(dir) if self.cfg.serve => {
                // The server lists no real names, so no walk of it goes through the file system.
                if dir.as_os_str().is_empty() {
                    entries.push((Node::Readme, FileType::RegularFile, "README.md".into()));
                } else {
                    entries.push((Node::Dot(dir.clone()), FileType::Directory, DOT.into()));
                }
            }
            Node::Real(dir) => {
                let rd = fs::read_dir(self.abs(dir)).map_err(|_| libc::ENOTDIR)?;
                let mut names: Vec<(String, FileType)> = rd
                    .flatten()
                    .map(|e| {
                        let t = e.file_type().ok();
                        let k = match t {
                            Some(t) if t.is_symlink() => FileType::Symlink,
                            Some(t) if t.is_dir() => FileType::Directory,
                            _ => FileType::RegularFile,
                        };
                        (e.file_name().to_string_lossy().to_string(), k)
                    })
                    .collect();
                names.sort_by(|a, b| a.0.cmp(&b.0));
                if self.dot_here(dir) {
                    let entry = self.cfg.layout.entry();
                    entries.push((Node::Link(dir.clone()), FileType::Symlink, entry.into()));
                    if self.cfg.layout == layout::Layout::C {
                        for (n, _) in &names {
                            let shown = format!("{n}{entry}");
                            if let Some(t) = self.link_of(dir, &shown) {
                                entries.push((Node::Link(t), FileType::Symlink, shown));
                            }
                        }
                    }
                }
                for (name, kind) in names {
                    entries.push((Node::Real(dir.join(&name)), kind, name));
                }
            }
            Node::Store | Node::Link(_) | Node::Readme => {}
            Node::Meta(dir, p) => match p.as_str() {
                "" => {
                    entries.push((Node::Meta(dir.clone(), "bin".into()), FileType::Directory, "bin".into()));
                    entries.push((Node::Meta(dir.clone(), "config".into()), FileType::RegularFile, "config".into()));
                }
                "bin" => entries.push((Node::Meta(dir.clone(), "bin/set-format".into()), FileType::RegularFile, "set-format".into())),
                _ => return Err(libc::ENOTDIR),
            },
            Node::Dot(dir) => {
                let rd = fs::read_dir(self.abs(dir)).map_err(|_| libc::ENOTDIR)?;
                let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
                names.sort();
                // The folder's own companion, listed for `ls -a`; nothing is built to list it.
                if !self.folder_shadowed(dir) {
                    entries.push((Node::View(dir.clone(), String::new()), FileType::Directory, self.cfg.layout.folder().into()));
                }
                if self.cfg.layout == layout::Layout::B && !names.iter().any(|n| n == "README.md") {
                    entries.push((Node::Meta(dir.clone(), "README.md".into()), FileType::RegularFile, "README.md".into()));
                }
                for name in names {
                    let c = dir.join(&name);
                    if name.starts_with('.') || !self.has_comp(&c) {
                        continue;
                    }
                    if self.abs(&c).is_dir() {
                        if self.real_dir(&c) && self.dot_here(&c) {
                            entries.push((Node::Dot(c), FileType::Directory, name));
                        }
                    } else {
                        entries.push((Node::View(c, String::new()), FileType::Directory, name));
                    }
                }
            }
            Node::View(rel, p) => {
                let list: Vec<(String, bool)> = if p.is_empty() && !self.cfg.show {
                    Vec::new()
                } else if p.is_empty() && fs::metadata(self.abs(rel)).is_ok_and(|m| m.is_dir()) {
                    self.folder_list(rel)
                } else if let Some(q) = p.strip_prefix("dynamic/") {
                    let parts: Vec<&str> = q.split('/').collect();
                    match parse_terms(&parts) {
                        Ok(_) => RESULTS.iter().map(|r| (r.to_string(), false)).collect(),
                        Err(_) => vec![("error.txt".to_string(), false)],
                    }
                    .into_iter()
                    .chain(self.cfg.layout.plain().then(|| ("README.md".to_string(), false)))
                    .collect()
                } else if p == "as" || p.starts_with("as/") {
                    if !self.ensure(rel) {
                        return Err(libc::ENOENT);
                    }
                    self.as_list(rel, p).ok_or(libc::ENOENT)?
                } else {
                    if !self.ensure(rel) {
                        return Err(libc::ENOENT);
                    }
                    let mut v = self.comps.get(rel).map(|c| c.children(p)).unwrap_or_default();
                    // D11: every file's companion lists as/.
                    if p.is_empty() && fs::metadata(self.abs(rel)).is_ok_and(|m| m.is_file()) {
                        v.push(("as".into(), true));
                    }
                    v
                };
                let (plain, db) = (self.cfg.layout.plain(), self.is_db(rel));
                for (name, is_dir) in list {
                    if plain && layout::unlisted(p, &name) {
                        continue;
                    }
                    let cp = layout::join(p, &name);
                    let kind = if is_dir { FileType::Directory } else { FileType::RegularFile };
                    let shown = if plain { layout::outer(p, &name, db).to_string() } else { name };
                    entries.push((Node::View(rel.clone(), cp), kind, shown));
                }
                if p.is_empty() && self.cfg.show {
                    let links: Vec<String> = self.comps.get(rel).map(|c| c.links.keys().cloned().collect()).unwrap_or_default();
                    for name in links {
                        let shown = if plain { layout::outer("", &name, db).to_string() } else { name.clone() };
                        entries.push((Node::View(rel.clone(), name), FileType::Symlink, shown));
                    }
                }
            }
        }
        let mut all = vec![(ino, FileType::Directory, ".".to_string()), (ino, FileType::Directory, "..".to_string())];
        for (node, kind, name) in entries {
            all.push((self.ino(node), kind, name));
        }
        Ok(all)
    }
}

/// D12 (spec 4.7): the script at `.@/.duckeye/bin/set-format`. It only calls `duckeyefs set`,
/// so it works the same with no mount.
const SET_FORMAT_SH: &str = "#!/bin/sh\n# duckeyefs: pin a format to files (spec 4.7). Writes .duckeye-formats in the current folder.\n\
case ${1:-} in -h|--help|'') echo 'usage: set-format FORMAT FILE|GLOB...   (also --clear FILE..., --list)'; exit 0 ;; --clear|--list) exec duckeyefs set \"$@\" ;; esac\n\
exec duckeyefs set -f \"$@\"\n";

impl Core {
    /// The bytes of a file under `.@/.duckeye/`, or None for a folder or no such path.
    fn meta_file(&self, dir: &Path, p: &str) -> Option<Vec<u8>> {
        match p {
            "bin/set-format" => Some(SET_FORMAT_SH.as_bytes().to_vec()),
            "README.md" => Some(self.dot_readme(dir).into_bytes()),
            "config" => Some(pin_list(&self.abs(dir), &self.src).into_bytes()),
            _ => None,
        }
    }
    fn meta_dir(p: &str) -> bool {
        p.is_empty() || p == "bin"
    }
}

/// The pins in effect for folder `dir`: each `.duckeye-formats` from `dir` up to `root`,
/// nearest first, with its lines (what `duckeyefs set --list` prints).
fn pin_list(dir: &Path, root: &Path) -> String {
    let mut out = String::new();
    let mut d = dir.to_path_buf();
    loop {
        let f = d.join(PIN_FILE);
        if let Some(t) = read_pins(&f) {
            out += &format!("# {}\n", f.display());
            for l in t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
                out += l;
                out.push('\n');
            }
        }
        if d == root || !d.pop() {
            break;
        }
    }
    if out.is_empty() {
        out = format!("# no {PIN_FILE} applies here\n");
    }
    out
}

const SERVE_README: &str = "# duckeyefs companion server\n\n\
This folder serves duckeye's views by absolute path: `ABS/PATH/.@/NAME/...`. \
It lists nothing below this file, so no walk goes through it.\n\n\
Run `duckeyefs link SRC` to put a `.@` link in each folder of SRC, then read `SRC/.@/NAME/README.md`.\n";

/// The file system: each request runs on its own thread. A file's views are built outside
/// the lock, so a long build does not hold up a read of views that are already built.
struct Fs {
    core: std::sync::Arc<std::sync::Mutex<Core>>,
    /// How long the kernel keeps names and sizes: not at all when a write can change them.
    ttl: Duration,
}

#[derive(Clone, Copy)]
enum Op {
    Child,
    Attr,
    List,
}

/// The companion that a request on `ino` may build, if any.
fn build_target(core: &Core, ino: u64, op: Op) -> Option<PathBuf> {
    match (core.node(ino)?, op) {
        (Node::View(rel, _), Op::Child) => Some(rel),
        (Node::View(rel, p), Op::Attr) if !p.is_empty() => Some(rel),
        // A plain listing of a folder companion builds no file: see `folder_list`.
        (Node::View(rel, p), Op::List) if p.is_empty() && fs::metadata(core.abs(&rel)).is_ok_and(|m| m.is_dir()) => None,
        (Node::View(rel, p), Op::List) if !p.is_empty() || core.cfg.show => Some(rel),
        _ => None,
    }
}

/// How many builds run at once in the whole server. A folder build takes a place in line.
/// A read of one file takes a free place when no folder build waits, else the one spare place
/// that no folder build takes, so it waits for no folder: the server runs at most one build above the limit.
struct Slots {
    /// Places in use, the next ticket, the ticket that goes next, the spare place in use.
    m: std::sync::Mutex<(usize, u64, u64, bool)>,
    cv: std::sync::Condvar,
}

static SLOTS: Slots = Slots { m: std::sync::Mutex::new((0, 0, 0, false)), cv: std::sync::Condvar::new() };

fn build_limit() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get()).min(8))
}

struct Place(bool);

impl Place {
    /// A read of one file: an ordinary place when one is free and no folder build waits for
    /// one, else the spare place, else the first of the two to be free.
    fn take_one() -> Place {
        let mut m = SLOTS.m.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if m.0 < build_limit() && m.1 == m.2 {
                m.0 += 1;
                return Place(false);
            }
            if !m.3 {
                m.3 = true;
                return Place(true);
            }
            m = SLOTS.cv.wait(m).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn take() -> Place {
        let mut m = SLOTS.m.lock().unwrap_or_else(|e| e.into_inner());
        let ticket = m.1;
        m.1 += 1;
        while ticket != m.2 || m.0 >= build_limit() {
            m = SLOTS.cv.wait(m).unwrap_or_else(|e| e.into_inner());
        }
        m.0 += 1;
        m.2 += 1;
        SLOTS.cv.notify_all();
        Place(false)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut m = SLOTS.m.lock().unwrap_or_else(|e| e.into_inner());
        if self.0 {
            m.3 = false;
        } else {
            m.0 -= 1;
        }
        SLOTS.cv.notify_all();
    }
}

/// The `building` mark of one file: it goes away on every path, a panic too.
struct Mark<'a> {
    core: &'a std::sync::Mutex<Core>,
    f: &'a Path,
}

impl Drop for Mark<'_> {
    fn drop(&mut self) {
        self.core.lock().unwrap_or_else(|e| e.into_inner()).building.remove(self.f);
    }
}

/// A companion that only says the build failed, for a build that could not run or panicked.
fn failed_comp(root: &Path, rel: &Path, abs: &Path, md: &fs::Metadata, why: &str) -> Comp {
    let name = rel.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut c = Comp::new("none", &abs.to_string_lossy());
    c.files.insert("error.txt".into(), format!("{why}\n").into_bytes());
    c.files.insert("README.md".into(), format!("# .@/{name}/\n\nduckeye could not read this file: see error.txt.\n").into_bytes());
    c.stamp = stamp_of(md);
    c.pin = pin_of(root, rel);
    c
}

/// Build what `rel` needs without the lock: the stale files, on a few threads, each with a
/// connection of its own. A thread takes a file only when it starts it, and a file that
/// another thread builds is waited for, so no file is built twice.
/// `rel` stays on `holding` until the caller takes it off, after it has used the views.
fn prebuild(core: &std::sync::Arc<std::sync::Mutex<Core>>, rel: &Path) {
    core.lock().unwrap().holding.push(rel.to_path_buf());
    // Passes that start builds: the second takes a file that changed during the first. A folder
    // larger than the cache is never all fresh, so more passes cannot help; `ensure` finishes.
    let mut passes = 0;
    loop {
        let (todo, dbs, cfg, src, one) = {
            let c = core.lock().unwrap();
            let stale = c.stale(rel);
            if stale.is_empty() {
                return;
            }
            if stale.iter().all(|f| c.building.contains(f)) {
                drop(c);
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            if passes == 2 {
                return;
            }
            passes += 1;
            let dbs: Vec<Option<Connection>> = (0..stale.len().min(build_limit())).map(|_| c.db.try_clone().ok()).collect();
            let one = !c.abs(rel).is_dir();
            (stale, dbs, c.cfg.clone(), c.src.clone(), one)
        };
        let next = std::sync::atomic::AtomicUsize::new(0);
        let (todo, cfg, src, next) = (&todo, &cfg, &src, &next);
        std::thread::scope(|s| {
            for db in dbs {
                s.spawn(move || loop {
                    let Some(f) = todo.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) else { break };
                    let _place = if one { Place::take_one() } else { Place::take() };
                    let abs = src.join(f);
                    let Ok(md) = fs::metadata(&abs) else { continue };
                    {
                        let mut c = core.lock().unwrap();
                        if c.building.contains(f) || c.fresh(f, &md) {
                            continue;
                        }
                        c.building.insert(f.clone());
                    }
                    let _mark = Mark { core, f };
                    let built = match &db {
                        Some(db) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build_file(db, cfg, src, f, &abs, &md))).unwrap_or_else(|_| {
                            log_line(cfg, &format!("error in {}: the build panicked", f.display()));
                            Some(failed_comp(src, f, &abs, &md, "the build failed with an internal error"))
                        }),
                        None => Some(failed_comp(src, f, &abs, &md, "no database connection was free for this build")),
                    };
                    if let Some(comp) = built {
                        core.lock().unwrap().insert(f.clone(), comp);
                    }
                });
            }
        });
    }
}

impl Fs {
    /// Run `f` on a thread of its own, after building what the request on `ino` needs.
    fn run<F: FnOnce(&mut Core) + Send + 'static>(&self, ino: u64, op: Op, f: F) {
        let core = self.core.clone();
        std::thread::spawn(move || {
            let target = build_target(&core.lock().unwrap(), ino, op);
            if let Some(t) = &target {
                prebuild(&core, t);
            }
            let mut c = core.lock().unwrap();
            f(&mut c);
            if let Some(i) = target.and_then(|t| c.holding.iter().position(|h| *h == t)) {
                c.holding.swap_remove(i);
            }
        });
    }
}

impl Filesystem for Fs {
    fn lookup(&mut self, _req: &Request, parent: u64, name: &OsStr, reply: ReplyEntry) {
        let name = name.to_string_lossy().to_string();
        let ttl = self.ttl;
        self.run(parent, Op::Child, move |c| match c.do_lookup(parent, &name) {
            Ok(a) => reply.entry(&ttl, &a, 0),
            Err(e) => reply.error(e),
        });
    }

    fn getattr(&mut self, _req: &Request, ino: u64, _fh: Option<u64>, reply: ReplyAttr) {
        let ttl = self.ttl;
        self.run(ino, Op::Attr, move |c| match c.do_getattr(ino) {
            Ok(a) => reply.attr(&ttl, &a),
            Err(e) => reply.error(e),
        });
    }

    fn readlink(&mut self, _req: &Request, ino: u64, reply: ReplyData) {
        self.run(ino, Op::Attr, move |c| match c.do_readlink(ino) {
            Ok(b) => reply.data(&b),
            Err(e) => reply.error(e),
        });
    }

    fn read(&mut self, _req: &Request, ino: u64, fh: u64, offset: i64, size: u32, _flags: i32, _lock: Option<u64>, reply: ReplyData) {
        self.run(ino, Op::Attr, move |c| match c.do_read(ino, offset, size, fh) {
            Ok(b) => reply.data(&b),
            Err(e) => reply.error(e),
        });
    }

    // Writes. Without `--write` the mount is read-only and the kernel sends none of these.
    fn open(&mut self, _req: &Request, ino: u64, flags: i32, reply: ReplyOpen) {
        self.run(ino, Op::Attr, move |c| match c.do_open(ino, flags) {
            Ok((fh, direct)) => reply.opened(fh, if direct { fuser::consts::FOPEN_DIRECT_IO } else { 0 }),
            Err(e) => reply.error(e),
        });
    }

    fn write(&mut self, _req: &Request, _ino: u64, fh: u64, offset: i64, data: &[u8], _write_flags: u32, _flags: i32, _lock: Option<u64>, reply: ReplyWrite) {
        let r = self.core.lock().unwrap().do_write(fh, offset, data);
        match r {
            Ok(n) => reply.written(n),
            Err(e) => reply.error(e),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn setattr(&mut self, _req: &Request, ino: u64, _mode: Option<u32>, _uid: Option<u32>, _gid: Option<u32>, size: Option<u64>, _atime: Option<TimeOrNow>,
        _mtime: Option<TimeOrNow>, _ctime: Option<SystemTime>, fh: Option<u64>, _crtime: Option<SystemTime>, _chgtime: Option<SystemTime>, _bkuptime: Option<SystemTime>,
        _flags: Option<u32>, reply: ReplyAttr) {
        let ttl = self.ttl;
        self.run(ino, Op::Attr, move |c| {
            // Mode, owner and times are not kept. A real file of the source takes no change.
            let r = match c.node(ino) {
                Some(Node::View(..)) => size.map_or(Ok(()), |n| c.do_resize(ino, fh, n)).and_then(|()| c.do_getattr(ino)),
                _ => Err(libc::EROFS),
            };
            match r {
                Ok(a) => reply.attr(&ttl, &a),
                Err(e) => reply.error(e),
            }
        });
    }

    fn flush(&mut self, _req: &Request, ino: u64, fh: u64, _lock: u64, reply: ReplyEmpty) {
        self.run(ino, Op::Attr, move |c| match c.do_flush(fh) {
            Ok(()) => reply.ok(),
            Err(e) => reply.error(e),
        });
    }

    fn release(&mut self, _req: &Request, _ino: u64, fh: u64, _flags: i32, _lock: Option<u64>, _flush: bool, reply: ReplyEmpty) {
        self.core.lock().unwrap().do_release(fh);
        reply.ok();
    }

    // No new names and no removed ones: folders are read-only.
    fn create(&mut self, _req: &Request, _parent: u64, _name: &OsStr, _mode: u32, _umask: u32, _flags: i32, reply: fuser::ReplyCreate) {
        reply.error(libc::EROFS);
    }
    fn mknod(&mut self, _req: &Request, _parent: u64, _name: &OsStr, _mode: u32, _umask: u32, _rdev: u32, reply: ReplyEntry) {
        reply.error(libc::EROFS);
    }
    fn mkdir(&mut self, _req: &Request, _parent: u64, _name: &OsStr, _mode: u32, _umask: u32, reply: ReplyEntry) {
        reply.error(libc::EROFS);
    }
    fn symlink(&mut self, _req: &Request, _parent: u64, _name: &OsStr, _target: &Path, reply: ReplyEntry) {
        reply.error(libc::EROFS);
    }
    fn link(&mut self, _req: &Request, _ino: u64, _parent: u64, _name: &OsStr, reply: ReplyEntry) {
        reply.error(libc::EROFS);
    }
    fn unlink(&mut self, _req: &Request, _parent: u64, _name: &OsStr, reply: ReplyEmpty) {
        reply.error(libc::EROFS);
    }
    fn rmdir(&mut self, _req: &Request, _parent: u64, _name: &OsStr, reply: ReplyEmpty) {
        reply.error(libc::EROFS);
    }
    fn rename(&mut self, _req: &Request, _parent: u64, _name: &OsStr, _newparent: u64, _newname: &OsStr, _flags: u32, reply: ReplyEmpty) {
        reply.error(libc::EROFS);
    }

    fn readdir(&mut self, _req: &Request, ino: u64, _fh: u64, offset: i64, mut reply: ReplyDirectory) {
        self.run(ino, Op::List, move |c| match c.do_readdir(ino) {
            Ok(all) => {
                for (i, (ino, kind, name)) in all.into_iter().enumerate().skip(offset as usize) {
                    if reply.add(ino, (i + 1) as i64, kind, &name) {
                        break;
                    }
                }
                reply.ok()
            }
            Err(e) => reply.error(e),
        });
    }
}

fn on_path(prog: &str) -> bool {
    let last = prog.split_whitespace().last().unwrap_or(prog);
    if last.contains('/') {
        return Path::new(last).exists();
    }
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(last).is_file()))
}

struct Opts {
    foreground: bool,
    log: Option<PathBuf>,
    cache_mb: u64,
    max_file_mb: u64,
    bin: bool,
    hide: bool,
    all: bool,
    git_exclude: bool,
    write: Write,
    layout: layout::Layout,
    pos: Vec<String>,
}

const USAGE: &str = "usage:
  duckeyefs [--write=edit|views] [--layout a|b|c] [--hide] [--bin|--no-bin] [--cache-mb N] [--max-file-mb N] [--log FILE] [--foreground] SOURCE MOUNTPOINT
  duckeyefs serve [--write=edit|views] [--foreground] [--log FILE] [--cache-mb N] [--max-file-mb N] [--bin|--no-bin] [--hide]
  duckeyefs link [--all] [--no-git-exclude] SRC
  duckeyefs unlink SRC
  duckeyefs mount [--all] [--no-git-exclude] [serve options] [SRC]   serve if needed, then link SRC (default .)
  duckeyefs unmount [SRC]                                            unlink SRC (default .)
  duckeyefs status
  duckeyefs set -f FORMAT FILE|GLOB... | --clear FILE|GLOB... | --list   pin a format (./.duckeye-formats)
A source folder named serve, link, unlink, mount, unmount or status is written ./NAME.";

fn fail(msg: &str) -> ! {
    eprintln!("duckeyefs: {msg}");
    std::process::exit(2);
}

fn parse(args: &[String]) -> Opts {
    let mut o = Opts { foreground: false, log: None, cache_mb: 256, max_file_mb: 64, bin: true, hide: false, all: false, git_exclude: true, write: Write::Off, layout: layout::Layout::A, pos: Vec::new() };
    let mut it = args.iter();
    let num = |v: Option<&String>, what: &str| -> u64 { v.and_then(|s| s.parse().ok()).unwrap_or_else(|| fail(&format!("{what} needs a number"))) };
    while let Some(a) = it.next() {
        match a.as_str() {
            "--foreground" => o.foreground = true,
            "--log" => o.log = Some(PathBuf::from(it.next().unwrap_or_else(|| fail("--log needs a file")))),
            "--cache-mb" => o.cache_mb = num(it.next(), "--cache-mb"),
            "--max-file-mb" => o.max_file_mb = num(it.next(), "--max-file-mb"),
            "--bin" => o.bin = true,
            "--no-bin" => o.bin = false,
            "--hide" => o.hide = true,
            "--all" => o.all = true,
            "--no-git-exclude" => o.git_exclude = false,
            "--write=edit" => o.write = Write::Edit,
            "--write=views" => o.write = Write::Views,
            "--layout" => {
                o.layout = match it.next().map(String::as_str) {
                    Some("a") => layout::Layout::A,
                    Some("b") => layout::Layout::B,
                    Some("c") => layout::Layout::C,
                    _ => fail("--layout needs a, b or c"),
                }
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            s if s.starts_with('-') => fail(&format!("unknown option {s}\n{USAGE}")),
            _ => o.pos.push(a.clone()),
        }
    }
    o
}

/// The server's mount point: `$XDG_RUNTIME_DIR/duckeyefs`.
fn server_mnt() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d).join("duckeyefs"),
        _ => fail("XDG_RUNTIME_DIR is not set"),
    }
}

fn mounted(p: &Path) -> bool {
    let want = p.to_string_lossy().to_string();
    fs::read_to_string("/proc/self/mountinfo").is_ok_and(|s| {
        s.lines().any(|l| l.split(' ').nth(4).is_some_and(|m| m.replace("\\040", " ").replace("\\134", "\\") == want))
    })
}

/// Start again with `--foreground` in a new session, and wait for the mount.
fn detach(mnt: &Path, log: &Option<PathBuf>, what: &str) {
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe().unwrap_or_else(|_| fail("cannot find my own program"));
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    args.push("--foreground".into());
    let err = match log {
        Some(p) => fs::OpenOptions::new().create(true).append(true).open(p).map(std::process::Stdio::from).unwrap_or(std::process::Stdio::null()),
        None => std::process::Stdio::null(),
    };
    let mut cmd = Command::new(exe);
    cmd.args(&args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(err);
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn().unwrap_or_else(|e| fail(&format!("cannot start: {e}")));
    // Loading the DuckDB extensions comes before the mount and can take several seconds on a
    // cold disk, so wait up to 60 s and say so after 5 s. The child keeps running if this gives up.
    let t = Instant::now();
    let mut told = false;
    loop {
        if mounted(mnt) {
            println!("duckeyefs: {what} {}", mnt.display());
            return;
        }
        if let Ok(Some(s)) = child.try_wait() {
            fail(&format!("the server stopped ({s}); run with --foreground to see why"));
        }
        let e = t.elapsed();
        if !told && e > Duration::from_secs(5) {
            eprintln!("duckeyefs: still starting (loading the DuckDB extensions)...");
            told = true;
        }
        if e > Duration::from_secs(60) {
            fail(&format!(
                "{} is not mounted after 60 s, but the process (pid {}) is still starting; check again with `duckeyefs status`",
                mnt.display(),
                child.id()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Load the extensions by name, once for the database. The server does this beside the mount,
/// so it is ready at once; a build waits here until it is done.
fn load_exts(db: &Connection, cfg: &Cfg) {
    cfg.ext.get_or_init(|| {
        for e in ["markdown", "duck_block_utils", "sitting_duck", "panduck", "duck_hunt", "json", "parquet"] {
            let _ = db.execute_batch(&format!("LOAD {e};"));
        }
    });
}

/// The server's connection: autoload and autoinstall off before any file is read, so no read
/// downloads an extension; `load_exts` loads them by name. A database view can still load an
/// installed one and reach the network.
fn open_db() -> Connection {
    let db = Connection::open_in_memory().unwrap_or_else(|e| fail(&format!("duckdb: {e}")));
    db.execute_batch("SET autoload_known_extensions = false").unwrap_or_else(|e| fail(&format!("duckdb: autoload could not be turned off: {e}")));
    db.execute_batch("SET autoinstall_known_extensions = false").unwrap_or_else(|e| fail(&format!("duckdb: autoinstall could not be turned off: {e}")));
    db
}

fn make_core(src: PathBuf, o: &Opts, serve: bool, mnt: PathBuf) -> Core {
    let db = open_db();
    let cli = std::env::var("DUCKEYEFS_CLI").unwrap_or_else(|_| "duckeye".into());
    let duckdb = std::env::var("DUCKEYEFS_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    for (what, p) in [("duckeye", &cli), ("duckdb", &duckdb)] {
        if o.bin && !on_path(p) {
            eprintln!("duckeyefs: {what} is not on the PATH; bin/{what} will fail");
        }
    }
    let off = !serve && fs::symlink_metadata(src.join(STORE)).is_ok();
    if off {
        eprintln!("duckeyefs: {} has a real {STORE}, so there are no companions", src.display());
    }
    let cfg = Cfg {
        serve,
        mnt,
        show: !o.hide,
        bin: o.bin,
        cli,
        duckdb,
        log: o.log.clone(),
        log_stderr: std::env::var_os("DUCKEYEFS_LOG").is_some(),
        max_file: o.max_file_mb << 20,
        cache: o.cache_mb << 20,
        write: o.write,
        layout: o.layout,
        ext: Default::default(),
    };
    let mut core = Core {
        src,
        cfg,
        off,
        db,
        inos: HashMap::new(),
        nodes: Vec::new(),
        comps: HashMap::new(),
        as_comps: HashMap::new(),
        used: HashMap::new(),
        tick: 0,
        building: Default::default(),
        holding: Vec::new(),
        handles: HashMap::new(),
        next_fh: 0,
        uid: unsafe { libc::getuid() },
        gid: unsafe { libc::getgid() },
    };
    core.ino(Node::Real(PathBuf::new()));
    core
}

fn run_fs(core: Core, mnt: &Path) {
    let mut opts = vec![MountOption::FSName("duckeyefs".into()), MountOption::Subtype("duckeyefs".into())];
    let mut ttl = TTL;
    if core.cfg.write == Write::Off {
        opts.push(MountOption::RO);
    } else {
        // The kernel enforces the modes: folders 0555, and 0644 only on a writable unit.
        opts.push(MountOption::DefaultPermissions);
        ttl = Duration::ZERO;
    }
    if let Ok(db) = core.db.try_clone() {
        let cfg = core.cfg.clone();
        std::thread::spawn(move || load_exts(&db, &cfg));
    }
    let fs = Fs { core: std::sync::Arc::new(std::sync::Mutex::new(core)), ttl };
    if let Err(e) = fuser::mount2(fs, mnt, &opts) {
        fail(&format!("mount at {}: {e}", mnt.display()));
    }
}

fn cmd_mount(o: Opts) {
    if o.pos.len() != 2 {
        fail(USAGE);
    }
    let src = fs::canonicalize(&o.pos[0]).unwrap_or_else(|e| fail(&format!("{}: {e}", o.pos[0])));
    let mnt = PathBuf::from(&o.pos[1]);
    if !o.foreground {
        let m = fs::canonicalize(&mnt).unwrap_or(mnt.clone());
        return detach(&m, &o.log, "mounted at");
    }
    let core = make_core(src, &o, false, PathBuf::new());
    run_fs(core, &mnt);
}

/// The server and `link` know layout a only.
fn only_a(o: &Opts) {
    if o.layout.plain() {
        fail("--layout b and c work with a direct mount only: duckeyefs --layout b SOURCE MOUNTPOINT");
    }
}

fn cmd_serve(o: Opts) {
    only_a(&o);
    if !o.pos.is_empty() {
        fail(USAGE);
    }
    if unsafe { libc::getuid() } == 0 {
        if std::env::var_os("DUCKEYEFS_TEST_ALLOW_ROOT").is_none() {
            fail("serve refuses to run as root: as root it would show any user's files. Run it as yourself.");
        }
        eprintln!("duckeyefs: running as root for a test (DUCKEYEFS_TEST_ALLOW_ROOT)");
    }
    let mnt = server_mnt();
    if mounted(&mnt) {
        fail(&format!("a server already runs at {}", mnt.display()));
    }
    fs::create_dir_all(&mnt).unwrap_or_else(|e| fail(&format!("{}: {e}", mnt.display())));
    if !o.foreground {
        return detach(&mnt, &o.log, "serving at");
    }
    let core = make_core(PathBuf::from("/"), &o, true, mnt.clone());
    run_fs(core, &mnt);
}

/// The folders under `root` to link: no links followed, no `.git`, and (unless `all`) none that Git ignores.
fn link_dirs(root: &Path, all: bool, mnt: &Path) -> (Vec<PathBuf>, Vec<String>) {
    let mut ignored: std::collections::HashSet<PathBuf> = Default::default();
    if !all {
        if let Ok(out) = Command::new("git").arg("-C").arg(root).args(["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"]).output() {
            if out.status.success() {
                for p in out.stdout.split(|b| *b == 0).filter(|p| p.ends_with(b"/")) {
                    let s = String::from_utf8_lossy(&p[..p.len() - 1]).to_string();
                    ignored.insert(root.join(s));
                }
            }
        }
    }
    let (mut dirs, mut errs, mut todo) = (Vec::new(), Vec::new(), vec![root.to_path_buf()]);
    while let Some(d) = todo.pop() {
        if d.starts_with(mnt) || ["/proc", "/sys", "/dev"].iter().any(|x| d.starts_with(x)) {
            continue;
        }
        match fs::read_dir(&d) {
            Ok(rd) => {
                for e in rd.flatten() {
                    let n = e.file_name();
                    if n == ".git" || n == DOT {
                        continue;
                    }
                    if e.file_type().is_ok_and(|t| t.is_dir()) && !ignored.contains(&e.path()) {
                        todo.push(e.path());
                    }
                }
            }
            Err(e) => errs.push(format!("cannot read {}: {e}", d.display())),
        }
        dirs.push(d);
    }
    dirs.sort();
    (dirs, errs)
}

fn state_file() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state"));
    base.join("duckeyefs/linked")
}

fn linked_roots() -> Vec<String> {
    fs::read_to_string(state_file()).map(|s| s.lines().filter(|l| !l.is_empty()).map(String::from).collect()).unwrap_or_default()
}

fn save_roots(roots: &[String]) {
    let f = state_file();
    if let Some(p) = f.parent() {
        let _ = fs::create_dir_all(p);
    }
    let _ = fs::write(f, roots.iter().map(|r| format!("{r}\n")).collect::<String>());
}

/// Whether `dir/.@` is a link to the server.
fn our_link(dir: &Path, mnt: &Path) -> bool {
    fs::symlink_metadata(dir.join(DOT)).is_ok_and(|m| m.file_type().is_symlink()) && fs::read_link(dir.join(DOT)).is_ok_and(|t| t.starts_with(mnt))
}

fn cmd_link(o: Opts) {
    only_a(&o);
    if o.pos.len() != 1 {
        fail(USAGE);
    }
    let mnt = server_mnt();
    let root = fs::canonicalize(&o.pos[0]).unwrap_or_else(|e| fail(&format!("{}: {e}", o.pos[0])));
    if root.starts_with(&mnt) {
        fail("SRC is inside the server's own mount point");
    }
    let (dirs, errs) = link_dirs(&root, o.all, &mnt);
    for e in &errs {
        eprintln!("duckeyefs: {e}");
    }
    let (mut made, mut had, mut kept, mut failed) = (0, 0, 0, 0);
    for d in &dirs {
        let l = d.join(DOT);
        if fs::symlink_metadata(&l).is_ok() {
            if our_link(d, &mnt) {
                had += 1;
            } else {
                kept += 1;
                eprintln!("duckeyefs: kept {}: it is not a duckeyefs link", l.display());
            }
            continue;
        }
        let target = mnt.join(d.strip_prefix("/").unwrap_or(d)).join(DOT);
        match std::os::unix::fs::symlink(&target, &l) {
            Ok(()) => made += 1,
            Err(e) => {
                failed += 1;
                eprintln!("duckeyefs: cannot write {}: {e}", l.display());
            }
        }
    }
    println!("duckeyefs: linked {made} folders under {} ({had} already linked, {kept} kept, {failed} not writable)", root.display());
    if o.git_exclude {
        let inside = Command::new("git").arg("-C").arg(&root).args(["rev-parse", "--is-inside-work-tree"]).output().is_ok_and(|o| o.status.success() && o.stdout.starts_with(b"true"));
        if inside {
            if let Ok(out) = Command::new("git").arg("-C").arg(&root).args(["rev-parse", "--git-path", "info/exclude"]).output() {
                let p = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
                let p = if p.is_absolute() { p } else { root.join(p) };
                let cur = fs::read_to_string(&p).unwrap_or_default();
                if !cur.lines().any(|l| l.trim() == DOT) {
                    if let Some(parent) = p.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let sep = if cur.is_empty() || cur.ends_with('\n') { "" } else { "\n" };
                    match fs::write(&p, format!("{cur}{sep}{DOT}\n")) {
                        // The exclude file of the repository that holds SRC, so `git status` shows no links.
                        Ok(()) => println!("duckeyefs: added {DOT} to {}, so git status does not list the links", fs::canonicalize(&p).unwrap_or(p.clone()).display()),
                        Err(e) => eprintln!("duckeyefs: cannot add {DOT} to {}: {e}", p.display()),
                    }
                }
            }
        }
    }
    let r = root.to_string_lossy().to_string();
    let mut roots = linked_roots();
    if !roots.contains(&r) {
        roots.push(r);
        save_roots(&roots);
    }
    if !mounted(&mnt) {
        println!("duckeyefs: the server is not running, so the links point at nothing until `duckeyefs serve`");
    }
}

fn cmd_unlink(o: Opts) {
    if o.pos.len() != 1 {
        fail(USAGE);
    }
    let mnt = server_mnt();
    let root = fs::canonicalize(&o.pos[0]).unwrap_or_else(|e| fail(&format!("{}: {e}", o.pos[0])));
    let (dirs, _) = link_dirs(&root, true, &mnt);
    let mut n = 0;
    for d in &dirs {
        if our_link(d, &mnt) {
            match fs::remove_file(d.join(DOT)) {
                Ok(()) => n += 1,
                Err(e) => eprintln!("duckeyefs: cannot remove {}: {e}", d.join(DOT).display()),
            }
        }
    }
    let r = root.to_string_lossy().to_string();
    let roots: Vec<String> = linked_roots().into_iter().filter(|x| *x != r).collect();
    save_roots(&roots);
    println!("duckeyefs: removed {n} links under {}", root.display());
}

fn cmd_status() {
    let mnt = server_mnt();
    if mounted(&mnt) {
        println!("server: running at {}", mnt.display());
    } else {
        println!("server: not running ({} is not mounted); start it with `duckeyefs serve`", mnt.display());
    }
    let roots = linked_roots();
    if roots.is_empty() {
        println!("linked folders: none");
    }
    for r in roots {
        let root = PathBuf::from(&r);
        if !root.is_dir() {
            println!("linked: {r} (missing)");
            continue;
        }
        let (dirs, _) = link_dirs(&root, true, &mnt);
        let n = dirs.iter().filter(|d| our_link(d, &mnt)).count();
        println!("linked: {r} ({n} folders with a link)");
    }
}

/// `mount [SRC]`: start the server if it is not running, then link SRC (default `.`).
/// The server is started as `serve` with the serve options given here, so it detaches as usual.
fn cmd_up(mut o: Opts) {
    only_a(&o);
    if o.pos.len() > 1 {
        fail(USAGE);
    }
    if o.foreground {
        fail("mount starts the server in the background; run `duckeyefs serve --foreground` to watch it");
    }
    if !mounted(&server_mnt()) {
        let exe = std::env::current_exe().unwrap_or_else(|_| fail("cannot find my own program"));
        let mut cmd = Command::new(exe);
        cmd.arg("serve")
            .args(["--cache-mb", &o.cache_mb.to_string(), "--max-file-mb", &o.max_file_mb.to_string()]);
        if !o.bin {
            cmd.arg("--no-bin");
        }
        if o.hide {
            cmd.arg("--hide");
        }
        if let Some(l) = &o.log {
            cmd.arg("--log").arg(l);
        }
        match o.write {
            Write::Off => {}
            Write::Edit => drop(cmd.arg("--write=edit")),
            Write::Views => drop(cmd.arg("--write=views")),
        }
        let st = cmd.status().unwrap_or_else(|e| fail(&format!("cannot start the server: {e}")));
        if !st.success() {
            std::process::exit(st.code().unwrap_or(1));
        }
    } else if o.write != Write::Off {
        eprintln!("duckeyefs: a server already runs; --write takes effect only when it starts");
    }
    if o.pos.is_empty() {
        o.pos.push(".".into());
    }
    cmd_link(o);
}

/// `unmount [SRC]`: unlink SRC (default `.`). The server keeps running for other linked folders.
fn cmd_down(mut o: Opts) {
    if o.pos.len() > 1 {
        fail(USAGE);
    }
    if o.pos.is_empty() {
        o.pos.push(".".into());
    }
    cmd_unlink(o);
}

/// `duckeyefs set` (D12, spec 4.7): pin a `-f` value to files in `./.duckeye-formats`.
///   set -f FORMAT FILE|GLOB...   one line a file or pattern; an older line for it is replaced
///   set --clear FILE|GLOB...     take out the lines for those; an empty file is deleted
///   set --list                   the rules that apply in this folder, nearest file first
fn cmd_set(args: &[String]) {
    let usage = "usage: duckeyefs set -f FORMAT FILE|GLOB... | --clear FILE|GLOB... | --list";
    let bad = |m: &str| -> ! {
        eprintln!("duckeyefs: {m}");
        std::process::exit(64)
    };
    let f = PathBuf::from(PIN_FILE);
    let read = || -> Vec<String> { fs::read_to_string(&f).map(|t| t.lines().map(String::from).collect()).unwrap_or_default() };
    let pat_of = |a: &str| -> String {
        let p = a.trim_start_matches("./");
        if p.starts_with('/') || p.split('/').any(|s| s == "..") || p.is_empty() {
            bad(&format!("{a}: give a file or pattern under this folder"));
        }
        p.to_string()
    };
    let key = |l: &str| l.split_whitespace().next().map(String::from);
    let write = |lines: &[String]| {
        let res = if lines.iter().all(|l| l.trim().is_empty()) {
            if f.exists() { fs::remove_file(&f) } else { Ok(()) }
        } else {
            fs::write(&f, lines.join("\n") + "\n")
        };
        if let Err(e) = res {
            eprintln!("duckeyefs: cannot write {PIN_FILE}: {e}");
            std::process::exit(1);
        }
    };
    match args.first().map(String::as_str) {
        Some("--list") => {
            let here = std::env::current_dir().unwrap_or_default();
            print!("{}", pin_list(&here, Path::new("/")));
        }
        Some("--clear") if args.len() > 1 => {
            let pats: Vec<String> = args[1..].iter().map(|a| pat_of(a)).collect();
            let lines: Vec<String> = read().into_iter().filter(|l| key(l).is_none_or(|k| !pats.contains(&k))).collect();
            write(&lines);
        }
        Some("-f") | Some("--format") if args.len() > 2 => {
            let fmt = &args[1];
            if let Err(e) = model_of_fmt(fmt) {
                bad(&e);
            }
            let pats: Vec<String> = args[2..].iter().map(|a| pat_of(a)).collect();
            let mut lines: Vec<String> = read().into_iter().filter(|l| key(l).is_none_or(|k| !pats.contains(&k))).collect();
            for p in pats {
                lines.push(format!("{p} {fmt}"));
            }
            write(&lines);
        }
        Some("-h") | Some("--help") => println!("{usage}"),
        _ => bad(usage),
    }
}

fn main() {
    // A closed pipe (status | head) ends the program quietly, as other Unix tools do.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL); }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => cmd_serve(parse(&args[1..])),
        Some("link") => cmd_link(parse(&args[1..])),
        Some("unlink") => cmd_unlink(parse(&args[1..])),
        Some("status") => cmd_status(),
        Some("mount") => cmd_up(parse(&args[1..])),
        Some("unmount") => cmd_down(parse(&args[1..])),
        Some("set") => cmd_set(&args[1..]),
        _ => cmd_mount(parse(&args)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D14 (spec 4.9): pipe tables are found by their delimiter row, outside code fences,
    /// so a table's rows can be given their source lines.
    #[test]
    fn md_tables_finds_pipe_tables_outside_fences() {
        let src = "# T\n\n| a | b |\n|---|:-:|\n| 1 | 2 |\n| 3 | 4 |\n\n```\n| x |\n|---|\n```\n\nno | table\n\na | b\n--- | ---\n5 | 6\n";
        let lines: Vec<&str> = src.lines().collect();
        let (_, fences) = scan_md(&lines);
        assert_eq!(md_tables(&lines, &fences), vec![3, 15]);
    }

    /// D14: the whole-file view is the cat -n numbering of every line.
    #[test]
    fn numbered_is_cat_n() {
        let lines = vec!["# a", "", "b"];
        assert_eq!(numbered(&lines, 1, lines.len()), "     1\t# a\n     2\t\n     3\tb\n");
    }

    /// Cause of the 0.45 s first look at a markdown file: each panduck view (`links`, `images`,
    /// `metadata`) costs about 60 ms on its own, whatever the file, and the same rows are one
    /// scan of `read_markdown_blocks` (2 ms). A markdown build reads those three from the
    /// reader, and panduck only for `tables`. Counted by the query log, not by a clock.
    #[test]
    fn a_markdown_build_reads_no_panduck_view_but_tables() {
        let dir = std::env::temp_dir().join(format!("dkf-md-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let f = dir.join("rich.md");
        fs::write(&f, "# T\n\nSee [a](http://x \"t\") and ![im](i.png)\n\n| a | b |\n|---|---|\n| 1 | 2 |\n").unwrap();
        let db = Connection::open_in_memory().unwrap();
        for e in ["markdown", "duck_block_utils", "panduck", "json"] {
            db.execute_batch(&format!("LOAD {e};")).unwrap();
        }
        db.execute_batch("CALL enable_logging('QueryLog');").unwrap();
        let c = build_doc(&db, "read_markdown_blocks", &f.to_string_lossy()).unwrap();
        let tsv = |k: &str| String::from_utf8(c.files[k].clone()).unwrap();
        assert!(tsv("doc/links.tsv").contains("http://x") && tsv("doc/images.tsv").contains("i.png") && c.files.contains_key("doc/table/t"));
        let n: i64 = db
            .query_row(
                "SELECT count(*) FROM duckdb_logs WHERE type = 'QueryLog' AND regexp_matches(message, 'dkf_doc[0-9]*\\.(links|images|metadata)')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0, "panduck views read: each costs about 60 ms");
    }

    /// A file name with `*` is not a glob: the tables of `a*.md` are its own, not those of `ab.md`.
    #[test]
    fn a_name_with_a_glob_character_reads_only_its_own_tables() {
        let dir = std::env::temp_dir().join(format!("dkf-glob-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        fs::write(dir.join("a*.md"), "# Star\n\n| x |\n|---|\n| star |\n").unwrap();
        fs::write(dir.join("ab.md"), "# Other\n\n| x |\n|---|\n| other |\n").unwrap();
        let db = Connection::open_in_memory().unwrap();
        for e in ["markdown", "duck_block_utils", "panduck", "json"] {
            db.execute_batch(&format!("LOAD {e};")).unwrap();
        }
        let c = build_doc(&db, "read_markdown_blocks", &dir.join("a*.md").to_string_lossy()).unwrap();
        let tables: Vec<&String> = c.files.keys().filter(|k| k.starts_with("doc/table/")).collect();
        assert_eq!(tables.len(), 1, "tables of other files leaked in: {tables:?}");
        let t = String::from_utf8(c.files[tables[0].as_str()].clone()).unwrap();
        assert!(t.contains("star") && !t.contains("other"), "{t}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A file of another format keeps its own extension in the link that `attach_name_in` makes,
    /// or panduck would pick the Markdown reader for it: `a*.rst` shows its own link and table,
    /// and none of those of `ab.rst`. And a link name never holds a glob character, whatever
    /// the extension is, or if there is none.
    #[test]
    fn a_glob_name_of_another_format_is_read_as_its_own_format() {
        let dir = std::env::temp_dir().join(format!("dkf-globfmt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let rst = |w: &str| format!("Title\n=====\n\nSee `{w} <http://{w}.example>`_.\n\n=====  =====\nx      y\n=====  =====\n{w}     1\n=====  =====\n");
        fs::write(dir.join("a*.rst"), rst("star")).unwrap();
        fs::write(dir.join("ab.rst"), rst("other")).unwrap();
        let db = Connection::open_in_memory().unwrap();
        for e in ["markdown", "duck_block_utils", "panduck", "json"] {
            db.execute_batch(&format!("LOAD {e};")).unwrap();
        }
        let c = build_doc(&db, "read_rst_blocks", &dir.join("a*.rst").to_string_lossy()).unwrap();
        let links = String::from_utf8(c.files.get("doc/links.tsv").cloned().unwrap_or_default()).unwrap();
        assert!(links.contains("star.example") && !links.contains("other"), "links: {links:?}");
        let tables: Vec<&String> = c.files.keys().filter(|k| k.starts_with("doc/table/")).collect();
        assert_eq!(tables.len(), 1, "tables: {tables:?}");
        let t = String::from_utf8(c.files[tables[0].as_str()].clone()).unwrap();
        assert!(t.contains("star") && !t.contains("other"), "{t}");
        // The link name: own extension kept; a glob character in it, or none, gives a plain name.
        for (name, ext) in [("g*.docx", "docx"), ("h?.epub", "epub"), ("a*.R[s]t", "md"), ("noext*", "md")] {
            fs::write(dir.join(name), "x").unwrap();
            let a = attach_name_in(&dir, &dir.join(name).to_string_lossy()).unwrap();
            let base = Path::new(&a).file_name().unwrap().to_string_lossy().into_owned();
            assert_eq!(base, format!("attach.{ext}"), "{name}");
            assert!(!a.contains(['*', '?', '[']), "{a}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    fn private_tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dkf-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// The stand-in cache base is made 0700, and a base that is ours but wider is tightened.
    #[test]
    fn the_cache_base_is_private_to_us() {
        use std::os::unix::fs::PermissionsExt;
        let t = private_tmp("base-mode");
        let b = cache_base_in(&t).unwrap();
        assert_eq!(fs::metadata(&b).unwrap().permissions().mode() & 0o777, 0o700, "a new base is 0700");
        fs::set_permissions(&b, fs::Permissions::from_mode(0o755)).unwrap();
        cache_base_in(&t).unwrap();
        assert_eq!(fs::metadata(&b).unwrap().permissions().mode() & 0o777, 0o700, "a wider base is tightened");
        let _ = fs::remove_dir_all(&t);
    }

    /// A TMPDIR whose parents do not exist is made (as before the base was private), and the
    /// base under it is a real directory, ours, 0700.
    #[test]
    fn a_missing_tmpdir_is_made_and_the_cache_base_is_private() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let t = private_tmp("missing-tmp");
        let tmp = t.join("a").join("b").join("tmp");
        let b = cache_base_in(&tmp).expect("a missing TMPDIR must be made");
        let md = fs::symlink_metadata(&b).unwrap();
        assert!(md.file_type().is_dir());
        assert_eq!(md.uid(), unsafe { libc::geteuid() });
        assert_eq!(md.permissions().mode() & 0o777, 0o700);
        let _ = fs::remove_dir_all(&t);
    }

    /// A base that is a symlink, or not a directory, is refused, and so is a glob-name attach
    /// through it. (Another user's base is refused by the owner check; not tested, it needs a
    /// second user.)
    #[test]
    fn a_symlink_or_file_as_cache_base_is_refused() {
        let t = private_tmp("base-link");
        let real = t.join("real");
        fs::create_dir_all(&real).unwrap();
        fs::write(t.join("a*.md"), "# A\n").unwrap();
        std::os::unix::fs::symlink(&real, t.join("duckeyefs-cache")).unwrap();
        assert!(cache_base_in(&t).is_err(), "a symlink base must be refused");
        assert!(attach_name_in(&t, &t.join("a*.md").to_string_lossy()).is_none());
        assert!(fs::read_dir(&real).unwrap().next().is_none(), "nothing may be written through the link");
        fs::remove_file(t.join("duckeyefs-cache")).unwrap();
        fs::write(t.join("duckeyefs-cache"), "x").unwrap();
        assert!(cache_base_in(&t).is_err(), "a file base must be refused");
        let _ = fs::remove_dir_all(&t);
    }

    /// The folder of one file in the cache passes the check of the base: a link planted at its
    /// name (the name can be computed from `stat`) is refused, and nothing is written into its
    /// target; one that is wider than 0700 and ours is tightened.
    #[test]
    fn a_planted_link_as_the_child_folder_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let t = private_tmp("child-link");
        let f = t.join("a*.md");
        fs::write(&f, "# A\n").unwrap();
        let p = f.to_string_lossy().to_string();
        let child = cache_dir_in(&t, &p).unwrap();
        let _ = fs::remove_dir_all(&child);
        let victim = t.join("victim");
        fs::create_dir_all(&victim).unwrap();
        std::os::unix::fs::symlink(&victim, &child).unwrap();
        assert!(cache_dir_in(&t, &p).is_err(), "a child link must be refused");
        assert!(attach_name_in(&t, &p).is_none(), "no ATTACH through a planted link");
        assert!(fs::read_dir(&victim).unwrap().next().is_none(), "nothing may be written through the link");
        fs::remove_file(&child).unwrap();
        fs::create_dir(&child).unwrap();
        fs::set_permissions(&child, fs::Permissions::from_mode(0o777)).unwrap();
        cache_dir_in(&t, &p).unwrap();
        assert_eq!(fs::metadata(&child).unwrap().permissions().mode() & 0o777, 0o700, "a wider child is tightened");
        let _ = fs::remove_dir_all(&t);
    }

    /// Links and images of a Markdown file do not need the ATTACH: when the glob-name link
    /// cannot be made (here, a link planted at the cache folder's name is refused), they are
    /// still there, only the tables are not, and `doc/error.txt` says why.
    #[test]
    fn a_markdown_file_keeps_its_links_when_the_attach_is_refused() {
        let dir = std::env::temp_dir().join(format!("dkf-noattach-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a*.md");
        fs::write(&f, "# T\n\nSee [a](http://x) and ![im](i.png)\n\n| a |\n|---|\n| 1 |\n").unwrap();
        let p = f.to_string_lossy().to_string();
        let child = cache_dir(&p).unwrap();
        let _ = fs::remove_dir_all(&child);
        std::os::unix::fs::symlink(&dir, &child).unwrap();
        let db = Connection::open_in_memory().unwrap();
        for e in ["markdown", "duck_block_utils", "panduck", "json"] {
            db.execute_batch(&format!("LOAD {e};")).unwrap();
        }
        let c = build_doc(&db, "read_markdown_blocks", &p).unwrap();
        let _ = fs::remove_file(&child);
        let get = |k: &str| String::from_utf8(c.files.get(k).cloned().unwrap_or_default()).unwrap();
        assert!(get("doc/links.tsv").contains("http://x"), "links: {:?}", c.files.keys().collect::<Vec<_>>());
        assert!(get("doc/images.tsv").contains("i.png"));
        assert!(!c.files.keys().any(|k| k.starts_with("doc/table/")), "no ATTACH, no tables");
        assert!(get("doc/error.txt").contains("refused"), "{:?}", get("doc/error.txt"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Builds that overlap on clones of one connection must not touch each other's attachment:
    /// every result holds its own table, and no table of another file.
    fn overlapping_builds(tag: &str, ext: &str, reader: &'static str, body: fn(usize) -> String) {
        use std::sync::{Arc, Barrier};
        const THREADS: usize = 4;
        const ROUNDS: usize = 40;
        let dir = private_tmp(tag);
        let db = Connection::open_in_memory().unwrap();
        for e in ["markdown", "duck_block_utils", "panduck", "json"] {
            db.execute_batch(&format!("LOAD {e};")).unwrap();
        }
        let files: Vec<String> = (0..THREADS)
            .map(|i| {
                let f = dir.join(format!("f{i}.{ext}"));
                fs::write(&f, body(i)).unwrap();
                f.to_string_lossy().to_string()
            })
            .collect();
        // Alone, a build has its table: a failure below is then the overlap.
        let alone = build_doc(&db, reader, &files[0]).unwrap();
        assert!(alone.files.keys().any(|k| k.starts_with("doc/table/")), "no table alone: {:?}", alone.files.keys().collect::<Vec<_>>());
        let barrier = Arc::new(Barrier::new(THREADS));
        let hs: Vec<_> = files
            .into_iter()
            .enumerate()
            .map(|(i, f)| {
                let db = db.try_clone().unwrap();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    let mut bad = Vec::new();
                    for r in 0..ROUNDS {
                        barrier.wait();
                        let c = build_doc(&db, reader, &f).unwrap();
                        let tabs: Vec<String> = c.files.iter().filter(|(k, _)| k.starts_with("doc/table/")).map(|(_, v)| String::from_utf8_lossy(v).into_owned()).collect();
                        let own = format!("tok{i}x");
                        if tabs.is_empty() || tabs.iter().any(|t| !t.contains(&own) || t.matches("tok").count() != t.matches(&own).count()) {
                            bad.push(format!("round {r} reader {i}: {tabs:?}"));
                        }
                    }
                    bad
                })
            })
            .collect();
        let bad: Vec<String> = hs.into_iter().flat_map(|h| h.join().unwrap()).collect();
        let _ = fs::remove_dir_all(&dir);
        assert!(bad.is_empty(), "{} of {} builds without their own table: {:?}", bad.len(), THREADS * ROUNDS, &bad[..bad.len().min(3)]);
    }

    #[test]
    fn overlapping_markdown_builds_keep_their_own_tables() {
        overlapping_builds("ovl-md", "md", "read_markdown_blocks", |i| format!("# T{i}\n\n[l](http://l{i})\n\n| a |\n|---|\n| tok{i}x |\n"));
    }

    #[test]
    fn overlapping_rst_builds_keep_their_own_tables() {
        overlapping_builds("ovl-rst", "rst", "read_rst_blocks", |i| format!("T{i}\n===\n\n+--------+\n| a      |\n+========+\n| tok{i}x |\n+--------+\n"));
    }

    /// When the link cannot be made, a glob name gets no ATTACH at all: never its own raw name.
    #[test]
    fn a_glob_name_whose_link_cannot_be_made_is_not_attached() {
        let t = private_tmp("attach-fail");
        let gone = t.join("gone*.md");
        assert!(attach_name_in(&t, &gone.to_string_lossy()).is_none(), "no file to link to: no ATTACH");
        fs::write(t.join("ok*.md"), "# A\n").unwrap();
        let a = attach_name_in(&t, &t.join("ok*.md").to_string_lossy()).expect("a link for a file that exists");
        assert!(!a.contains('*'), "{a}");
        assert_eq!(fs::canonicalize(&a).unwrap(), fs::canonicalize(t.join("ok*.md")).unwrap());
        assert_eq!(attach_name_in(&t, "plain.md").as_deref(), Some("plain.md"));
        let _ = fs::remove_dir_all(&t);
    }

    /// The direct queries return the rows of panduck's `links` and `images` views, and the
    /// front-matter gate agrees with panduck's `metadata` view, for files with links, images,
    /// front matter and a repeated link. Rows are compared, not SQL: since panduck 0.17 the
    /// views call table functions, so there is no view body to copy.
    #[test]
    fn markdown_direct_views_match_panduck() {
        let dir = std::env::temp_dir().join(format!("dkf-md2-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let db = Connection::open_in_memory().unwrap();
        for e in ["markdown", "duck_block_utils", "panduck"] {
            db.execute_batch(&format!("LOAD {e};")).unwrap();
        }
        let files = [
            ("m.md", "---\ntitle: Hello\nauthor: Me\n---\n\n# T\n\n[a](http://x \"t\") [b](y) ![im](i.png \"cap\") ![](j.png)\n\n## U\n\n[a](http://x)\n"),
            ("rich.md", "# R\n\n<http://auto> [**bold** link](z) [ref][r] `[code](no)` ![*em* alt](k.png)\n\n```\n[fenced](no)\n```\n\n[r]: http://ref \"rt\"\n"),
            // An image inside a link adds no text: panduck 0.17 gives NULL for a badge link and
            // the text after the image for `[![alt](p.png) tail](u)`.
            ("badge.md", "# B\n\n[![build](b.svg)](https://ci) [![cov](c.svg \"t\")](https://cov \"ct\")\n\n[![img alt](p.png) tail](u)\n"),
            ("none.md", "# A\n\ntext\n\n---\n\nkey: value\n\n---\ntitle: x\n---\n"),
            ("toml.md", "+++\ntitle = \"x\"\n+++\n\n# A\n"),
            ("blank.md", "\n---\ntitle: lead blank\n---\n\n# A\n"),
        ];
        let mut link_rows = 0;
        let mut image_rows = 0;
        let mut meta_rows = 0;
        for (n, (name, text)) in files.iter().enumerate() {
            let f = dir.join(name);
            fs::write(&f, text).unwrap();
            let p = f.to_string_lossy().to_string();
            let an = format!("dkf_t{n}");
            db.execute_batch(&format!("ATTACH {} AS {an} (TYPE panduck, READ_ONLY)", lit(&p))).unwrap();
            let w = format!("WITH b AS (SELECT * FROM read_markdown_blocks({})) ", lit(&p));
            for (view, direct) in [
                ("SELECT text, address, title FROM dkf_doc.links ORDER BY element_order", LINKS_DIRECT),
                ("SELECT alt, address, title FROM dkf_doc.images ORDER BY element_order", IMAGES_DIRECT),
            ] {
                let a = query(&db, &view.replace("dkf_doc", &an)).unwrap();
                let b = query(&db, &format!("{w}{direct}")).unwrap();
                assert_eq!(a, b, "{name}: {view}");
                if view.contains("links") { link_rows += a.1.len() } else { image_rows += a.1.len() }
            }
            let m = query(&db, &format!("SELECT count(*)::VARCHAR FROM {an}.metadata")).unwrap().1[0][0].clone();
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(has_front_matter(&lines), m.as_deref() != Some("0"), "{name}: the front-matter gate disagrees with panduck's metadata view ({m:?} rows)");
            meta_rows += m.unwrap().parse::<usize>().unwrap();
        }
        // Equal empty results prove nothing: the fixtures must give rows on each side.
        assert!(link_rows >= 5 && image_rows >= 3, "links {link_rows}, images {image_rows}: too few rows for the comparison to prove anything");
        assert_eq!(meta_rows, 2, "metadata rows of the fixtures (m.md title and author)");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A UTF-8 BOM before `---` front matter: `has_front_matter` must agree with panduck, which
    /// decides whether the `metadata` view has rows (panduck reads past the BOM: one row).
    #[test]
    fn a_bom_before_front_matter_gives_the_gate_and_panduck_the_same_answer() {
        let dir = std::env::temp_dir().join(format!("dkf-bom-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let f = dir.join("bom.md");
        let text = "\u{FEFF}---\ntitle: Hello\n---\n\n# T\n";
        fs::write(&f, text).unwrap();
        assert_eq!(&fs::read(&f).unwrap()[..6], b"\xEF\xBB\xBF---", "the fixture starts with the BOM bytes");
        let db = Connection::open_in_memory().unwrap();
        for e in ["markdown", "duck_block_utils", "panduck"] {
            db.execute_batch(&format!("LOAD {e};")).unwrap();
        }
        let p = f.to_string_lossy().to_string();
        db.execute_batch(&format!("ATTACH {} AS dkf_bom (TYPE panduck, READ_ONLY)", lit(&p))).unwrap();
        let m = query(&db, "SELECT count(*)::VARCHAR FROM dkf_bom.metadata").unwrap().1[0][0].clone();
        // The control: the same text with no BOM gives metadata rows, so the BOM is the only
        // difference between the two files.
        let g = dir.join("plain.md");
        fs::write(&g, text.trim_start_matches('\u{FEFF}')).unwrap();
        db.execute_batch(&format!("ATTACH {} AS dkf_plain (TYPE panduck, READ_ONLY)", lit(&g.to_string_lossy()))).unwrap();
        let ctl = query(&db, "SELECT count(*)::VARCHAR FROM dkf_plain.metadata").unwrap().1[0][0].clone();
        assert_eq!(ctl.as_deref(), Some("1"), "the control without a BOM has one metadata row");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(has_front_matter(&lines), m.as_deref() != Some("0"), "BOM file: the gate disagrees with panduck's metadata view ({m:?} rows)");
        let _ = fs::remove_dir_all(&dir);
    }

    /// `*`, `?`, `[` and `]` in a markdown file's name are not a glob for `read_markdown_blocks`:
    /// each views its own links and metadata, never those of the decoy `ab.md` that the name
    /// would match as a pattern.
    #[test]
    fn glob_characters_in_a_markdown_name_read_only_that_file() {
        let dir = std::env::temp_dir().join(format!("dkf-globmd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let md = |w: &str| format!("---\ntitle: {w}\n---\n\n# H{w}\n\n[{w}](http://{w}.example)\n");
        fs::write(dir.join("ab.md"), md("other")).unwrap();
        let db = Connection::open_in_memory().unwrap();
        for e in ["markdown", "duck_block_utils", "panduck", "json"] {
            db.execute_batch(&format!("LOAD {e};")).unwrap();
        }
        for name in ["a*.md", "a?.md", "a[bc].md", "a[.md", "a].md"] {
            fs::write(dir.join(name), md("own")).unwrap();
            let c = build_doc(&db, "read_markdown_blocks", &dir.join(name).to_string_lossy()).unwrap();
            let all: String = c.files.iter().filter(|(k, _)| k.starts_with("doc/")).map(|(k, v)| format!("{k}\n{}\n", String::from_utf8_lossy(v))).collect();
            assert!(all.contains("own.example"), "{name}: its own link is missing:\n{all}");
            assert!(!all.contains("other"), "{name}: the decoy ab.md was read as a glob match:\n{all}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// The direct links query is one pass over the rows: the time for 4N links with nested inline
    /// text stays near 4x the time for N, not 16x (a correlated subquery per link grew as N squared:
    /// 0.07 s at 800 links, 1.6 s at 3,200, 52.8 s at 12,800).
    #[test]
    fn markdown_direct_links_query_grows_linearly() {
        let dir = std::env::temp_dir().join(format!("dkf-md3-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let db = Connection::open_in_memory().unwrap();
        for e in ["markdown", "duck_block_utils"] {
            db.execute_batch(&format!("LOAD {e};")).unwrap();
        }
        let best = |n: usize| {
            let f = dir.join(format!("nested-{n}.md"));
            let text: String = (0..n).map(|i| format!("para {i} [**bold {i}** link](http://x/{i}) more\n\n")).collect();
            fs::write(&f, text).unwrap();
            let sql = format!("WITH b AS MATERIALIZED (SELECT * FROM read_markdown_blocks({})) {LINKS_DIRECT}", lit(&f.to_string_lossy()));
            let mut t = f64::MAX;
            for _ in 0..2 {
                let s = std::time::Instant::now();
                let (_, rows) = query(&db, &sql).unwrap();
                t = t.min(s.elapsed().as_secs_f64());
                assert_eq!(rows.len(), n, "one row per link");
                assert_eq!(rows[n - 1][0].as_deref(), Some(format!("bold {} link", n - 1).as_str()));
            }
            t
        };
        let (small, large) = (best(800), best(3200));
        let _ = fs::remove_dir_all(&dir);
        assert!(large < 6.0 * small.max(0.02), "4x the links took {large:.2} s against {small:.2} s: not linear");
    }

    /// D13 (spec 4.8): no kind folder may take a name reserved at a companion's top.
    #[test]
    fn no_kind_takes_a_reserved_top_name() {
        for k in LINK_KINDS {
            assert!(!RESERVED_TOP.contains(&k), "kind {k} is a reserved top-level name");
        }
        for (k, _) in KIND_MEANS {
            assert!(LINK_KINDS.contains(&k), "kind {k} is missing from LINK_KINDS");
        }
    }

    /// D16 step 1 (spec 4.11): a .duckdb file with two schemas, a view and a macro.
    #[test]
    fn a_duckdb_file_is_read_read_only() {
        let dir = std::env::temp_dir().join(format!("dkf-db-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let f = dir.join("shop.duckdb");
        let _ = fs::remove_file(&f);
        {
            let w = Connection::open(&f).unwrap();
            w.execute_batch(
                "CREATE TABLE items(id INTEGER, name VARCHAR); INSERT INTO items VALUES (1, 'pen'), (2, 'ink');
                 COMMENT ON TABLE items IS 'what we sell';
                 CREATE SCHEMA sales; CREATE TABLE sales.orders(item INTEGER, qty INTEGER); INSERT INTO sales.orders VALUES (1, 3), (2, 5), (1, 1);
                 CREATE VIEW sales.totals AS SELECT item, sum(qty) AS qty FROM sales.orders GROUP BY item ORDER BY item;
                 CREATE MACRO sales.by_item(i) AS TABLE SELECT * FROM sales.orders WHERE item = i;",
            )
            .unwrap();
        }
        let before = fs::read(&f).unwrap();
        let db = Connection::open_in_memory().unwrap();
        let _ = db.execute_batch("LOAD json;");
        let p = f.to_string_lossy().to_string();
        let c = build_db(&db, Data::Duckdb, &p).unwrap();
        let get = |k: &str| String::from_utf8(c.files.get(k).cloned().unwrap_or_else(|| panic!("no {k}: {:?}", c.files.keys().collect::<Vec<_>>()))).unwrap();
        assert_eq!(get("data/main/items/data.tsv"), "row\tid\tname\n1\t1\tpen\n2\t2\tink\n");
        assert_eq!(get("data/sales/totals/data.tsv"), "row\titem\tqty\n1\t1\t4\n2\t2\t5\n");
        assert_eq!(get("data/sales/orders/col/qty"), "3\n5\n1\n");
        assert!(get("data/main/items/schema.tsv").contains("name\tVARCHAR"));
        assert!(get("data/main/items/profile.json").starts_with("[{"));
        let ov = get("data/overview.md");
        assert!(ov.contains("2 schema(s), 2 table(s), 1 view(s), 1 macro(s)"), "{ov}");
        assert!(ov.contains("| items | table | 2 | 2 | what we sell |"), "{ov}");
        assert!(ov.contains("| by_item | table macro | i |"), "{ov}");
        assert_eq!(c.links.get("sales").map(String::as_str), Some("data/sales"));
        assert!(get("outline.tsv").contains("data/sales/totals"));
        // Nothing stays attached, and the file is unchanged.
        let (_, att) = query(&db, "SELECT count(*)::VARCHAR FROM duckdb_databases() WHERE database_name LIKE 'dkf_db%'").unwrap();
        assert_eq!(att[0][0].as_deref(), Some("0"));
        assert_eq!(fs::read(&f).unwrap(), before);
        assert_eq!(db_kind(&f), Some(Data::Duckdb));
        let _ = fs::remove_dir_all(&dir);
    }
    /// Parallel builds of different database files, on clones of one connection as the server
    /// makes them, each list their own tables: no build attaches or detaches another's file.
    #[test]
    fn overlapping_database_builds_list_their_own_tables() {
        use std::sync::{Arc, Barrier};
        const THREADS: usize = 4;
        const ROUNDS: usize = 25;
        let dir = private_tmp("ovl-db");
        let db = Connection::open_in_memory().unwrap();
        let _ = db.execute_batch("LOAD json;");
        let files: Vec<String> = (0..THREADS)
            .map(|i| {
                let f = dir.join(format!("d{i}.duckdb"));
                let w = Connection::open(&f).unwrap();
                w.execute_batch(&format!("CREATE TABLE t{i}(v VARCHAR); INSERT INTO t{i} VALUES ('tok{i}x');")).unwrap();
                f.to_string_lossy().to_string()
            })
            .collect();
        let barrier = Arc::new(Barrier::new(THREADS));
        let hs: Vec<_> = files
            .into_iter()
            .enumerate()
            .map(|(i, f)| {
                let db = db.try_clone().unwrap();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    let mut bad = Vec::new();
                    for r in 0..ROUNDS {
                        barrier.wait();
                        match build_db(&db, Data::Duckdb, &f) {
                            Err(e) => bad.push(format!("round {r} reader {i}: {e}")),
                            Ok(c) => {
                                let want = format!("data/main/t{i}/data.tsv");
                                let got = c.files.get(&want).map(|v| String::from_utf8_lossy(v).into_owned()).unwrap_or_default();
                                let others = c.files.keys().filter(|k| k.starts_with("data/main/t") && !k.starts_with(&format!("data/main/t{i}/"))).count();
                                if !got.contains(&format!("tok{i}x")) || others != 0 {
                                    bad.push(format!("round {r} reader {i}: {:?}", c.files.keys().collect::<Vec<_>>()));
                                }
                            }
                        }
                    }
                    bad
                })
            })
            .collect();
        let bad: Vec<String> = hs.into_iter().flat_map(|h| h.join().unwrap()).collect();
        let _ = fs::remove_dir_all(&dir);
        assert!(bad.is_empty(), "{} of {} builds without their own tables: {:?}", bad.len(), THREADS * ROUNDS, &bad[..bad.len().min(3)]);
    }

    /// Listing a database file loads no extension: a view in it that names a function of an
    /// extension that is installed but not loaded must not make the build load it. The
    /// builds overlap, as they do in the server, and each runs on a clone of one connection.
    #[test]
    fn listing_a_database_loads_no_extension() {
        use std::sync::{Arc, Barrier};
        const THREADS: usize = 4;
        const ROUNDS: usize = 10;
        let dir = private_tmp("no-ext");
        let db = open_db();
        let loaded = |c: &Connection| query(c, "SELECT loaded::VARCHAR FROM duckdb_extensions() WHERE extension_name = 'excel'").unwrap().1[0][0].clone().unwrap();
        let xlsx = dir.join("x.xlsx").to_string_lossy().to_string();
        Connection::open_in_memory().unwrap().execute_batch(&format!("LOAD excel; COPY (SELECT 1 AS a) TO '{xlsx}' (FORMAT xlsx, HEADER true)")).unwrap();
        // The control: this read does autoload the extension on a connection that allows it.
        let probe = Connection::open_in_memory().unwrap();
        probe.execute_batch(&format!("SELECT * FROM read_xlsx('{xlsx}')")).unwrap();
        assert_eq!(loaded(&probe), "true", "the excel extension is not installed here, so this test cannot tell");
        let f = dir.join("v.duckdb");
        Connection::open(&f).unwrap().execute_batch(&format!("LOAD excel; CREATE VIEW v AS SELECT * FROM read_xlsx('{xlsx}');")).unwrap();
        let f = f.to_string_lossy().to_string();
        let barrier = Arc::new(Barrier::new(THREADS));
        let hs: Vec<_> = (0..THREADS)
            .map(|_| {
                let db = db.try_clone().unwrap();
                let barrier = barrier.clone();
                let f = f.clone();
                std::thread::spawn(move || {
                    for _ in 0..ROUNDS {
                        barrier.wait();
                        let _ = build_db(&db, Data::Duckdb, &f);
                    }
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        let after = loaded(&db);
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(after, "false", "listing a database loaded the excel extension");
    }

    /// A view can ask for an extension by name, past the autoload setting. With autoinstall
    /// off, that call cannot download one while the server lists the view.
    #[test]
    fn listing_a_database_installs_no_extension() {
        let dir = private_tmp("no-install");
        let db = open_db();
        let one = |sql: &str| query(&db, sql).unwrap().1[0][0].clone().unwrap();
        assert_eq!(one("SELECT current_setting('autoinstall_known_extensions')::VARCHAR"), "false");
        let installed = "SELECT installed::VARCHAR FROM duckdb_extensions() WHERE extension_name = 'inet'";
        let f = dir.join("v.duckdb");
        Connection::open(&f).unwrap().execute_batch("LOAD panduck; LOAD duck_block_utils; CREATE VIEW v AS SELECT panduck_ensure_extension('inet'); CREATE VIEW w AS SELECT duck_block_ensure_extension('inet');").unwrap();
        let before = one(installed);
        let _ = build_db(&db, Data::Duckdb, &f.to_string_lossy());
        let after = one(installed);
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(after, before, "listing a database installed an extension");
    }

    // ---- Folder builds (items 2 to 4 of the folder-parallel task) ----

    /// The build places are global, so a test that builds takes this lock for its whole run:
    /// another test that holds places would change what it sees.
    static PLACES: std::sync::Mutex<()> = std::sync::Mutex::new(());
    thread_local!(static HELD: std::cell::RefCell<Option<std::sync::MutexGuard<'static, ()>>> = const { std::cell::RefCell::new(None) });

    fn test_core(src: &Path) -> std::sync::Arc<std::sync::Mutex<Core>> {
        HELD.with(|h| *h.borrow_mut() = Some(PLACES.lock().unwrap_or_else(|e| e.into_inner())));
        std::sync::Arc::new(std::sync::Mutex::new(make_core(src.to_path_buf(), &parse(&[]), false, PathBuf::new())))
    }

    fn probe_folder(root: &Path, dir: &str, n: usize) {
        fs::create_dir_all(root.join(dir)).unwrap();
        for i in 0..n {
            fs::write(root.join(dir).join(format!("probe-{i:02}.md")), format!("# T{i}\n\ntext {i}\n")).unwrap();
        }
    }

    fn probe_max(root: &Path) -> usize {
        PROBE.lock().unwrap().get(&root.to_string_lossy().to_string()).map_or(0, |e| e.1)
    }

    fn limit() -> usize {
        std::thread::available_parallelism().map_or(1, |n| n.get()).min(8)
    }

    /// The files of a folder build at the same time, not one after another.
    #[test]
    fn a_folder_builds_its_files_in_parallel() {
        assert!(limit() >= 2, "this test needs two cores");
        let root = private_tmp("par-folder");
        probe_folder(&root, "d", 8);
        let core = test_core(&root);
        prebuild(&core, Path::new("d"));
        assert_eq!(core.lock().unwrap().comps.len(), 8);
        assert!(probe_max(&root) >= 2, "builds ran one at a time: at most {} at once", probe_max(&root));
        let _ = fs::remove_dir_all(&root);
    }

    /// The limit holds for the whole server: many requests at once do not multiply it.
    #[test]
    fn many_requests_share_one_build_limit() {
        let root = private_tmp("par-limit");
        let n = limit() + 3;
        for i in 0..n {
            probe_folder(&root, &format!("d{i}"), 3);
        }
        let core = test_core(&root);
        let hs: Vec<_> = (0..n)
            .map(|i| {
                let core = core.clone();
                std::thread::spawn(move || prebuild(&core, Path::new(&format!("d{i}"))))
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        assert!(probe_max(&root) <= limit(), "{} builds at once, the limit is {}", probe_max(&root), limit());
        let _ = fs::remove_dir_all(&root);
    }

    /// A read of one file in a folder that is being built does not wait for the whole folder.
    #[test]
    fn a_one_file_read_does_not_wait_for_the_folder() {
        let root = private_tmp("par-one");
        probe_folder(&root, "big", 80);
        let core = test_core(&root);
        let t0 = Instant::now();
        let c2 = core.clone();
        let folder = std::thread::spawn(move || {
            prebuild(&c2, Path::new("big"));
            t0.elapsed()
        });
        std::thread::sleep(Duration::from_millis(150));
        prebuild(&core, Path::new("big/probe-79.md"));
        let single = t0.elapsed();
        let whole = folder.join().unwrap();
        let _ = fs::remove_dir_all(&root);
        assert!(single < whole.mul_f64(0.75), "one file took {single:?}, the folder {whole:?}");
    }

    /// A read of one file does not wait for a place: it finishes while folder builds hold every one.
    #[test]
    fn a_one_file_read_needs_no_folder_place() {
        let root = private_tmp("par-reserve");
        probe_folder(&root, "d", 1);
        let core = test_core(&root);
        let held: Vec<Place> = (0..limit()).map(|_| Place::take()).collect();
        let (tx, rx) = std::sync::mpsc::channel();
        let c = core.clone();
        std::thread::spawn(move || {
            prebuild(&c, Path::new("d/probe-00.md"));
            let _ = tx.send(());
        });
        let done = rx.recv_timeout(Duration::from_secs(20));
        drop(held);
        let _ = fs::remove_dir_all(&root);
        assert!(done.is_ok(), "a one-file read waited behind folder builds");
    }

    /// Reads of different files build at the same time when the server is idle.
    #[test]
    fn one_file_reads_of_different_files_build_together() {
        assert!(limit() >= 2, "this test needs two cores");
        let root = private_tmp("par-readers");
        probe_folder(&root, "d", 6);
        let core = test_core(&root);
        let hs: Vec<_> = (0..4)
            .map(|i| {
                let core = core.clone();
                std::thread::spawn(move || prebuild(&core, Path::new(&format!("d/probe-{i:02}.md"))))
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        let max = probe_max(&root);
        let _ = fs::remove_dir_all(&root);
        assert!(max >= 2, "one-file reads built one at a time: at most {max} at once");
    }

    /// A folder build ends while one-file reads keep coming.
    #[test]
    fn a_folder_build_ends_under_one_file_reads() {
        let root = private_tmp("par-flow");
        probe_folder(&root, "big", 40);
        probe_folder(&root, "solo", 400);
        let core = test_core(&root);
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let readers: Vec<_> = (0..4)
            .map(|k| {
                let (core, stop) = (core.clone(), stop.clone());
                std::thread::spawn(move || {
                    let mut i = k;
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) && i < 400 {
                        prebuild(&core, Path::new(&format!("solo/probe-{i:02}.md")));
                        i += 4;
                    }
                })
            })
            .collect();
        let (tx, rx) = std::sync::mpsc::channel();
        let c = core.clone();
        std::thread::spawn(move || {
            prebuild(&c, Path::new("big"));
            let _ = tx.send(());
        });
        let done = rx.recv_timeout(Duration::from_secs(60));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        for r in readers {
            r.join().unwrap();
        }
        let _ = fs::remove_dir_all(&root);
        assert!(done.is_ok(), "a folder build did not end under one-file reads");
    }

    /// A folder whose companions are larger than the cache never has every file fresh at
    /// once. Its build still ends, or one read keeps the server building for good.
    #[test]
    fn a_folder_larger_than_the_cache_ends_its_build() {
        let root = private_tmp("over-cache");
        fs::create_dir_all(root.join("d")).unwrap();
        for i in 0..3 {
            let body = "some words in one line\n\n".repeat(25_000);
            fs::write(root.join("d").join(format!("probe-{i}.md")), format!("# T{i}\n\n{body}")).unwrap();
        }
        let core = test_core(&root);
        core.lock().unwrap().cfg.cache = 1 << 20; // --cache-mb 1; the three files alone are larger
        let (tx, rx) = std::sync::mpsc::channel();
        let c = core.clone();
        std::thread::spawn(move || {
            prebuild(&c, Path::new("d"));
            let _ = tx.send(());
        });
        // Far above the time of a few builds: only a loop without end runs into it.
        assert!(rx.recv_timeout(Duration::from_secs(60)).is_ok(), "the folder build did not end");
        let mut c = core.lock().unwrap();
        assert!(c.ensure(Path::new("d")), "the request did not finish");
        let o = String::from_utf8(c.comps[Path::new("d")].files["outline.tsv"].clone()).unwrap();
        for i in 0..3 {
            assert!(o.contains(&format!("probe-{i}.md")), "a file is missing from the folder outline: {o}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// A build that panics leaves no `building` mark and gives an `error.txt`; other files build.
    #[test]
    fn a_build_that_panics_clears_its_mark() {
        let root = private_tmp("par-panic");
        fs::create_dir_all(root.join("d")).unwrap();
        for n in ["probe-1.md", "boom-1.md", "probe-2.md"] {
            fs::write(root.join("d").join(n), "# T\n").unwrap();
        }
        let core = test_core(&root);
        let run = |core: &std::sync::Arc<std::sync::Mutex<Core>>| {
            let (tx, rx) = std::sync::mpsc::channel();
            let c = core.clone();
            std::thread::spawn(move || {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prebuild(&c, Path::new("d"))));
                let _ = tx.send(r.is_ok());
            });
            rx.recv_timeout(Duration::from_secs(20))
        };
        assert_eq!(run(&core), Ok(true), "the request did not finish cleanly");
        assert_eq!(run(&core), Ok(true), "a second request waited on a stuck mark");
        let c = core.lock().unwrap();
        assert!(c.building.is_empty(), "marks left: {:?}", c.building);
        let err = c.comps.get(Path::new("d/boom-1.md")).and_then(|c| c.files.get("error.txt")).map(|b| String::from_utf8_lossy(b).to_string());
        assert!(err.is_some_and(|e| !e.is_empty()), "no error.txt for the build that panicked");
        assert!(c.comps.contains_key(Path::new("d/probe-1.md")) && c.comps.contains_key(Path::new("d/probe-2.md")));
        drop(c);
        let _ = fs::remove_dir_all(&root);
    }

    /// A plain listing of a folder companion builds no file, and its names are those after a build.
    #[test]
    fn a_plain_listing_of_a_folder_companion_builds_nothing() {
        let root = private_tmp("list-folder");
        fs::create_dir_all(root.join("d")).unwrap();
        fs::write(root.join("d/a.md"), "# A\n").unwrap();
        fs::write(root.join("d/app.log"), "2026-12-01T10:00:00Z INFO server: started\n2026-12-01T10:00:05Z ERROR server: lost the database\n").unwrap();
        let mut core = make_core(root.clone(), &parse(&[]), false, PathBuf::new());
        let ino = core.ino(Node::View(PathBuf::from("d"), String::new()));
        assert!(build_target(&core, ino, Op::List).is_none(), "a listing asks for a build");
        let names = |c: &mut Core| c.do_readdir(ino).unwrap().into_iter().map(|e| e.2).collect::<Vec<_>>();
        let plain = names(&mut core);
        assert!(core.comps.is_empty(), "a listing built {:?}", core.comps.keys().collect::<Vec<_>>());
        assert!(plain.contains(&"outline.tsv".to_string()) && plain.contains(&"log.tsv".to_string()), "{plain:?}");
        assert!(core.ensure(Path::new("d")));
        assert_eq!(names(&mut core), plain, "the names differ after a build");
        let _ = fs::remove_dir_all(&root);
    }

    /// A folder whose logs hold no entry lists the same names before and after the first build.
    #[test]
    fn a_folder_of_empty_logs_keeps_its_names() {
        let root = private_tmp("list-nolog");
        fs::create_dir_all(root.join("d")).unwrap();
        fs::write(root.join("d/a.md"), "# A\n").unwrap();
        fs::write(root.join("d/e.log"), "").unwrap();
        let mut core = make_core(root.clone(), &parse(&[]), false, PathBuf::new());
        let ino = core.ino(Node::View(PathBuf::from("d"), String::new()));
        let names = |c: &mut Core| c.do_readdir(ino).unwrap().into_iter().map(|e| e.2).collect::<Vec<_>>();
        let plain = names(&mut core);
        assert!(core.ensure(Path::new("d")));
        assert_eq!(names(&mut core), plain, "the names differ after a build");
        let _ = fs::remove_dir_all(&root);
    }

    /// A cache smaller than a folder's views still ends the folder read, with every file in it.
    #[test]
    fn a_folder_read_ends_with_no_cache() {
        let root = private_tmp("no-cache");
        probe_folder(&root, "d", 3);
        let core = test_core(&root);
        core.lock().unwrap().cfg.cache = 0;
        let (tx, rx) = std::sync::mpsc::channel();
        let c = core.clone();
        std::thread::spawn(move || {
            prebuild(&c, Path::new("d"));
            let _ = tx.send(());
        });
        // Far above the time of three small builds: only a loop without end runs into it.
        assert!(rx.recv_timeout(Duration::from_secs(60)).is_ok(), "the folder read did not end");
        let mut c = core.lock().unwrap();
        assert!(c.ensure(Path::new("d")));
        let o = String::from_utf8(c.comps[Path::new("d")].files["outline.tsv"].clone()).unwrap();
        for i in 0..3 {
            assert!(o.contains(&format!("probe-{i:02}.md")), "a file is missing from the folder outline: {o}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// A code file is parsed once per build. Counted by the query log, not by a clock.
    #[test]
    fn a_code_build_parses_the_file_once() {
        let dir = private_tmp("one-parse");
        let f = dir.join("a.py");
        fs::write(&f, "import os\n\n\ndef f():\n    return os\n").unwrap();
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("LOAD sitting_duck;").unwrap();
        db.execute_batch("CALL enable_logging('QueryLog');").unwrap();
        let c = build_ast(&db, &f.to_string_lossy(), "python").unwrap();
        assert!(c.files.contains_key("ast/fn/f") && c.files.contains_key("ast/imports.tsv"));
        let n: i64 = db
            .query_row("SELECT count(*) FROM duckdb_logs WHERE type = 'QueryLog' AND regexp_matches(message, 'read_ast\\(')", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "statements that parse the file");
        let _ = fs::remove_dir_all(&dir);
    }

    /// The server is ready without the extensions: the first build loads them, with autoload
    /// off from the start.
    #[test]
    fn the_server_starts_before_its_extensions_load() {
        let root = private_tmp("late-ext");
        probe_folder(&root, "d", 1);
        let core = test_core(&root);
        let one = |sql: &str| query(&core.lock().unwrap().db, sql).unwrap().1[0][0].clone().unwrap();
        let loaded = "SELECT loaded::VARCHAR FROM duckdb_extensions() WHERE extension_name = 'sitting_duck'";
        assert_eq!(one(loaded), "false", "an extension was loaded before the first build");
        assert_eq!(one("SELECT current_setting('autoload_known_extensions')::VARCHAR"), "false");
        prebuild(&core, Path::new("d/probe-00.md"));
        assert_eq!(one(loaded), "true");
        assert!(!core.lock().unwrap().comps[Path::new("d/probe-00.md")].files.contains_key("error.txt"));
        let _ = fs::remove_dir_all(&root);
    }

    /// A log build uses no extension, so it does not wait for them to load.
    #[test]
    fn a_log_build_does_not_wait_for_the_extensions() {
        let root = private_tmp("log-no-ext");
        fs::write(root.join("app.log"), "2026-12-01T10:00:00Z INFO server: started\n").unwrap();
        let core = test_core(&root);
        prebuild(&core, Path::new("app.log"));
        let c = core.lock().unwrap();
        assert!(c.cfg.ext.get().is_none(), "a log build loaded the extensions");
        assert!(c.comps.contains_key(Path::new("app.log")));
        drop(c);
        let _ = fs::remove_dir_all(&root);
    }

    /// A TMPDIR that is a dangling link or a plain file still gives a cache: the same checks
    /// run on a base in the fallback folder, and the link is never followed to make a folder.
    #[test]
    fn a_tmpdir_that_cannot_be_a_folder_falls_back() {
        let t = private_tmp("badtmp");
        let fb = t.join("fallback");
        fs::create_dir_all(&fb).unwrap();
        let gone = t.join("gone");
        let link = t.join("link");
        std::os::unix::fs::symlink(&gone, &link).unwrap();
        let file = t.join("file");
        fs::write(&file, "x").unwrap();
        for bad in [&link, &file] {
            let b = cache_base_at(bad, &fb).unwrap_or_else(|e| panic!("{}: {e}", bad.display()));
            assert_eq!(b, fb.join("duckeyefs-cache"));
            assert!(b.is_dir());
        }
        assert!(!gone.exists(), "the dangling link was followed to make a folder");
        assert!(fs::read_to_string(&file).unwrap() == "x");
        let _ = fs::remove_dir_all(&t);
    }

    /// The same file read by many threads at once, through the fixed-name links of the cache
    /// folder: each gets a name that reads as the file.
    #[test]
    fn overlapping_reads_of_one_file_keep_their_links() {
        use std::sync::{Arc, Barrier};
        const THREADS: usize = 8;
        const ROUNDS: usize = 200;
        let dir = private_tmp("ovl-link");
        let tmp = dir.join("tmp");
        fs::create_dir_all(&tmp).unwrap();
        let barrier = Arc::new(Barrier::new(THREADS));
        let files: Vec<(String, String)> = (0..ROUNDS)
            .map(|r| {
                let a = dir.join(format!("n{r}.txt"));
                fs::write(&a, format!("body{r}\n")).unwrap();
                let g = dir.join(format!("g{r}*.txt"));
                fs::write(&g, format!("glob{r}\n")).unwrap();
                (a.to_string_lossy().to_string(), g.to_string_lossy().to_string())
            })
            .collect();
        let files = Arc::new(files);
        let hs: Vec<_> = (0..THREADS)
            .map(|_| {
                let barrier = barrier.clone();
                let files = files.clone();
                let tmp = tmp.clone();
                std::thread::spawn(move || {
                    let mut bad = Vec::new();
                    for (r, (a, g)) in files.iter().enumerate() {
                        barrier.wait();
                        match md_name(a).and_then(|l| fs::read_to_string(&l).map_err(es)) {
                            Ok(t) if t == format!("body{r}\n") => {}
                            other => bad.push(format!("md_name round {r}: {other:?}")),
                        }
                        match attach_name_in(&tmp, g).map(|l| fs::read_to_string(&l)) {
                            Some(Ok(t)) if t == format!("glob{r}\n") => {}
                            other => bad.push(format!("attach round {r}: {other:?}")),
                        }
                    }
                    bad
                })
            })
            .collect();
        let bad: Vec<String> = hs.into_iter().flat_map(|h| h.join().unwrap()).collect();
        let _ = fs::remove_dir_all(&dir);
        assert!(bad.is_empty(), "{} unreadable links: {:?}", bad.len(), &bad[..bad.len().min(3)]);
    }

    /// Two reads of the same data file at once: the stand-in files of the cache folder are
    /// whole when read, whichever build wrote them last.
    #[test]
    fn overlapping_stand_ins_of_one_file_are_whole() {
        use std::sync::{Arc, Barrier};
        const THREADS: usize = 8;
        const ROUNDS: usize = 15;
        let dir = private_tmp("ovl-stand");
        let rows: String = (0..3000).map(|i| format!("- id: {i}\n  name: row{i}\n")).collect();
        let files: Vec<String> = (0..ROUNDS)
            .map(|r| {
                let f = dir.join(format!("y{r}.yaml"));
                fs::write(&f, &rows).unwrap();
                f.to_string_lossy().to_string()
            })
            .collect();
        let files = Arc::new(files);
        let barrier = Arc::new(Barrier::new(THREADS));
        let hs: Vec<_> = (0..THREADS)
            .map(|_| {
                let (files, barrier) = (files.clone(), barrier.clone());
                std::thread::spawn(move || {
                    let mut bad = Vec::new();
                    for f in files.iter() {
                        barrier.wait();
                        match stand_in("yaml", f).and_then(|o| fs::read_to_string(&o[0].1).map_err(es)) {
                            Ok(t) if t.lines().count() == 3000 && t.ends_with("\n") => {}
                            other => bad.push(format!("{f}: {:?}", other.map(|t| t.lines().count()))),
                        }
                    }
                    bad
                })
            })
            .collect();
        let bad: Vec<String> = hs.into_iter().flat_map(|h| h.join().unwrap()).collect();
        let _ = fs::remove_dir_all(&dir);
        assert!(bad.is_empty(), "{} partial or failed stand-ins: {:?}", bad.len(), &bad[..bad.len().min(3)]);
    }

    /// The same for the sheets of a workbook.
    #[test]
    fn overlapping_workbook_stand_ins_are_whole() {
        use std::sync::{Arc, Barrier};
        const THREADS: usize = 8;
        const ROUNDS: usize = 15;
        let dir = private_tmp("ovl-sheet");
        let files: Vec<String> = (0..ROUNDS)
            .map(|r| {
                let f = dir.join(format!("w{r}.xlsx"));
                let py = "import sys,openpyxl\nwb=openpyxl.Workbook()\nws=wb.active\nfor i in range(3000): ws.append([i,'row%d'%i])\nwb.save(sys.argv[1])";
                let st = Command::new("python3").args(["-I", "-c", py]).arg(&f).status().unwrap();
                assert!(st.success());
                f.to_string_lossy().to_string()
            })
            .collect();
        let files = Arc::new(files);
        let barrier = Arc::new(Barrier::new(THREADS));
        let hs: Vec<_> = (0..THREADS)
            .map(|_| {
                let (files, barrier) = (files.clone(), barrier.clone());
                std::thread::spawn(move || {
                    let mut bad = Vec::new();
                    for f in files.iter() {
                        barrier.wait();
                        match stand_in("xlsx", f).and_then(|o| fs::read_to_string(&o[0].1).map_err(es)) {
                            Ok(t) if t.lines().count() == 3000 && t.ends_with("\n") => {}
                            other => bad.push(format!("{f}: {:?}", other.map(|t| t.lines().count()))),
                        }
                    }
                    bad
                })
            })
            .collect();
        let bad: Vec<String> = hs.into_iter().flat_map(|h| h.join().unwrap()).collect();
        let _ = fs::remove_dir_all(&dir);
        assert!(bad.is_empty(), "{} partial or failed stand-ins: {:?}", bad.len(), &bad[..bad.len().min(3)]);
    }
}

#[cfg(test)]
mod edit_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const PY: &str = "import os\n\n\ndef one():\n    return 1\n\n\ndef two():\n    return 2\n";

    struct T {
        root: PathBuf,
        core: Core,
    }

    impl Drop for T {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn setup(name: &str, mode: &str, files: &[(&str, &str)]) -> T {
        let root = std::env::temp_dir().join(format!("dkf-edit-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(&root).unwrap();
        for (f, body) in files {
            fs::write(root.join(f), body).unwrap();
        }
        let args: Vec<String> = [mode].iter().filter(|a| !a.is_empty()).map(|a| a.to_string()).collect();
        let core = make_core(root.clone(), &parse(&args), false, PathBuf::new());
        T { root, core }
    }

    impl T {
        fn ino(&mut self, file: &str, view: &str) -> u64 {
            self.core.ino(Node::View(PathBuf::from(file), view.into()))
        }
        fn source(&self, file: &str) -> String {
            fs::read_to_string(self.root.join(file)).unwrap()
        }
        fn read(&mut self, file: &str, view: &str) -> String {
            let i = self.ino(file, view);
            String::from_utf8(self.core.do_read(i, 0, 1 << 20, 0).unwrap()).unwrap()
        }
        /// As an editor writes: open, truncate, write, close.
        fn put(&mut self, file: &str, view: &str, body: &str) -> Result<(), i32> {
            let i = self.ino(file, view);
            let (fh, _) = self.core.do_open(i, libc::O_WRONLY)?;
            self.core.do_resize(i, Some(fh), 0)?;
            self.core.do_write(fh, 0, body.as_bytes())?;
            let r = self.core.do_flush(fh);
            self.core.do_release(fh);
            r
        }
    }

    #[test]
    fn a_body_edit_changes_only_its_unit_and_keeps_the_mode() {
        let mut t = setup("body", "--write=edit", &[("m.py", PY)]);
        fs::set_permissions(t.root.join("m.py"), fs::Permissions::from_mode(0o751)).unwrap();
        assert_eq!(t.read("m.py", "edit/fn/one.py"), "def one():\n    return 1\n");
        t.put("m.py", "edit/fn/one.py", "def one():\n    x = 10\n    return x\n").unwrap();
        assert_eq!(t.source("m.py"), PY.replace("    return 1\n", "    x = 10\n    return x\n"));
        assert_eq!(fs::metadata(t.root.join("m.py")).unwrap().permissions().mode() & 0o777, 0o751);
        assert_eq!(t.read("m.py", "edit/fn/two.py"), "def two():\n    return 2\n");
        assert_eq!(fs::read_dir(&t.root).unwrap().count(), 1, "a temporary file was left");
    }

    #[test]
    fn a_rename_keeps_the_doc_comment_and_attribute_single() {
        let src = "use std::fmt;\n\n/// Area.\n#[inline]\nfn area() -> u32 {\n    1\n}\n\nfn other() {}\n";
        let mut t = setup("rename", "--write=edit", &[("m.rs", src)]);
        let unit = t.read("m.rs", "edit/fn/area.rs");
        assert_eq!(unit, "/// Area.\n#[inline]\nfn area() -> u32 {\n    1\n}\n");
        t.put("m.rs", "edit/fn/area.rs", &unit.replace("fn area", "fn size")).unwrap();
        assert_eq!(t.source("m.rs"), src.replace("fn area", "fn size"));
        assert!(t.read("m.rs", "edit/fn/size.rs").contains("fn size"));
    }

    #[test]
    fn an_edit_that_breaks_the_syntax_or_loses_the_unit_is_refused() {
        let mut t = setup("syntax", "--write=edit", &[("m.py", PY)]);
        assert_eq!(t.put("m.py", "edit/fn/one.py", "def one(:\n    return 1\n"), Err(libc::EINVAL));
        assert_eq!(t.put("m.py", "edit/fn/one.py", ""), Err(libc::EINVAL));
        assert_eq!(t.put("m.py", "edit/fn/one.py", "class one:\n    pass\n"), Err(libc::EINVAL));
        assert_eq!(t.source("m.py"), PY);
    }

    #[test]
    fn a_source_changed_between_open_and_close_is_refused() {
        let mut t = setup("stale", "--write=edit", &[("m.py", PY)]);
        let i = t.ino("m.py", "edit/fn/one.py");
        let (fh, _) = t.core.do_open(i, libc::O_RDWR).unwrap();
        t.core.do_write(fh, 0, b"def uno():\n    return 1\n").unwrap();
        let other = PY.replace("return 2", "return 3");
        fs::write(t.root.join("m.py"), &other).unwrap();
        assert_eq!(t.core.do_flush(fh), Err(libc::ESTALE));
        assert_eq!(t.source("m.py"), other);
    }

    /// A shell closes a copy of the descriptor before it writes: an early refused flush must
    /// not spoil the write, and a later flush after more writes must not see its own commit as
    /// a change by someone else.
    #[test]
    fn several_flushes_of_one_open_file_work() {
        let mut t = setup("flush", "--write=edit", &[("m.py", PY)]);
        let i = t.ino("m.py", "edit/fn/one.py");
        let (fh, _) = t.core.do_open(i, libc::O_WRONLY).unwrap();
        t.core.do_resize(i, Some(fh), 0).unwrap();
        assert_eq!(t.core.do_flush(fh), Err(libc::EINVAL));
        t.core.do_write(fh, 0, b"def one():\n").unwrap();
        t.core.do_write(fh, 11, b"    return 5\n").unwrap();
        t.core.do_flush(fh).unwrap();
        t.core.do_write(fh, 24, b"    # done\n").unwrap();
        t.core.do_flush(fh).unwrap();
        assert_eq!(t.source("m.py"), PY.replace("return 1\n", "return 5\n    # done\n"));
    }

    #[test]
    fn a_broken_file_takes_an_edit_that_adds_no_error_and_no_other() {
        let src = "def one():\n    return 1\n\n\nclass Box(:\n    pass\n";
        let mut t = setup("broken", "--write=edit", &[("m.py", src)]);
        t.put("m.py", "edit/fn/one.py", "def one():\n    return 7\n").unwrap();
        let now = src.replace("return 1", "return 7");
        assert_eq!(t.source("m.py"), now);
        assert_eq!(t.put("m.py", "edit/fn/one.py", "def one():\n    return )\n"), Err(libc::EINVAL));
        assert_eq!(t.source("m.py"), now);
    }

    #[test]
    fn a_symlinked_source_is_refused() {
        let mut t = setup("link", "--write=edit", &[("real.py", PY)]);
        std::os::unix::fs::symlink(t.root.join("real.py"), t.root.join("m.py")).unwrap();
        assert_eq!(t.put("m.py", "edit/fn/one.py", "def one():\n    return 9\n"), Err(libc::ELOOP));
        assert_eq!(t.source("real.py"), PY);
    }

    #[test]
    fn without_write_nothing_takes_a_write() {
        let mut t = setup("ro", "", &[("m.py", PY)]);
        for view in ["edit/fn/one.py", "ast/fn/one", "ast/fn/one.py"] {
            assert_eq!(t.put("m.py", view, "x = 1\n"), Err(libc::EROFS), "{view}");
        }
        assert!(t.read("m.py", "ast/fn/one").starts_with("     4\t"));
        assert!(!t.core.comps[Path::new("m.py")].files.keys().any(|k| k.starts_with("edit/")));
    }

    #[test]
    fn views_mode_shows_exact_bytes_and_takes_writes() {
        let mut t = setup("views", "--write=views", &[("m.py", PY)]);
        assert_eq!(t.read("m.py", "ast/fn/one"), "def one():\n    return 1\n");
        t.put("m.py", "ast/fn/one", "def one():\n    return 4\n").unwrap();
        t.put("m.py", "ast/fn/two.py", "def two():\n    return 8\n").unwrap();
        assert_eq!(t.source("m.py"), PY.replace("return 1", "return 4").replace("return 2", "return 8"));
        assert_eq!(t.put("m.py", "ast/fn/one.json", "{}"), Err(libc::EACCES));
        assert_eq!(t.put("m.py", "outline.tsv", "x"), Err(libc::EACCES));
    }

    #[test]
    fn a_markdown_section_takes_a_write_and_keeps_its_level_and_fences() {
        let src = "# Title\n\n## Alpha\n\n* one\n\n## Beta\n\ntext\n";
        for (mode, view) in [("--write=edit", "edit/sec/alpha.md"), ("--write=views", "doc/sec/alpha")] {
            let mut t = setup("md", mode, &[("d.md", src)]);
            assert_eq!(t.read("d.md", view), "## Alpha\n\n* one\n");
            assert_eq!(t.put("d.md", view, "### Alpha\n\n* one\n"), Err(libc::EINVAL));
            assert_eq!(t.put("d.md", view, "## Alpha\n\n```\n* one\n"), Err(libc::EINVAL));
            assert_eq!(t.source("d.md"), src);
            t.put("d.md", view, "## Alpha\n\n* two\n").unwrap();
            assert_eq!(t.source("d.md"), src.replace("* one", "* two"));
        }
    }

    #[test]
    fn go_methods_and_structs_take_writes_and_other_units_do_not() {
        let go = "package p\n\n// Box holds.\ntype Box struct {\n\tn int\n}\n\n// Area of it.\nfunc (b Box) Area() int {\n\treturn b.n\n}\n";
        let mut t = setup("go", "--write=edit", &[("m.go", go), ("m.js", "function f() {\n  return 1\n}\n")]);
        let m = t.read("m.go", "edit/fn/Box.Area.go");
        assert!(m.starts_with("// Area of it.\nfunc"), "{m}");
        t.put("m.go", "edit/fn/Box.Area.go", &m.replace("b.n", "b.n * 2")).unwrap();
        let s = t.read("m.go", "edit/type/Box.go");
        assert!(s.starts_with("// Box holds.\ntype Box"), "{s}");
        t.put("m.go", "edit/type/Box.go", &s.replace("n int", "n, m int")).unwrap();
        assert_eq!(t.source("m.go"), go.replace("b.n\n", "b.n * 2\n").replace("n int", "n, m int"));
        assert_eq!(t.put("m.js", "ast/fn/f", "x"), Err(libc::EACCES));
    }
}
