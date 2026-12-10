//! duckeyefs, v0.1.0 layout prototype (spec: docs/dev/duckeyefs-v0.1.0.md on branch
//! spec/duckeyefs-v0.1.0). Mounts a folder read-only. Real files pass through. Each folder
//! `P` gets one hidden folder `P/.@/`, with a companion folder `P/.@/NAME/` for each supported
//! file and each subfolder; the mount root's own companion is `.@/.@/`. A companion lists
//! nothing at its top (unless `--show`), and answers reads by name:
//!
//! ```text
//! .@/server.go/README.md               what is here, with real paths
//! .@/server.go/outline.tsv             file kind level name start end lines words unit
//! .@/server.go/ast/fn/conn.serve       one function, with file line numbers
//! .@/install.md/doc/sec/options        one section
//! .@/sales.csv/data/col/region         one column, one value a line
//! .@/server.go/dynamic/text:timeout/hits  a query: one field:value term per path part
//! .@/server.go/bin/search timeout      the verb over dynamic/
//! .@/docs/outline.tsv                  a folder table: every file under docs/
//! ```
//!
//! Prototype limits, against the spec: single-threaded (builds block the FUSE thread); the
//! `sel:` term runs the duckeye CLI; YAML and XLSX are read through a Python stand-in, because
//! this container has no `yaml` or `excel` DuckDB extension; the log reader is the spike's own
//! line parser, not duck_hunt; a subset of the formats in section 5.

use duckdb::Connection;
use fuser::{
    FileAttr, FileType, Filesystem, MountOption, ReplyAttr, ReplyData, ReplyDirectory, ReplyEntry, Request,
};
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
        }
    }
    fn unit_path(&self, i: usize) -> String {
        let u = &self.units[i];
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

fn build_doc(db: &Connection, reader: &str, path: &str) -> Result<Comp, String> {
    let mut c = Comp::new("doc", path);
    let rows: Vec<(i64, String, i32, i64, Option<String>)> = {
        let mut st = db.prepare_cached(&SECTIONS_SQL.replace("READER", reader)).map_err(es)?;
        let r = st
            .query_map([path], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .map_err(es)?
            .collect::<Result<_, _>>()
            .map_err(es)?;
        r
    };
    let lined = reader == "read_markdown_blocks";
    let text = if lined { fs::read_to_string(path).map_err(es)? } else { String::new() };
    let lines: Vec<&str> = text.lines().collect();
    let (heads, fences) = if lined { scan_md(&lines) } else { (Vec::new(), Vec::new()) };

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
    for (_, title, level, eo, md) in rows {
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
    // Section views.
    for (k, (_, i)) in sec_orders.iter().enumerate() {
        let u = c.units[*i].clone();
        let p = format!("doc/sec/{}", u.key);
        let bare = match (u.start, u.end) {
            (Some(a), Some(z)) => numbered(&lines, a as usize, z as usize),
            _ => sec_md[k].clone(),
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
            .query_map([path], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, Option<String>>(2)?.unwrap_or_default())))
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
    // Tables, links, images, metadata: panduck's ATTACH views.
    if db.execute_batch(&format!("ATTACH {} AS dkf_doc (TYPE panduck, READ_ONLY)", lit(path))).is_ok() {
        let tabs = query(db, "SELECT view, coalesce(title, ''), element_order::VARCHAR FROM dkf_doc.tables ORDER BY n").map(|r| r.1).unwrap_or_default();
        for t in tabs {
            let view = t[0].clone().unwrap_or_default();
            let eo: i64 = t[2].as_deref().unwrap_or("0").parse().unwrap_or(0);
            if let Ok((cols, rows)) = query(db, &format!("SELECT COLUMNS(*)::VARCHAR FROM dkf_doc.\"{}\"", view.replace('"', "\"\""))) {
                put_table(&mut c, &format!("doc/table/{view}"), &cols, &rows, true, true);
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
        for (name, sql) in [
            ("links", "SELECT text, address, title FROM dkf_doc.links ORDER BY element_order"),
            ("images", "SELECT alt, address, title FROM dkf_doc.images ORDER BY element_order"),
            ("metadata", "SELECT key, value FROM dkf_doc.metadata"),
        ] {
            if let Ok((cols, rows)) = query(db, sql) {
                if !rows.is_empty() {
                    put_table(&mut c, &format!("doc/{name}"), &cols, &rows, false, false);
                }
            }
        }
        let _ = db.execute_batch("DETACH dkf_doc");
    }
    let whole: Option<String> =
        db.prepare_cached(&WHOLE_SQL.replace("READER", reader)).and_then(|mut s| s.query_row([path], |r| r.get(0))).map_err(es)?;
    c.files.insert("doc.md".into(), whole.unwrap_or_default().into_bytes());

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
fn defs_sql(lang: &str) -> String {
    format!(
        "WITH a AS (SELECT * FROM read_ast(?, '{lang}')), \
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
    let rows: Vec<(String, String, String, i64, i64, i64, String, bool)> = {
        let mut st = db.prepare_cached(&defs_sql(lang)).map_err(es)?;
        let r = st
            .query_map([path], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))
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
        &format!(
            "SELECT start_line::VARCHAR, split_part(peek, chr(10), 1) FROM read_ast({}, '{lang}') \
             WHERE semantic_type_to_string(semantic_type) LIKE 'EXTERNAL_IMPORT%' AND is_construct(flags) ORDER BY start_line",
            lit(path)
        ),
    ) {
        if !rows.is_empty() {
            put_table(&mut c, "ast/imports", &strs(&["line", "text"]), &rows, false, false);
        }
    }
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

fn build_log(path: &str) -> Result<Comp, String> {
    let mut c = Comp::new("log", path);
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
    Ok(c)
}

// ---------------------------------------------------------------------------------------
// data

fn cache_dir(path: &str) -> PathBuf {
    let md = fs::metadata(path).ok();
    let stamp = md.map(|m| format!("{}-{}", m.mtime_nsec() + m.mtime() * 1_000_000_000, m.len())).unwrap_or_default();
    let mut h: u64 = 1469598103934665603;
    for b in format!("{path}|{stamp}").bytes() {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    std::env::temp_dir().join("duckeyefs-cache").join(format!("{h:016x}"))
}

fn stand_in(kind: &str, path: &str) -> Result<Vec<(String, String)>, String> {
    let out = cache_dir(path);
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
        Data::Xlsx => {
            let f = stand_in("xlsx", path)?;
            let sheets: Vec<(String, String)> = f.iter().map(|(n, p)| (n.clone(), format!("read_csv({})", lit(p)))).collect();
            (sheets.first().map(|s| s.1.clone()).ok_or("the workbook has no sheets")?, sheets)
        }
    })
}

fn build_data(db: &Connection, d: Data, path: &str) -> Result<Comp, String> {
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
    c.files.insert("data.tsv".into(), render_tsv(&cols, &rows).into_bytes());
    c.hidden.insert("data.csv".into(), render_csv(&cols, &rows).into_bytes());
    c.hidden.insert("data.md".into(), render_md(&cols, &rows).into_bytes());
    c.hidden.insert("data.json".into(), json.iter().map(|r| r[0].clone().unwrap_or_default() + "\n").collect::<String>().into_bytes());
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
            put_table(&mut c, &format!("data/sheet/{}", pct(name)), &scols, &srows, true, true);
            c.units.push(Unit {
                kind: "sheet",
                key: pct(name),
                okind: "sheet".into(),
                level: 1,
                name: name.clone(),
                start: None,
                end: None,
                words: Some(srows.len() as i64),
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

fn readmes(c: &mut Comp, name: &str, bin: bool, src_ext: &str) {
    let m = c.model;
    let mut s = format!("# .@/{name}/\n\nduckeye's views of `{name}` ({m} model). Paths are relative to this folder.\n\n## Views\n\n");
    s += "- `outline.tsv` (also `.json`, `.md`): one row per unit: file kind level name start end lines words_incl_subsections unit. \
The `unit` column is the path to read.\n";
    match m {
        "doc" => s += "- `doc.md`: the whole document as markdown.\n",
        "log" => s += "- `log.tsv` (also `.json`; `log.md` gives counts): one row per entry: file line time level source message. \
Stack lines are joined to their entry with ` | `.\n",
        "data" => s += &format!("- `data.tsv` (also `.csv`, `.json`, `.md`): all {} rows.\n", c.blocks.len()),
        _ => {}
    }
    for (k, n) in kind_counts(c) {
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
            _ => "`data` (the rows, typed), `schema`, `outline`, and one view per sheet",
        };
        s += &format!("- `bin/duckdb [-c SQL]`: DuckDB with this file as database `f`, already in use: {views}. Example: `bin/duckdb -c 'FROM outline LIMIT 5'`.\n");
    }
    c.files.insert("README.md".into(), s.into_bytes());
    // The model folder's own README.md.
    if c.files.keys().any(|k| k.starts_with(&format!("{m}/"))) {
        let mut r = format!("# {m}/ of `{name}`\n\n");
        for (k, n) in kind_counts(c) {
            let ex = examples(c, k, 3).iter().map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", ");
            r += &format!("- `{k}/` ({n}): {ex}\n");
        }
        for f in c.files.keys().filter(|k| k.starts_with(&format!("{m}/")) && k.matches('/').count() == 1) {
            r += &format!("- `{f}`\n");
        }
        if m == "data" {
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
        "doc" => format!("ATTACH {s} AS f (TYPE panduck, READ_ONLY); USE f;"),
        "ast" => format!(
            "ATTACH ':memory:' AS f; USE f; CREATE VIEW ast AS SELECT * FROM read_ast({s}, '{}'); {outline} \
CREATE VIEW fn AS FROM outline WHERE unit LIKE 'ast/fn/%'; CREATE VIEW type AS FROM outline WHERE unit LIKE 'ast/type/%'; \
CREATE VIEW var AS FROM outline WHERE unit LIKE 'ast/var/%'; CREATE VIEW mod AS FROM outline WHERE unit LIKE 'ast/mod/%';",
            lang.unwrap_or("")
        ),
        "log" => "ATTACH ':memory:' AS f; USE f; CREATE VIEW log AS SELECT * FROM read_csv('$C/log.tsv', delim = '\\t', header = true, quote = '', escape = '');".into(),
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
    let suf: Vec<usize> = pool.iter().copied().filter(|&i| c.units[i].key.ends_with(&tail)).collect();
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
    let data = c.model == "data";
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
    /// `DIR/.@/`.
    Dot(PathBuf),
    /// A path inside the companion of a file or folder ("" is the companion itself).
    View(PathBuf, String),
}

enum Ent {
    File(u64, bool),
    Dir,
}

struct DuckeyeFs {
    src: PathBuf,
    show: bool,
    bin: bool,
    log: bool,
    cli: String,
    duckdb: String,
    db: Connection,
    inos: HashMap<Node, u64>,
    nodes: Vec<Node>,
    comps: HashMap<PathBuf, Comp>,
    uid: u32,
    gid: u32,
}

fn stamp_of(md: &fs::Metadata) -> (i64, u64) {
    (md.mtime() * 1_000_000_000 + md.mtime_nsec(), md.len())
}

impl DuckeyeFs {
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

    /// Files under `dir` (relative to the source root) that have a model; names starting with `.` left out.
    fn walk(&self, dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = fs::read_dir(self.abs(dir)) else { return };
        let mut names: Vec<(String, bool)> = rd.flatten().map(|e| (e.file_name().to_string_lossy().to_string(), e.path().is_dir())).collect();
        names.sort();
        for (n, d) in names {
            if n.starts_with('.') {
                continue;
            }
            let rel = dir.join(&n);
            if d {
                self.walk(&rel, out);
            } else if model_of(&n).is_some() {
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
        a.is_file() && rel.file_name().is_some_and(|n| model_of(&n.to_string_lossy()).is_some())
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
            }
            if self.comps.get(rel).is_some_and(|c| c.stamp == st) {
                return true;
            }
            let t = Instant::now();
            let c = self.build_folder(rel, &kids, st);
            if self.log {
                eprintln!("duckeyefs: built folder {} ({} files) in {:.1} ms", rel.display(), kids.len(), t.elapsed().as_secs_f64() * 1e3);
            }
            self.comps.insert(rel.to_path_buf(), c);
            return true;
        }
        let st = stamp_of(&md);
        if self.comps.get(rel).is_some_and(|c| c.stamp == st) {
            return true;
        }
        let Some(name) = rel.file_name().map(|n| n.to_string_lossy().to_string()) else { return false };
        let Some(model) = model_of(&name) else { return false };
        let t = Instant::now();
        let p = abs.to_string_lossy().to_string();
        let built = match model {
            Model::Doc(r) => build_doc(&self.db, r, &p),
            Model::Ast(l) => build_ast(&self.db, &p, l),
            Model::Log => build_log(&p),
            Model::Data(d) => build_data(&self.db, d, &p),
        };
        let mut c = match built {
            Ok(c) => c,
            Err(e) => {
                let mut c = Comp::new(model_name(model), &p);
                c.files.insert("error.txt".into(), format!("{e}\n").into_bytes());
                c.files.insert("README.md".into(), format!("# .@/{name}/\n\nduckeye could not read this file: see error.txt.\n").into_bytes());
                c.stamp = st;
                self.comps.insert(rel.to_path_buf(), c);
                return true;
            }
        };
        c.stamp = st;
        let ext = Path::new(&name).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        readmes(&mut c, &name, self.bin, &ext);
        c.files.insert("dynamic/README.md".into(), DYNAMIC_README.as_bytes().to_vec());
        if self.bin {
            let lang = if let Model::Ast(l) = model { Some(l) } else { None };
            verbs(&mut c, &self.cli, &self.duckdb, &[p.clone()], lang);
        }
        if self.log {
            eprintln!("duckeyefs: built {} views of {} in {:.1} ms", c.files.len() + c.hidden.len(), rel.display(), t.elapsed().as_secs_f64() * 1e3);
        }
        self.comps.insert(rel.to_path_buf(), c);
        true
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
        if !logs.is_empty() {
            let cols = strs(&LOG_COLS);
            c.files.insert("log.tsv".into(), render_tsv(&cols, &logs).into_bytes());
            c.hidden.insert("log.json".into(), render_jsonl(&cols, &logs).into_bytes());
        }
        let name = if rel.as_os_str().is_empty() { "the mount root".to_string() } else { format!("`{}`", rel.display()) };
        let mut s = format!("# Folder companion of {name}\n\nTables and queries over every file under this folder that duckeye reads ({} files, recursive).\n\n", kids.len());
        for (m, n) in &models {
            s += &format!("- {m}: {n} files\n");
        }
        let ex = kids.first().map(|k| k.strip_prefix(rel).unwrap_or(k).to_path_buf()).unwrap_or_default();
        let ex_parent = ex.parent().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
        let ex_name = ex.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
        let ex_path = if ex_parent.is_empty() { format!("../{ex_name}/ (a sibling of this folder in `.@/`)") } else { format!("{ex_parent}/.@/{ex_name}/") };
        s += "\n## Views\n\n- `outline.tsv` (also `.json`, `.md`): every file's outline, one header; the `file` column is relative to this folder, \
and `unit` is relative to that file's companion.\n";
        if !logs.is_empty() {
            s += "- `log.tsv` (also `.json`): every log's entries.\n";
        }
        s += &format!(
            "- `dynamic/TERMS/hits`: a query over every file; each header starts with the file. See `dynamic/README.md`.\n\n\
Each file's own views are in the `.@/` of its folder: for example `{ex_path}` holds its `README.md`, `outline.tsv` and the rest.\n"
        );
        if self.bin {
            s += "\n## Verbs\n\n- `bin/search WORDS...`: `dynamic/text:WORDS/hits` over every file.\n- `bin/select SELECTOR`: over every code file and document.\n\
- `bin/duckeye ARGS...`: the CLI on every file.\n";
        }
        c.files.insert("README.md".into(), s.into_bytes());
        c.files.insert("dynamic/README.md".into(), DYNAMIC_README.as_bytes().to_vec());
        if self.bin {
            let files: Vec<String> = kids.iter().map(|k| self.abs(k).to_string_lossy().to_string()).collect();
            verbs(&mut c, &self.cli, &self.duckdb, &files, None);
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
        {
            let c = self.comps.get(rel)?;
            if let Some(b) = c.files.get(p).or_else(|| c.hidden.get(p)) {
                if p.starts_with('_') {
                    return None;
                }
                return Some(Ent::File(b.len() as u64, p.starts_with("bin/")));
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
                        if let Ok(r) = run_terms(kc, &t, &self.cli) {
                            parts.push((kc, f, r));
                        }
                    }
                } else {
                    match run_terms(c, &t, &self.cli) {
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
        let kind = if md.is_dir() { FileType::Directory } else { FileType::RegularFile };
        FileAttr {
            ino,
            size: md.len(),
            blocks: md.blocks(),
            atime: md.accessed().unwrap_or(UNIX_EPOCH),
            mtime: md.modified().unwrap_or(UNIX_EPOCH),
            ctime: md.modified().unwrap_or(UNIX_EPOCH),
            crtime: md.modified().unwrap_or(UNIX_EPOCH),
            kind,
            perm: (md.mode() & 0o555) as u16,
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

    fn attr_of(&mut self, ino: u64, n: &Node) -> Option<FileAttr> {
        match n {
            Node::Real(rel) => fs::metadata(self.abs(rel)).ok().map(|md| self.attr_real(ino, &md)),
            Node::Dot(dir) => {
                let m = fs::metadata(self.abs(dir)).ok()?.modified().ok()?;
                Some(self.attr_view(ino, true, 0, m, false))
            }
            Node::View(rel, p) => {
                let m = fs::metadata(self.abs(rel)).ok()?.modified().ok()?;
                match self.entry(rel, p)? {
                    Ent::Dir => Some(self.attr_view(ino, true, 0, m, false)),
                    Ent::File(n, x) => Some(self.attr_view(ino, false, n, m, x)),
                }
            }
        }
    }
}

impl Filesystem for DuckeyeFs {
    fn lookup(&mut self, _req: &Request, parent: u64, name: &OsStr, reply: ReplyEntry) {
        let Some(pn) = self.node(parent) else { return reply.error(libc::ENOENT) };
        let name = name.to_string_lossy().to_string();
        let child = match pn {
            Node::Real(dir) => {
                if name == DOT && !self.abs(&dir.join(DOT)).exists() && self.abs(&dir).is_dir() {
                    Node::Dot(dir)
                } else {
                    Node::Real(dir.join(&name))
                }
            }
            Node::Dot(dir) => {
                if name == DOT && dir.as_os_str().is_empty() {
                    Node::View(PathBuf::new(), String::new())
                } else if name.starts_with('.') || !self.has_comp(&dir.join(&name)) {
                    return reply.error(libc::ENOENT);
                } else {
                    Node::View(dir.join(&name), String::new())
                }
            }
            Node::View(rel, p) => Node::View(rel, if p.is_empty() { name } else { format!("{p}/{name}") }),
        };
        let ino = self.ino(child.clone());
        match self.attr_of(ino, &child) {
            Some(a) => reply.entry(&TTL, &a, 0),
            None => reply.error(libc::ENOENT),
        }
    }

    fn getattr(&mut self, _req: &Request, ino: u64, _fh: Option<u64>, reply: ReplyAttr) {
        let Some(n) = self.node(ino) else { return reply.error(libc::ENOENT) };
        match self.attr_of(ino, &n) {
            Some(a) => reply.attr(&TTL, &a),
            None => reply.error(libc::ENOENT),
        }
    }

    fn read(&mut self, _req: &Request, ino: u64, _fh: u64, offset: i64, size: u32, _flags: i32, _lock: Option<u64>, reply: ReplyData) {
        let Some(n) = self.node(ino) else { return reply.error(libc::ENOENT) };
        match n {
            Node::Real(rel) => {
                let mut buf = vec![0u8; size as usize];
                match fs::File::open(self.abs(&rel)).and_then(|f| f.read_at(&mut buf, offset as u64)) {
                    Ok(k) => reply.data(&buf[..k]),
                    Err(e) => reply.error(e.raw_os_error().unwrap_or(libc::EIO)),
                }
            }
            Node::View(rel, p) => {
                if !matches!(self.entry(&rel, &p), Some(Ent::File(..))) {
                    return reply.error(libc::ENOENT);
                }
                let Some(c) = self.comps.get(&rel) else { return reply.error(libc::ENOENT) };
                match c.files.get(&p).or_else(|| c.hidden.get(&p)) {
                    Some(b) => {
                        let a = (offset as usize).min(b.len());
                        let z = (a + size as usize).min(b.len());
                        reply.data(&b[a..z])
                    }
                    None => reply.error(libc::ENOENT),
                }
            }
            Node::Dot(_) => reply.error(libc::EISDIR),
        }
    }

    fn readdir(&mut self, _req: &Request, ino: u64, _fh: u64, offset: i64, mut reply: ReplyDirectory) {
        let Some(n) = self.node(ino) else { return reply.error(libc::ENOENT) };
        let mut entries: Vec<(Node, FileType, String)> = Vec::new();
        match &n {
            Node::Real(dir) => {
                let Ok(rd) = fs::read_dir(self.abs(dir)) else { return reply.error(libc::ENOTDIR) };
                let mut names: Vec<(String, bool)> = rd.flatten().map(|e| (e.file_name().to_string_lossy().to_string(), e.path().is_dir())).collect();
                names.sort();
                if !names.iter().any(|(n, _)| n == DOT) {
                    entries.push((Node::Dot(dir.clone()), FileType::Directory, DOT.into()));
                }
                for (name, is_dir) in names {
                    let kind = if is_dir { FileType::Directory } else { FileType::RegularFile };
                    entries.push((Node::Real(dir.join(&name)), kind, name));
                }
            }
            Node::Dot(dir) => {
                let Ok(rd) = fs::read_dir(self.abs(dir)) else { return reply.error(libc::ENOTDIR) };
                let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
                names.sort();
                for name in names {
                    if !name.starts_with('.') && self.has_comp(&dir.join(&name)) {
                        entries.push((Node::View(dir.join(&name), String::new()), FileType::Directory, name));
                    }
                }
            }
            Node::View(rel, p) => {
                let list: Vec<(String, bool)> = if p.is_empty() && !self.show {
                    Vec::new()
                } else if let Some(q) = p.strip_prefix("dynamic/") {
                    let parts: Vec<&str> = q.split('/').collect();
                    match parse_terms(&parts) {
                        Ok(_) => RESULTS.iter().map(|r| (r.to_string(), false)).collect(),
                        Err(_) => vec![("error.txt".into(), false)],
                    }
                } else {
                    if !self.ensure(rel) {
                        return reply.error(libc::ENOENT);
                    }
                    self.comps.get(rel).map(|c| c.children(p)).unwrap_or_default()
                };
                for (name, is_dir) in list {
                    let cp = if p.is_empty() { name.clone() } else { format!("{p}/{name}") };
                    let kind = if is_dir { FileType::Directory } else { FileType::RegularFile };
                    entries.push((Node::View(rel.clone(), cp), kind, name));
                }
            }
        }
        let mut all = vec![(ino, FileType::Directory, ".".to_string()), (ino, FileType::Directory, "..".to_string())];
        for (node, kind, name) in entries {
            all.push((self.ino(node), kind, name));
        }
        for (i, (ino, kind, name)) in all.into_iter().enumerate().skip(offset as usize) {
            if reply.add(ino, (i + 1) as i64, kind, &name) {
                break;
            }
        }
        reply.ok()
    }
}

fn on_path(prog: &str) -> bool {
    let last = prog.split_whitespace().last().unwrap_or(prog);
    if last.contains('/') {
        return Path::new(last).exists();
    }
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(last).is_file()))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let show = args.iter().any(|a| a == "--show");
    let bin = !args.iter().any(|a| a == "--no-bin");
    let pos: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    if pos.len() != 2 {
        eprintln!("usage: duckeyefs [--show] [--no-bin] SOURCE MOUNTPOINT\n  DUCKEYEFS_LOG=1 prints each build's time");
        std::process::exit(2);
    }
    let src = fs::canonicalize(pos[0]).expect("source folder");
    let db = Connection::open_in_memory().expect("duckdb");
    for e in ["markdown", "duck_block_utils", "sitting_duck", "panduck", "json", "parquet"] {
        let _ = db.execute_batch(&format!("LOAD {e};"));
    }
    let cli = std::env::var("DUCKEYEFS_CLI").unwrap_or_else(|_| "duckeye".into());
    let duckdb = std::env::var("DUCKEYEFS_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    for (what, p) in [("duckeye", &cli), ("duckdb", &duckdb)] {
        if !on_path(p) {
            eprintln!("duckeyefs: {what} is not on the PATH; bin/{what} will fail");
        }
    }
    let mut fs = DuckeyeFs {
        src,
        show,
        bin,
        log: std::env::var_os("DUCKEYEFS_LOG").is_some(),
        cli,
        duckdb,
        db,
        inos: HashMap::new(),
        nodes: Vec::new(),
        comps: HashMap::new(),
        uid: unsafe { libc::getuid() },
        gid: unsafe { libc::getgid() },
    };
    fs.ino(Node::Real(PathBuf::new()));
    let opts = [MountOption::RO, MountOption::FSName("duckeyefs".into()), MountOption::Subtype("duckeyefs".into())];
    fuser::mount2(fs, pos[1], &opts).expect("mount");
}
