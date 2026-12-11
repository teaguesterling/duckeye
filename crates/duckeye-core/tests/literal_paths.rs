//! A file name is not a glob (B1). `a[1].csv`, `a*.csv` and `a?.csv` are files; DuckDB's
//! file readers take them for patterns and open `a1.csv`, or every file that matches.
//!
//! For each SQL the core builds around a path, these tests put the files `a1`, `a[1]`, `a*`, `a?`
//! in one folder, each with its own marker, and a folder `h[1]/` beside `h1/`. The SQL for each
//! file must show that file's marker and no other. A reader that takes a path literally is in
//! the list too: the fix must leave it working.
//!
//! The bind sites (a `?` the app fills) are tested where they are bound: the tests of
//! `duckeye-app`'s engine.rs.
//!
//! Run: DUCKEYE_TEST_DUCKDB=<engine with its extensions linked in> cargo test -p duckeye-core --test literal_paths
use duckeye_core::reader::Reader;
use duckeye_core::{data, docsource, source};
use std::path::Path;
use std::process::Command;

const NAMES: [(&str, &str); 4] = [("a1", "MKONE"), ("a[1]", "MKBRK"), ("a*", "MKSTAR"), ("a?", "MKQM")];

fn engine() -> String { std::env::var("DUCKEYE_TEST_DUCKDB").expect("set DUCKEYE_TEST_DUCKDB to an engine with its extensions linked in") }

fn run(sql: &str) -> Result<String, String> {
    let out = Command::new(engine()).args(["-no-agent", "-csv", "-noheader", "-c", sql]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() { Ok(text) } else { Err(format!("{} {}", String::from_utf8_lossy(&out.stderr).trim(), text)) }
}

fn lit(s: &str) -> String { format!("'{}'", s.replace('\'', "''")) }

/// How a case writes a file with a marker in it.
enum Write {
    Text(&'static str),
    Pandoc(&'static str),
    Copy(&'static str),
    Database,
}

impl Write {
    fn file(&self, path: &Path, marker: &str) {
        let scratch = path.with_file_name("scratch.tmp");
        let _ = std::fs::remove_file(&scratch);
        let s = scratch.display().to_string();
        match self {
            Write::Text(t) => { std::fs::write(path, t.replace("{m}", marker)).unwrap(); return; }
            Write::Pandoc(fmt) => {
                let mut c = Command::new("pandoc").args(["-f", "markdown", "-t", fmt, "-s", "-o", &s]).stdin(std::process::Stdio::piped()).spawn().expect("pandoc");
                std::io::Write::write_all(c.stdin.as_mut().unwrap(), format!("# {marker}\n\n{marker} body\n").as_bytes()).unwrap();
                assert!(c.wait().unwrap().success());
            }
            Write::Copy(opts) => { run(&format!("COPY (SELECT {} AS v) TO {} ({opts})", lit(marker), lit(&s))).unwrap(); }
            Write::Database => { run(&format!("ATTACH {} AS d; CREATE TABLE d.t AS SELECT {} AS v; DETACH d", lit(&s), lit(marker))).unwrap(); }
        }
        std::fs::rename(&scratch, path).unwrap();
    }
}

const PAGE: &str = "<html><head><title>{m}</title></head><body><h1>{m}</h1><a href=\"https://e.com/{m}\">x</a>\
    <table><tr><th>{m}</th></tr><tr><td>1</td></tr></table>\
    <script type=\"application/ld+json\">{\"@type\":\"T\",\"name\":\"{m}\"}</script></body></html>";

type Sql = Box<dyn Fn(&str) -> String>;
struct Case { label: &'static str, ext: &'static str, write: Write, sql: Sql }

fn case(label: &'static str, ext: &'static str, write: Write, sql: impl Fn(&str) -> String + 'static) -> Case {
    Case { label, ext, write, sql: Box::new(sql) }
}

/// The core's SQL for one path, as the app runs it: every statement, then the rows.
fn loaded(reader: Reader) -> impl Fn(&str) -> String {
    move |p| format!("{}; SELECT to_json(list(t)) FROM duckeye_data t", data::load_sql(reader, p, false).unwrap())
}
fn rows(sql: String) -> String { format!("SELECT to_json(list(t)) FROM ({sql}) t") }

fn cases() -> Vec<Case> {
    vec![
        // Readers that glob a path (measured).
        case("load csv", "csv", Write::Text("v\n{m}\n"), loaded(Reader::Csv)),
        case("load json", "json", Write::Text("[{\"v\":\"{m}\"}]\n"), loaded(Reader::Json)),
        case("load parquet", "parquet", Write::Copy("FORMAT parquet"), loaded(Reader::Parquet)),
        case("load lines", "py", Write::Text("x = '{m}'\n"), loaded(Reader::Lines)),
        case("load html blocks", "html", Write::Text(PAGE), loaded(Reader::Html)),
        case("found csv", "csv", Write::Text("v\n{m}\n"), |p| rows(docsource::found_read_sql("csv", p))),
        case("found tsv", "tsv", Write::Text("v\n{m}\n"), |p| rows(docsource::found_read_sql("tsv", p))),
        case("found json", "json", Write::Text("[{\"v\":\"{m}\"}]\n"), |p| rows(docsource::found_read_sql("json", p))),
        case("html: headings", "html", Write::Text(PAGE), |p| rows(docsource::builtin_sql("headings", Reader::Html, false, p).unwrap())),
        case("html: tables", "html", Write::Text(PAGE), |p| rows(docsource::tables_sql(Reader::Html, false, p, &["t".to_string()]).unwrap())),
        case("html extract meta", "html", Write::Text(PAGE), |p| rows(data::extract_sql("meta", p))),
        case("html extract links", "html", Write::Text(PAGE), |p| rows(data::extract_sql("links", p))),
        case("html extract structured", "html", Write::Text(PAGE), |p| rows(data::extract_sql("structured", p))),
        case("html page tables", "html", Write::Text(PAGE), |p| rows(data::tables_sql(p))),
        case("xlsx sheet", "xlsx", Write::Copy("FORMAT xlsx, HEADER true, SHEET 'S'"), |p| rows(source::Table::sheet(p, "S").select())),
        // Readers that take a path literally (measured): escaping them would break them.
        case("load markdown", "md", Write::Text("# {m}\n"), loaded(Reader::Markdown)),
        case("load docx", "docx", Write::Pandoc("docx"), loaded(Reader::Docx)),
        case("markdown: headings", "md", Write::Text("# {m}\n"), |p| rows(docsource::builtin_sql("headings", Reader::Markdown, false, p).unwrap())),
        case("attach duckdb", "duckdb", Write::Database, |p| format!("{}; SELECT v FROM duckeye_src.t", source::attach_sql(p, source::DbKind::DuckDb))),
    ]
}

#[test]
fn a_file_name_is_not_a_glob() {
    let root = std::env::temp_dir().join(format!("duckeye-literal-paths-{}", std::process::id()));
    let mut failures = vec![];
    let mut ran = 0;
    for c in cases() {
        let all = root.join(c.label.replace([' ', ':'], "_"));
        std::fs::create_dir_all(&all).unwrap();
        for (stem, marker) in NAMES { c.write.file(&all.join(format!("{stem}.{}", c.ext)), marker); }
        // A folder named like a glob, beside the folder it would match.
        let (h, h1) = (all.join("dir").join("h[1]"), all.join("dir").join("h1"));
        std::fs::create_dir_all(&h).unwrap();
        std::fs::create_dir_all(&h1).unwrap();
        c.write.file(&h.join(format!("f.{}", c.ext)), "MKBRK");
        c.write.file(&h1.join(format!("f.{}", c.ext)), "MKONE");
        let mut paths: Vec<(String, &str)> = NAMES.iter().map(|(stem, m)| (all.join(format!("{stem}.{}", c.ext)).display().to_string(), *m)).collect();
        paths.push((h.join(format!("f.{}", c.ext)).display().to_string(), "MKBRK"));
        for (p, own) in paths {
            ran += 1;
            let tail = p.strip_prefix(&root.display().to_string()).unwrap_or(&p).to_string();
            match run(&(c.sql)(&p)) {
                Err(e) => failures.push(format!("{} {tail}: error: {}", c.label, e.chars().take(120).collect::<String>())),
                Ok(out) => {
                    let seen: Vec<&str> = NAMES.iter().map(|(_, m)| *m).chain(["MKONE", "MKBRK"]).filter(|m| out.contains(m)).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
                    if seen != vec![own] { failures.push(format!("{} {tail}: wanted {own}, saw {seen:?}", c.label)); }
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(ran, 19 * 5, "every case ran on every path");
    assert!(failures.is_empty(), "{} of {ran} paths opened the wrong file:\n{}", failures.len(), failures.join("\n"));
}
