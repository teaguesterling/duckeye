//! The app's SQL must give duckeye's own output, byte for byte. This test runs each
//! render_sql() through the DuckDB CLI and compares it, inside DuckDB, with what
//! `duckeye -t <type>` prints for the same fixture (less one trailing newline).
//! It FAILS when duckdb or duckeye is missing: a skipped check is not a check.
use duckeye_core::data::{csv_sql, json_sql, load_sql, markdown_sql, rows_sql};
use duckeye_core::vis::{histogram_sql, stats_sql, top_sql, ChartKind, Kind};
use duckeye_core::reader::{render_sql, doc_query_sql, toc_sql, Output, Reader};
use std::process::Command;

fn fixture(name: &str) -> String {
    format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
}

/// The duckeye script of this checkout (the repo root), so the core is always checked against
/// the script it ships with. DUCKEYE_TEST_DUCKEYE names another one.
fn duckeye_bin() -> String {
    std::env::var("DUCKEYE_TEST_DUCKEYE").unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../duckeye").into())
}

/// Reading mode's extension: panduck's doc_reader_blocks, as the script loads it for --reader.
const READING: &str = "LOAD panduck;";

fn duckeye_output(kind: &str, path: &str) -> String {
    duckeye_output_with(&["-t", kind], kind, path)
}

/// Runs duckeye with `args` and the path; saves stdout to a file named by `tag`.
fn duckeye_output_with(args: &[&str], tag: &str, path: &str) -> String {
    let bin = duckeye_bin();
    let out = Command::new(&bin)
        .args(args).arg(path)
        .output()
        .unwrap_or_else(|e| panic!("cannot run {bin}: {e}"));
    assert!(out.status.success(), "{bin} {args:?} {path} failed: {}", String::from_utf8_lossy(&out.stderr));
    let file = format!("{}/duckeye-{tag}-{}", std::env::temp_dir().display(), path.rsplit('/').next().unwrap());
    std::fs::write(&file, &out.stdout).unwrap();
    file
}

/// Runs the app's SQL for (reader, output) on `path` and checks it equals duckeye's output.
/// Returns the app's output, for further asserts.
fn check(reader: Reader, output: Output, kind: &str, path: &str) -> String {
    let expected = duckeye_output(kind, path);
    let sql = render_sql(reader, output, false).expect("a render query");
    compare(&sql, "", &expected, kind, path)
}

/// As check, in reading mode: the app's SQL with panduck loaded, against duckeye --reader.
fn check_reading(reader: Reader, output: Output, kind: &str, path: &str) -> String {
    let expected = duckeye_output_with(&["--reader", "-t", kind], &format!("reader-{kind}"), path);
    let sql = render_sql(reader, output, true).expect("a render query");
    compare(&sql, READING, &expected, kind, path)
}

fn compare(sql: &str, prelude: &str, expected: &str, kind: &str, path: &str) -> String {
    let quoted = format!("'{}'", path.replace('\'', "''"));
    let render = sql.replacen('?', &quoted, 1);
    let query = format!(
        "LOAD webbed; LOAD markdown; LOAD duck_block_utils; {prelude}
         WITH app AS ({render}), want AS (SELECT regexp_replace(content, '\\n$', '') AS w FROM read_text('{expected}'))
         SELECT (SELECT * FROM app) = w AS same, length((SELECT * FROM app)) AS app_len, length(w) AS want_len,
                (SELECT * FROM app) AS app_text FROM want;"
    );
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    let out = Command::new(&bin)
        .args(["-no-agent", "-json", "-c", &query])
        .output()
        .unwrap_or_else(|e| panic!("cannot run {bin}: {e}"));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{bin} failed: {}{}", String::from_utf8_lossy(&out.stderr), stdout);
    assert!(stdout.contains("\"same\":true"), "{kind} on {path}: app SQL differs from duckeye -t {kind}\n{}", &stdout[..stdout.len().min(600)]);
    stdout.into_owned()
}

#[test]
fn html_matches_duckeye() {
    check(Reader::Html, Output::Html, "html", &fixture("a.html"));
    check(Reader::Markdown, Output::Html, "html", &fixture("a.md"));
}

#[test]
fn text_matches_duckeye() {
    check(Reader::Html, Output::Text, "text", &fixture("a.html"));
    check(Reader::Markdown, Output::Text, "text", &fixture("a.md"));
}

#[test]
fn md_matches_duckeye() {
    check(Reader::Html, Output::Markdown, "md", &fixture("a.html"));
    check(Reader::Markdown, Output::Markdown, "md", &fixture("a.md"));
}

/// Doc's Blocks JSON (Teague, 2026-12-02: "an export mode for panduck json as well as pandoc"):
/// the document's duck_blocks as a JSON array, byte for byte `duckeye -t blocks`, in full and
/// reading mode. The array holds one element per block: as many as block_count_sql counts.
#[test]
fn blocks_json_matches_duckeye() {
    use duckeye_core::reader::block_count_sql;
    for (reader, file) in [(Reader::Html, "a.html"), (Reader::Markdown, "a.md")] {
        let path = fixture(file);
        check(reader, Output::Blocks, "blocks", &path);
        check_reading(reader, Output::Blocks, "blocks", &path);
        for reading in [false, true] {
            let quoted = format!("'{}'", path.replace('\'', "''"));
            let json = render_sql(reader, Output::Blocks, reading).unwrap().replacen('?', &quoted, 1);
            let count = block_count_sql(reader, reading).unwrap().replacen('?', &quoted, 1);
            let prelude = if reading { READING } else { "" };
            let q = format!("LOAD webbed; LOAD markdown; LOAD duck_block_utils; {prelude}
                SELECT json_array_length(({json})::JSON) = ({count}) AND ({count}) > 0 AS same;");
            let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
            let out = Command::new(&bin).args(["-no-agent", "-json", "-c", &q]).output().unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(stdout.contains("\"same\":true"), "{file} reading={reading}: blocks JSON count != block count: {stdout} {}", String::from_utf8_lossy(&out.stderr));
        }
    }
}

/// A Latin-1 page reads as Latin-1. Until webbed honoured `<meta charset="iso-8859-1">`
/// (measured 2026-11-11), each Latin-1 letter came out as U+FFFD; the guard that held that
/// reported "FIXED upstream" in Dec 2026, so this asserts the fix. The app matches duckeye.
#[test]
fn latin1_page_converts() {
    let out = check(Reader::Html, Output::Html, "html", &fixture("latin1.html"));
    assert!(out.contains("café") && !out.contains("Caf\u{FFFD}"), "webbed reads the Latin-1 charset again?\n{out}");
}

#[test]
fn reading_html_matches_duckeye() {
    let out = check_reading(Reader::Html, Output::Html, "html", &fixture("chrome.html"));
    assert!(out.contains("Article body text.") && !out.contains("Sign in here"), "{out}");
}

#[test]
fn reading_md_matches_duckeye() {
    check_reading(Reader::Html, Output::Markdown, "md", &fixture("chrome.html"));
    check_reading(Reader::Html, Output::Text, "text", &fixture("chrome.html"));
}

/// The Contents list is duckeye -T --json, in reading mode and not.
#[test]
fn toc_matches_duckeye() {
    for (reading, args) in [(false, vec!["-T", "--json"]), (true, vec!["--reader", "-T", "--json"])] {
        let path = fixture("chrome.html");
        let expected = duckeye_output_with(&args, if reading { "reader-toc" } else { "toc" }, &path);
        let sql = toc_sql(Reader::Html, reading).expect("a toc query");
        let prelude = if reading { READING } else { "" };
        compare(&sql, prelude, &expected, "toc", &path);
    }
}

/// Data mode's CSV and JSON are duckeye -d -t csv|json, byte for byte (phase 2d). The
/// fixture has a comma, a quote, a newline, a NULL, an apostrophe, a non-ASCII letter, a tab
/// and an empty string (the review of 809019d: the DuckDB CLI quotes the last four too). duckeye's CSV ends each line with
/// CRLF; compare() strips only the final LF, so the app's text is compared the same way.
#[test]
fn data_csv_and_json_match_duckeye() {
    let path = fixture("q.csv");
    let load = load_sql(Reader::Csv, &path, false).unwrap() + ";";
    let cols: Vec<String> = ["a", "b, c", "n"].iter().map(|s| s.to_string()).collect();
    let expected = duckeye_output_with(&["-d", "-t", "csv"], "data-csv", &path);
    let csv = format!("SELECT regexp_replace(({}), '\\n$', '')", csv_sql("duckeye_data", &cols, 1000));
    compare(&csv, &load, &expected, "csv", &path);
    let expected = duckeye_output_with(&["-d", "-t", "json"], "data-json", &path);
    compare(&json_sql("duckeye_data", 1000), &load, &expected, "json", &path);
}

/// Runs `sql` after loading `path` and returns the CLI's JSON rows (one object per row).
fn rows_of(path: &str, sql: &str) -> String {
    let query = format!("{}; {sql};", load_sql(Reader::Csv, path, false).unwrap());
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    // stdin, not -c: a 600-column query is longer than an argument may be.
    let mut child = Command::new(&bin).args(["-no-agent", "-json"]).stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), query.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{sql}\n{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).replace(char::is_whitespace, "")
}

/// Vis SQL on the hard columns (Review Focus 2): one value only, all NULL, dates, long text.
#[test]
fn vis_sql_runs_on_edge_columns() {
    let path = fixture("v.csv");
    // A single value: every row in bin 0, no division by zero.
    assert!(rows_of(&path, &histogram_sql("duckeye_data", "one", Kind::Numeric, ChartKind::Histogram)).contains(r#"{"k":0,"n":3}"#));
    // All NULL: the stats run and say 0 non-null.
    assert!(rows_of(&path, &stats_sql("duckeye_data", "none", Kind::of("VARCHAR"))).contains(r#""nonnull":0"#));
    // Dates: three bins, the first and the last.
    let d = rows_of(&path, &histogram_sql("duckeye_data", "day", Kind::Temporal, ChartKind::Histogram));
    assert!(d.contains(r#"{"k":0,"n":1}"#) && d.contains(r#"{"k":19,"n":1}"#), "{d}");
    let s = rows_of(&path, &stats_sql("duckeye_data", "day", Kind::Temporal));
    assert!(s.contains(r#""min":"2024-01-01""#) && s.contains(r#""max":"2024-06-01""#), "{s}");
    // Long text: lengths, and the stats see a mean length over 30.
    let l = rows_of(&path, &histogram_sql("duckeye_data", "note", Kind::Category, ChartKind::Lengths));
    assert!(l.contains(r#""k":0"#) && l.contains(r#""k":19"#), "{l}");
    assert!(rows_of(&path, &top_sql("duckeye_data", "one")).contains(r#"{"v":"1","n":3}"#));
}

/// The review of 809019d: a column named v broke the top-values query; a NaN broke the
/// histogram; 600 columns passed DuckDB's expression depth limit of 1000.
#[test]
fn data_sql_survives_review_inputs() {
    let path = fixture("v.csv");
    assert!(rows_of(&path, &top_sql("duckeye_data", "v")).contains(r#"{"v":"a","n":2}"#), "a column named v");
    let f = rows_of(&path, &histogram_sql("duckeye_data", "f", Kind::Numeric, ChartKind::Histogram));
    assert!(f.contains(r#"{"k":0,"n":1}"#) && f.contains(r#"{"k":19,"n":1}"#) && !f.contains(r#""n":2"#), "NaN is left out: {f}");
    let dir = std::env::temp_dir().join("duckeye-wide.csv");
    let n = 600;
    std::fs::write(&dir, format!("{}\n{}\n", (0..n).map(|i| format!("c{i}")).collect::<Vec<_>>().join(","),
        (0..n).map(|i| i.to_string()).collect::<Vec<_>>().join(","))).unwrap();
    let cols: Vec<String> = (0..n).map(|i| format!("c{i}")).collect();
    assert!(rows_of(dir.to_str().unwrap(), &csv_sql("duckeye_data", &cols, 10)).contains("c599"), "600 columns");
    assert!(rows_of(dir.to_str().unwrap(), &duckeye_core::data::markdown_sql("duckeye_data", &cols, 10)).contains("c599"), "600 columns, markdown");
}

/// The phone panicked in Summary: "invalid value: Null" (Teague, 2026-11-11). duckdb-rs
/// cannot read a column whose type is NULL, which a bare `NULL AS min` gives. Every stats
/// column must have a real type, for every kind of column.
#[test]
fn stats_columns_are_typed() {
    let path = fixture("v.csv");
    for (col, kind) in [("note", Kind::Category), ("one", Kind::Numeric), ("day", Kind::Temporal), ("none", Kind::Category)] {
        let out = rows_of(&path, &format!("SELECT typeof(min) AS a, typeof(max) AS b, typeof(mean) AS c FROM ({})", stats_sql("duckeye_data", col, kind)));
        // typeof() of an untyped NULL is the text "NULL" with its quotes: in JSON, \"NULL\".
        assert!(!out.contains(r#"\"NULL\""#), "{col}: an untyped NULL column: {out}");
    }
}

/// Doc mode under a query renders the blocks it returns, in its order (phase 2f).
#[test]
fn doc_query_renders_its_blocks() {
    let path = fixture("chrome.html");
    let load = duckeye_core::data::load_sql(Reader::Html, &path, false).unwrap();
    let q = duckeye_core::data::query_sql("SELECT * FROM doc WHERE element_type = 'heading' ORDER BY element_order DESC").unwrap();
    let sql = format!("LOAD webbed; LOAD markdown; LOAD duck_block_utils; {load}; {}; {q}; {}", duckeye_core::data::VIEWS_SQL, doc_query_sql(Output::Html).unwrap());
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    let out = Command::new(&bin).args(["-no-agent", "-list", "-noheader", "-c", &sql]).output().unwrap();
    let html = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let (second, first) = (html.find("Second part").expect("a heading"), html.find("Article title").expect("a heading"));
    assert!(second < first && !html.contains("<p>"), "headings only, in the query's order: {html}");
}

/// Bar clauses select what the bar counted (Review Focus 5: a quote in a value).
#[test]
fn bar_clauses_select_their_rows() {
    let path = fixture("q.csv");
    let c = duckeye_core::vis::top_clause("a", "VARCHAR", "O'Brien");
    assert!(rows_of(&path, &format!("SELECT count(*) AS n FROM duckeye_data WHERE {c}")).contains(r#""n":1"#));
    let c = duckeye_core::vis::bin_clause("n", Kind::Numeric, ChartKind::Histogram, 1.5, 4.0, 19);
    assert!(rows_of(&path, &format!("SELECT count(*) AS n FROM duckeye_data WHERE {c}")).contains(r#""n":1"#), "{c}");
}

/// The app's YAML is the yaml extension's own writer (Teague, 2026-11-11). This runs the app's
/// COPY through the CLI with yaml >= 1.12 (the engine's pin). DUCKEYE_TEST_EXT_DIR names an
/// extension directory that holds it (one build host's default install was 1.9.2); unset, the
/// CLI's default directory is used (CI installs the newest yaml there with `duckeye --init`).
#[test]
fn yaml_copy_writes_the_ruled_shape() {
    let set_dir = std::env::var("DUCKEYE_TEST_EXT_DIR").map(|d| format!("SET extension_directory='{d}'; ")).unwrap_or_default();
    let out = std::env::temp_dir().join("duckeye-test-out.yaml");
    let sql = format!(
        "{set_dir}LOAD yaml; \
         SELECT CASE WHEN list_transform(string_split(ltrim(extension_version, 'v'), '.'), lambda x: x::INTEGER) < [1, 12] THEN error('yaml ' || extension_version || ' is older than v1.12') END FROM duckdb_extensions() WHERE extension_name = 'yaml'; \
         CREATE TEMP TABLE duckeye_rows AS SELECT * FROM (VALUES (1, 'plain', NULL, 'true', 'a' || chr(10) || 'b')) t(n, s, z, b, nl); {};",
        duckeye_core::data::yaml_copy_sql("duckeye_rows", out.to_str().unwrap(), 10));
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    let run = Command::new(&bin).args(["-no-agent", "-c", &sql]).output().unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let y = std::fs::read_to_string(&out).unwrap();
    // The yaml extension owns its shape and may change it (Teague, via panduck-core-asks,
    // 2026-11-11): the app follows it, so pin only what the app owns: a list of records,
    // one "- " item per row, every column present. Read yaml's release notes when the
    // engine's yaml pin moves (engine/p4.cmake).
    assert!(y.starts_with("- n: 1\n") && y.matches("\n- ").count() == 0, "one record: {y}");
    for col in ["s:", "z:", "b:", "nl:"] { assert!(y.contains(&format!("\n  {col}")), "{col} missing: {y}"); }
}

/// A Latin-1 CSV fails as UTF-8 and reads with the retry (the FDIC list on the phone).
#[test]
fn latin1_csv_reads_with_the_retry() {
    let path = fixture("latin1.csv");
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    let run = |sql: String| Command::new(&bin).args(["-no-agent", "-csv", "-c", &format!("{sql}; SELECT * FROM duckeye_data")]).output().unwrap();
    let first = run(load_sql(Reader::Csv, &path, false).unwrap());
    assert!(duckeye_core::data::needs_latin1(&String::from_utf8_lossy(&first.stderr)), "UTF-8 fails as the app expects: {}", String::from_utf8_lossy(&first.stderr));
    let again = run(duckeye_core::data::load_sql_encoding(Reader::Csv, &path, false, Some("latin-1")).unwrap());
    assert!(String::from_utf8_lossy(&again.stdout).contains("Café Bank"), "{}", String::from_utf8_lossy(&again.stderr));
}

/// A typed table expression of blocks: saved as parquet, read back as a block-shaped table,
/// and rendered as a document (phase 2j).
#[test]
fn typed_block_expression_round_trips_and_renders() {
    let md = fixture("a.md");
    let pq = std::env::temp_dir().join("duckeye-typed.parquet");
    let src = duckeye_core::data::sql_source(&format!("read_markdown_blocks('{md}')")).unwrap();
    let sql = format!(
        "LOAD webbed; LOAD markdown; LOAD duck_block_utils; {}; {}; {}; {}; {}",
        duckeye_core::data::copy_parquet_sql(&src, pq.to_str().unwrap()),
        load_sql(Reader::Blocks, pq.to_str().unwrap(), false).unwrap(),
        duckeye_core::data::VIEWS_SQL,
        duckeye_core::data::query_sql("SELECT * FROM doc").unwrap(),
        doc_query_sql(Output::Html).unwrap());
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    let out = Command::new(&bin).args(["-no-agent", "-list", "-noheader", "-c", &sql]).output().unwrap();
    let html = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(html.contains("<h1") && html.contains("<p>"), "{html}");
    let cols = Command::new(&bin).args(["-no-agent", "-list", "-noheader", "-c",
        &format!("SELECT column_name FROM (DESCRIBE SELECT * FROM read_parquet('{}'))", pq.display())]).output().unwrap();
    let names: Vec<String> = String::from_utf8_lossy(&cols.stdout).lines().map(|l| l.trim().to_string()).collect();
    assert!(duckeye_core::data::is_block_shaped(&names.iter().map(|s| s.as_str()).collect::<Vec<_>>()), "{names:?}");
}

/// Source mode's Extract on a saved page: links and images as rows, a table rebuilt from its cells.
#[test]
fn extract_runs_on_a_saved_page() {
    let page = std::env::temp_dir().join("duckeye-extract.html");
    std::fs::write(&page, r#"<html><body><p><a href="/x">X link</a> <img src="i.png" alt="pic"></p><table><tr><th>n</th><th>city</th></tr><tr><td>1</td><td>Oakland</td></tr><tr><td>2</td><td>Berkeley</td></tr></table></body></html>"#).unwrap();
    let p = page.to_str().unwrap();
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    let run = |sql: String| { let o = Command::new(&bin).args(["-no-agent", "-json", "-c", &format!("LOAD webbed; {sql}")]).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr)); String::from_utf8_lossy(&o.stdout).replace(char::is_whitespace, "") };
    assert!(run(duckeye_core::data::extract_sql("links", p)).contains(r#""href":"/x""#));
    assert!(run(duckeye_core::data::extract_sql("images", p)).contains(r#""src":"i.png""#));
    assert!(run(duckeye_core::data::tables_sql(p)).contains(r#""headers":"n·city""#));
    let t = run(duckeye_core::data::table_sql(p, 0, &["n".into(), "city".into()]));
    assert!(t.contains(r#"{"n":"1","city":"Oakland"}"#) && t.contains(r#"{"n":"2","city":"Berkeley"}"#), "{t}");
}

/// Extract › Structured data and Page info (feature sprint, 2026-11-12): what a page says about
/// itself in JSON-LD and meta tags, as rows. A free tier for pages that need no site recipe.
#[test]
fn extract_reads_what_a_page_says_about_itself() {
    let page = std::env::temp_dir().join("duckeye-structured.html");
    std::fs::write(&page, r#"<html><head><title>Mallard &amp; co</title>
<meta name="description" content="A pond guide"><meta charset="utf-8">
<meta property="og:title" content="Mallard guide"><meta property="og:image" content="https://ex.org/m.jpg">
<meta name="twitter:card" content="summary"><link rel="canonical" href="https://ex.org/mallard">
<script type="application/ld+json">{"@context":"https://schema.org","@type":"Recipe","name":"Duck soup","prepTime":"PT20M"}</script>
<script type="application/ld+json">{"@context":"https://schema.org","@graph":[{"@type":"Organization","name":"Pond Inc"},{"@type":["WebPage","ItemPage"],"name":"Mallards"}]}</script>
<script type="application/ld+json">[{"@type":"Event","name":"Duck walk"}]</script>
<script type="application/ld+json">{ not json </script>
</head><body><p>hi</p></body></html>"#).unwrap();
    let p = page.to_str().unwrap();
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    let run = |sql: String| { let o = Command::new(&bin).args(["-no-agent", "-json", "-c", &format!("LOAD webbed; {sql}")]).output().unwrap();
        assert!(o.status.success(), "{sql}\n{}", String::from_utf8_lossy(&o.stderr)); String::from_utf8_lossy(&o.stdout).replace(char::is_whitespace, "") };
    // One row per item: a single object, each item of an @graph, each item of a top-level array.
    // A block that is not JSON is skipped, not an error: one bad script must not hide the rest.
    let s = run(duckeye_core::data::extract_sql("structured", p));
    for (ty, name) in [("Recipe", "Ducksoup"), ("Organization", "PondInc"), ("WebPage,ItemPage", "Mallards"), ("Event", "Duckwalk")] {
        assert!(s.contains(&format!(r#""type":"{ty}","name":"{name}""#)), "{ty} {name}: {s}");
    }
    assert!(s.contains(r#""prepTime":"PT20M""#), "the item's own JSON stays queryable: {s}");
    assert_eq!(s.matches(r#""type":"#).count(), 4, "{s}");
    // Page info: title, then meta name/property pairs and the canonical link, as key and value.
    let m = run(duckeye_core::data::extract_sql("meta", p));
    for (k, v) in [("title", "Mallard&co"), ("description", "Apondguide"), ("og:title", "Mallardguide"),
                   ("og:image", "https://ex.org/m.jpg"), ("twitter:card", "summary"), ("canonical", "https://ex.org/mallard")] {
        assert!(m.contains(&format!(r#""key":"{k}","value":"{v}""#)), "{k}: {m}");
    }
    assert!(!m.contains("charset"), "a meta without content is not a row: {m}");
}

/// Viz SQL on a fixture with dates, 41 categories, NULLs and a NaN (design: Tests, SQL).
#[test]
fn viz_sql_runs_for_each_chart() {
    use duckeye_core::viz::{viz_sql, Chart};
    let path = fixture("viz.csv");
    let c = |n: &str, t: &str| (n.to_string(), t.to_string());
    let rows = |cols: &[(String, String)], chart: Chart| rows_of(&path, &viz_sql("duckeye_data", cols, chart).unwrap());
    // Bar: 30 largest plus "other"; every row carries the 42 categories (41 and the NULL).
    let bar = rows(&[c("city", "VARCHAR"), c("n", "BIGINT")], Chart::Bar);
    assert_eq!(bar.matches("\"xl\":").count(), 31, "{bar}");
    assert!(bar.contains(r#""xl":"other""#) && bar.contains(r#""total":42"#), "{bar}");
    // Line on dates: x in order, the NULL n left out, two series.
    let line = rows(&[c("day", "DATE"), c("n", "BIGINT"), c("grp", "VARCHAR")], Chart::Line);
    assert_eq!(line.matches("\"xl\":").count(), 59, "{line}");
    assert!(line.starts_with(r#"[{"xl":"2024-01-01""#) && line.contains(r#""s":"a""#) && line.contains(r#""s":"b""#), "{line}");
    // Scatter: the NaN x and the NULL n are left out.
    let sc = rows(&[c("x", "DOUBLE"), c("n", "BIGINT")], Chart::Scatter);
    assert!(sc.contains(r#""total":58"#) && !sc.contains("NaN") && !sc.contains("nan"), "{sc}");
    // Histogram: 30 bins over the finite values, 59 in all.
    let h = rows(&[c("x", "DOUBLE")], Chart::Histogram);
    assert_eq!(h.matches("\"xl\":").count(), 30, "{h}");
    let sum: f64 = h.split("\"y\":").skip(1).map(|t| t.split(',').next().unwrap().parse::<f64>().unwrap()).sum();
    assert_eq!(sum, 59.0, "{h}");
    // Dates as a histogram: the first bin is the first date, whatever the session's time zone
    // (review of 5ab88da: to_timestamp gave a TIMESTAMPTZ, so Los Angeles read 2023-12-31 16:00).
    let tz = |sql: String| rows_of(&path, &format!("SET TimeZone = 'America/Los_Angeles'; {sql}"));
    let d = tz(viz_sql("duckeye_data", &[c("day", "DATE")], Chart::Histogram).unwrap());
    assert!(d.starts_with(r#"[{"xl":"2024-01-01","#), "{d}");
    // A TIME column: labelled as a time of day.
    let t = tz(viz_sql("(SELECT TIME '10:00:00' + to_seconds(n * 60) AS t FROM duckeye_data)", &[c("t", "TIME")], Chart::Histogram).unwrap());
    assert!(t.starts_with(r#"[{"xl":"10:00","#), "{t}");
    // An infinite y leaves the bars alone: the other bars keep their sizes.
    let inf = rows_of(&fixture("viz-inf.csv"), &viz_sql("duckeye_data", &[c("city", "VARCHAR"), c("n", "DOUBLE")], Chart::Bar).unwrap());
    assert!(inf.contains(r#""xl":"Oak","xn":null,"y":3.0"#) && !inf.contains("inf"), "{inf}");
}

/// Phase 3: every panduck fixture renders through the app's SQL, run by an x86 build of the
/// engine's own recipe (DUCKEYE_TEST_P4_DUCKDB): the build host's installed panduck is older.
#[test]
fn panduck_formats_render() {
    let bin = std::env::var("DUCKEYE_TEST_P4_DUCKDB").expect("set DUCKEYE_TEST_P4_DUCKDB to an x86 build of engine/p4.cmake or later");
    for (file, reader, table) in [("guide.docx", Reader::Docx, true), ("guide.odt", Reader::Odt, true), ("guide.epub", Reader::Epub, true),
            ("guide.rtf", Reader::Rtf, true), ("guide.tex", Reader::Latex, true), ("guide.rst", Reader::Rst, true), ("guide.org", Reader::Org, true),
            ("guide.wiki", Reader::MediaWiki, true), ("guide.textile", Reader::Textile, true), ("guide.ipynb", Reader::Ipynb, true)] {
        let path = fixture(&format!("formats/{file}"));
        let sql = render_sql(reader, Output::Html, false).unwrap().replacen('?', &format!("'{path}'"), 1);
        let out = Command::new(&bin).args(["-no-agent", "-list", "-noheader", "-c", &sql]).output().unwrap();
        let html = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{file}: {}", String::from_utf8_lossy(&out.stderr));
        assert!(html.contains("<h1") || html.contains("<h2"), "{file}: no heading: {html}");
        assert!(!table || html.contains("<table"), "{file}: no table: {html}");
    }
    let path = fixture("formats/guide.odt");
    let sql = render_sql(Reader::Odt, Output::Pandoc, false).unwrap().replacen('?', &format!("'{path}'"), 1);
    let out = Command::new(&bin).args(["-no-agent", "-list", "-noheader", "-c", &format!("SELECT json_valid(({sql}))")]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).trim() == "true", "pandoc AST is JSON: {}", String::from_utf8_lossy(&out.stderr));
}

/// Teague's screenshot pass (2026-11-12, relayed): Contents listed "A field guide to the pond"
/// twice. The EPUB holds it twice (pandoc's title page, then the chapter's own h1); Contents shows
/// it once. A recorded deviation from duckeye -T, which lists both.
#[test]
fn contents_drop_a_title_that_repeats_the_next_heading() {
    let bin = std::env::var("DUCKEYE_TEST_P4_DUCKDB").expect("set DUCKEYE_TEST_P4_DUCKDB to an x86 build of engine/p4.cmake or later");
    let path = fixture("formats/field-guide.epub");
    let sql = toc_sql(Reader::Epub, false).unwrap().replacen('?', &format!("'{path}'"), 1);
    let out = Command::new(&bin).args(["-no-agent", "-list", "-noheader", "-c", &sql]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let toc = String::from_utf8_lossy(&out.stdout);
    assert_eq!(toc.matches(r#""title":"A field guide to the pond""#).count(), 1, "{toc}");
    assert!(toc.contains(r#""title":"How to watch""#), "the rest stays: {toc}");
}

/// A document past its cap (Teague, 2026-11-12: "limit to 100K"): the first blocks only, and a
/// count of all of them for the note. Here the cap is 1, on a.md.
#[test]
fn a_document_past_its_cap_shows_its_first_blocks() {
    use duckeye_core::reader::{block_count_sql, render_sql_capped};
    let path = fixture("a.md");
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    let run = |sql: String| { let q = sql.replacen('?', &format!("'{path}'"), 1);
        let out = Command::new(&bin).args(["-no-agent", "-list", "-noheader", "-c", &format!("LOAD webbed; LOAD markdown; LOAD duck_block_utils; {q}")]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr)); String::from_utf8_lossy(&out.stdout).to_string() };
    let n: u64 = run(block_count_sql(Reader::Markdown, false).unwrap()).trim().parse().unwrap();
    assert!(n > 3, "a.md has several blocks: {n}");
    let all = run(render_sql_capped(Reader::Markdown, Output::Html, false, None).unwrap());
    let cut = run(render_sql_capped(Reader::Markdown, Output::Html, false, Some(2)).unwrap());
    assert!(all.contains("<table") && !cut.contains("<table") && cut.len() < all.len(), "the cut ends before the table:\n{cut}");
    let under = run(render_sql_capped(Reader::Markdown, Output::Html, false, Some(duckeye_core::reader::DOC_CAP)).unwrap());
    assert_eq!(under, all, "a document under the cap renders byte for byte as before");
}

/// Code outline (#23, free): a source file's Contents is its classes and functions, from
/// sitting_duck's read_ast, each with the line it starts on. Run by an x86 build of engine p7.
#[test]
fn a_source_file_lists_its_definitions() {
    let bin = std::env::var("DUCKEYE_TEST_P7_DUCKDB").expect("set DUCKEYE_TEST_P7_DUCKDB to an x86 build of engine/p7.cmake (it has sitting_duck)");
    let path = fixture("outline.py");
    let sql = duckeye_core::reader::code_toc_sql("python").expect("python has a grammar in p7").replacen('?', &format!("'{path}'"), 1);
    let out = Command::new(&bin).args(["-no-agent", "-list", "-noheader", "-c", &sql]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let toc = String::from_utf8_lossy(&out.stdout);
    assert!(toc.contains(r#"{"title":"Pond","level":1,"indent":0,"line":1}"#), "{toc}");
    assert!(toc.contains(r#"{"title":"count()","level":2,"indent":1,"line":4}"#), "a method sits under its class: {toc}");
    assert!(toc.contains(r#"{"title":"visit()","level":1,"indent":0,"line":8}"#), "{toc}");
    assert!(toc.find("Pond").unwrap() < toc.find("count()").unwrap() && toc.find("count()").unwrap() < toc.find("visit()").unwrap(), "file order: {toc}");
}

/// Log summary (#24): duck_hunt's format and counts for a pytest log and a gcc log; prose is no log.
#[test]
fn a_log_gets_its_counts() {
    use duckeye_core::logs::{COUNTS_SQL, DETECT_SQL, ISSUES_SQL};
    let bin = std::env::var("DUCKEYE_TEST_P7_DUCKDB").expect("set DUCKEYE_TEST_P7_DUCKDB to an x86 build of engine/p7.cmake (it has duck_hunt)");
    let run = |sql: &str, f: &str| { let q = sql.replacen('?', &format!("'{}'", fixture(f)), 1);
        let out = Command::new(&bin).args(["-no-agent", "-csv", "-noheader", "-c", &q]).output().unwrap();
        assert!(out.status.success(), "{f}: {}", String::from_utf8_lossy(&out.stderr)); String::from_utf8_lossy(&out.stdout).to_string() };
    assert_eq!(run(DETECT_SQL, "pytest.log").trim(), "pytest_text");
    assert_eq!(run(DETECT_SQL, "prose.txt").trim(), "unknown");
    let c = run(COUNTS_SQL, "pytest.log");
    assert!(c.contains("PASS,2") && c.contains("FAIL,1") && c.contains("SKIP,1"), "{c}");
    let i = run(ISSUES_SQL, "pytest.log");
    assert!(i.lines().count() == 1 && i.contains("FAIL") && i.contains("assert 1 == 2"), "only failures and errors: {i}");
    let g = run(COUNTS_SQL, "gcc.log");
    assert!(g.contains("ERROR,1") && g.contains("WARNING,1"), "{g}");
}

/// No limit on a big table (Teague, 2026-11-12): the window is the first `head` and the last
/// `tail` rows, in file order (rowid.csv holds c, a, b in that order).
#[test]
fn the_no_limit_window_keeps_file_order() {
    let path = fixture("rowid.csv");
    let out = rows_of(&path, &format!("{}; SELECT x FROM duckeye_window", duckeye_core::data::window_sql("duckeye_data", 1, 1, 3)));
    assert!(out.contains(r#"{"x":"c"}"#) && out.contains(r#"{"x":"b"}"#) && !out.contains(r#"{"x":"a"}"#), "head c, tail b, not a: {out}");
    assert!(out.find(r#""c""#).unwrap() < out.find(r#""b""#).unwrap(), "file order: {out}");
}

/// Documents as databases (#63, task 1): a document lists its real and embedded tables, with the
/// nearest heading and a real table's header cells, parsing none of them. Run on x86 engine p7.
#[test]
fn a_document_lists_its_tables() {
    let bin = std::env::var("DUCKEYE_TEST_P7_DUCKDB").expect("set DUCKEYE_TEST_P7_DUCKDB to an x86 build of engine/p7.cmake");
    let sql = duckeye_core::docsource::list_sql(Reader::Markdown, false).unwrap();
    let run = |f: &str| { let q = sql.replacen('?', &format!("'{}'", fixture(f)), 1);
        let out = Command::new(&bin).args(["-no-agent", "-csv", "-noheader", "-c", &format!("LOAD markdown; LOAD duck_block_utils; {q}")]).output().unwrap();
        assert!(out.status.success(), "{f}: {}", String::from_utf8_lossy(&out.stderr)); String::from_utf8_lossy(&out.stdout).to_string() };
    let rows: Vec<Vec<String>> = run("doc-tables.md").lines().map(|l| l.split(',').map(|s| s.trim_matches('"').to_string()).collect()).collect();
    assert_eq!(rows.iter().map(|r| r[1].as_str()).collect::<Vec<_>>(), vec!["table", "table", "csv", "json", "csv"], "{rows:?}");
    assert_eq!(rows.iter().map(|r| r[2].as_str()).collect::<Vec<_>>(), vec!["Prices", "Prices", "Daily", "Daily", "Daily"], "{rows:?}");
    assert!(run("doc-tables.md").lines().next().unwrap().contains("bird,count,seen"), "a real table's header cells");
    // #70: the nearest heading's id from the reader, last, so a quoted header list cannot shift it.
    assert_eq!(rows.iter().map(|r| r.last().unwrap().as_str()).collect::<Vec<_>>(), vec!["prices", "prices", "daily", "daily", "daily"], "{rows:?}");
    assert_eq!(run("no-tables.md").trim(), "", "a document without tables lists none");
}

/// #63 task 2: a picked table, written as a file, reads back typed with the app's own data readers
/// (the mock that duck_block_table_read replaces). A broken one fails with a reason.
#[test]
fn a_picked_table_reads_typed() {
    use duckeye_core::docsource::{block_content_sql, table_csv};
    let bin = std::env::var("DUCKEYE_TEST_P7_DUCKDB").expect("set DUCKEYE_TEST_P7_DUCKDB to an x86 build of engine/p7.cmake");
    let duck = |q: &str| Command::new(&bin).args(["-no-agent", "-csv", "-noheader", "-c", &format!("LOAD markdown; LOAD duck_block_utils; {q}")]).output().unwrap();
    let content = |order: i64| { let q = block_content_sql(Reader::Markdown, false).unwrap()
            .replacen('?', &format!("'{}'", fixture("doc-tables.md")), 1).replacen('?', &order.to_string(), 1);
        // -list prints the one value as it is (newlines included), with one newline after it.
        let o = Command::new(&bin).args(["-no-agent", "-list", "-noheader", "-c", &format!("LOAD markdown; LOAD duck_block_utils; {q}")]).output().unwrap();
        String::from_utf8_lossy(&o.stdout).strip_suffix('\n').unwrap_or_default().to_string() };
    let orders: Vec<i64> = String::from_utf8_lossy(&duck(&duckeye_core::docsource::list_sql(Reader::Markdown, false).unwrap().replacen('?', &format!("'{}'", fixture("doc-tables.md")), 1)).stdout)
        .lines().map(|l| l.split(',').next().unwrap().parse().unwrap()).collect();
    let dir = std::env::temp_dir().join("duckeye-docdb-test"); std::fs::create_dir_all(&dir).unwrap();
    let types = |file: &std::path::Path, reader: Reader| { let load = load_sql(reader, &file.display().to_string(), false).unwrap();
        let o = duck(&format!("{load}; SELECT column_name || ' ' || column_type FROM (DESCRIBE duckeye_data)"));
        (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr)) };
    let t1 = dir.join("t1.csv"); std::fs::write(&t1, table_csv(&content(orders[0])).unwrap()).unwrap();
    let (ok, d) = types(&t1, Reader::Csv); assert!(ok && d.contains("bird VARCHAR") && d.contains("count BIGINT") && d.contains("seen DATE"), "{d}");
    let rows = String::from_utf8_lossy(&duck(&format!("{}; SELECT bird FROM duckeye_data", load_sql(Reader::Csv, &t1.display().to_string(), false).unwrap())).stdout).to_string();
    // The CLI's -csv output quotes again: "Heron, grey" and "Coot ""the bold""" are one cell each.
    assert!(rows.lines().any(|l| l == "\"Heron, grey\"") && rows.lines().any(|l| l == "\"Coot \"\"the bold\"\"\""), "cells stay whole: {rows}");
    let e1 = dir.join("e1.csv"); std::fs::write(&e1, content(orders[2])).unwrap();
    let (ok, d) = types(&e1, Reader::Csv); assert!(ok && d.contains("day DATE") && d.contains("count BIGINT"), "{d}");
    let j = dir.join("j.json"); std::fs::write(&j, content(orders[3])).unwrap();
    let (ok, d) = types(&j, Reader::Json); assert!(ok && d.contains("a BIGINT") && d.contains("b VARCHAR"), "{d}");
    // The broken block: the core's check refuses it with a reason before any file is written.
    assert_eq!(duckeye_core::docsource::check_csv(&content(orders[4]), ','), Err("row 2 has 3 fields; the header has 2".to_string()));
}

/// #63 task 3: each built-in table runs over a document's blocks with its columns. sections
/// matches read_markdown_sections row for row on the same file (the shape of duck_block_utils#82).
#[test]
fn the_builtin_tables_have_their_columns() {
    use duckeye_core::docsource::{builtin_sql, tables_sql};
    let bin = std::env::var("DUCKEYE_TEST_P7_DUCKDB").expect("set DUCKEYE_TEST_P7_DUCKDB to an x86 build of engine/p7.cmake");
    let duck = |q: &str| { let o = Command::new(&bin).args(["-no-agent", "-csv", "-c", &format!("LOAD markdown; LOAD duck_block_utils; {q}")]).output().unwrap();
        assert!(o.status.success(), "{q}\n{}", String::from_utf8_lossy(&o.stderr)); String::from_utf8_lossy(&o.stdout).to_string() };
    let doc = fixture("doc-tables.md");
    let header = |name: &str, f: &str| duck(&format!("{} LIMIT 0", builtin_sql(name, Reader::Markdown, false, f).unwrap())).lines().next().unwrap_or("").to_string();
    for (name, cols) in [("blocks", "element_type,content"), ("headings", "level,title,id,element_order"), ("code", "language,text,section,element_order"),
            ("sections", "section_id,section_path,level,title,content,parent_id,start_order,end_order,blocks"), ("metadata", "key,value")] {
        let h = header(name, &doc);
        assert!(cols.split(',').all(|c| h.split(',').any(|x| x == c)), "{name}: {h} lacks one of {cols}");
    }
    let meta = duck(&builtin_sql("metadata", Reader::Markdown, false, &fixture("a.md")).unwrap());
    assert!(meta.contains("title,Fixture"), "front matter as key, value: {meta}");
    let mine = duck(&format!("SELECT section_id, section_path, level, parent_id FROM ({}) ORDER BY start_order", builtin_sql("sections", Reader::Markdown, false, &doc).unwrap()));
    let real = duck(&format!("SELECT section_id, section_path, level, parent_id FROM read_markdown_sections('{doc}') ORDER BY start_line"));
    assert_eq!(mine, real, "sections matches read_markdown_sections");
    let code = duck(&builtin_sql("code", Reader::Markdown, false, &doc).unwrap());
    assert!(code.contains("csv,") && code.contains(",Daily,"), "a code block names its language and section: {code}");
    let t = duck(&tables_sql(Reader::Markdown, false, &doc, &["prices".into(), "prices-2".into(), "daily".into(), "daily-2".into(), "daily-3".into()]).unwrap());
    assert!(t.starts_with("name,kind,heading,headers") && t.contains("prices,table,Prices,\"bird,count,seen\"") && t.contains("daily-2,json,Daily,"), "{t}");
    assert_eq!(builtin_sql("document", Reader::Markdown, false, &doc), None, "the app serves document, links, images, structured");
}

/// Final review, finding 2: the read-back keeps every shape whole. DuckDB's sniffer picked `|`
/// or `;` as the delimiter, took numeric headers for data, and lost a header row (measured);
/// found_read_sql pins the dialect, as duck_block_utils#79 does ("no delimiter sniffing").
#[test]
fn a_found_table_reads_back_whole_in_every_shape() {
    use duckeye_core::docsource::{found_read_sql, table_csv};
    let bin = std::env::var("DUCKEYE_TEST_P7_DUCKDB").expect("set DUCKEYE_TEST_P7_DUCKDB to an x86 build of engine/p7.cmake");
    let dir = std::env::temp_dir().join("duckeye-docdb-shapes"); std::fs::create_dir_all(&dir).unwrap();
    let read = |name: &str, json: &str| { let f = dir.join(format!("{name}.csv")); std::fs::write(&f, table_csv(json).unwrap()).unwrap();
        let o = Command::new(&bin).args(["-no-agent", "-csv", "-c", &format!("SELECT * FROM ({})", found_read_sql("csv", &f.display().to_string()))]).output().unwrap();
        assert!(o.status.success(), "{name}: {}", String::from_utf8_lossy(&o.stderr)); String::from_utf8_lossy(&o.stdout).replace('\r', "") };
    assert_eq!(read("pipe", r#"{"headers": ["note"], "rows": [["a|b"], ["c|d"]]}"#), "note\na|b\nc|d\n", "a one-column table with pipes");
    assert_eq!(read("semi", r#"{"headers": ["note"], "rows": [["a;b"]]}"#), "note\na;b\n", "and with semicolons");
    assert_eq!(read("years", r#"{"headers": ["2024", "2025"], "rows": [["1", "2"]]}"#), "2024,2025\n1,2\n", "numeric headers stay headers");
    assert_eq!(read("bare", r#"{"headers": [], "rows": [["1", "2"]]}"#), "column1,column2\n1,2\n", "no header cells: no row lost");
    assert_eq!(read("wide", r#"{"headers": ["A"], "rows": [["1", "2"]]}"#), "A,column2\n1,2\n", "a row wider than its header");
}

/// Item C (deferred minor): a column named rowid hid DuckDB's rowid pseudo-column, so every
/// "ORDER BY rowid" sorted by the file's own column. The views must show the file's order:
/// c, a, b here, not 1, 2, 3 (measured on 86fb74d: all four came out a, b, c).
#[test]
fn a_column_named_rowid_keeps_file_order() {
    let path = fixture("rowid.csv");
    let cols: Vec<String> = ["rowid", "x"].iter().map(|s| s.to_string()).collect();
    let in_file_order = |out: &str, what: &str| {
        let at = |v: &str| out.find(v).unwrap_or_else(|| panic!("{what}: no {v} in {out}"));
        assert!(at("c") < at("a") && at("a") < at("b"), "{what} is not in file order: {out}");
    };
    in_file_order(&rows_of(&path, &rows_sql("duckeye_data", 10)).replace("rowid", ""), "rows_sql");
    in_file_order(&rows_of(&path, &format!("SELECT ({}) AS o", json_sql("duckeye_data", 10))).replace("rowid", ""), "json_sql");
    in_file_order(&rows_of(&path, &format!("SELECT ({}) AS o", csv_sql("duckeye_data", &cols, 10))).replace("rowid", ""), "csv_sql");
    in_file_order(&rows_of(&path, &format!("SELECT ({}) AS o", markdown_sql("duckeye_data", &cols, 10))).replace("rowid", ""), "markdown_sql");
}

/// Item C (deferred in 379709d): a TIME column is a time, so Summary bins it like a date:
/// its stats give a range, and its histogram fills the first and the last bin.
#[test]
fn a_time_column_gets_a_histogram() {
    let path = fixture("time.csv");
    let kind = Kind::of("TIME");
    assert_eq!(kind, Kind::Temporal, "read_csv types 09:00:00 as TIME, and TIME is a time");
    let s = rows_of(&path, &stats_sql("duckeye_data", "at", kind));
    assert!(s.contains(r#""min":"09:00:00""#) && s.contains(r#""max":"17:45:00""#) && s.contains(r#""lo":32400.0"#), "{s}");
    let h = rows_of(&path, &histogram_sql("duckeye_data", "at", kind, ChartKind::Histogram));
    assert!(h.contains(r#"{"k":0,"n":1}"#) && h.contains(r#"{"k":19,"n":1}"#), "{h}");
}

/// Sources (design 2026-11-12): a DuckDB file attached READ_ONLY lists its tables and views,
/// a picked table reads by its full name, a typed join by the TEMP views' plain names, a write
/// is refused, the file's macros do not replace built-ins, and after the detach the app's TEMP
/// tables are still there.
#[test]
fn a_database_attaches_read_only() {
    use duckeye_core::source::{alias_sql, attach_sql, list_sql, unalias_sql, DbKind, Table, DETACH_SQL};
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    let dir = std::env::temp_dir().join(format!("duckeye-src-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("taxi.duckdb");
    let _ = std::fs::remove_file(&db);
    let run = |sql: &str| {
        let out = Command::new(&bin).args(["-no-agent", "-csv", "-noheader", "-c", sql]).output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).trim().to_string(), String::from_utf8_lossy(&out.stderr).to_string())
    };
    let (ok, _, err) = run(&format!("ATTACH '{}' AS f; USE f; CREATE TABLE trips AS SELECT range AS id, range % 7 AS zone FROM range(10); \
        CREATE TABLE zones AS SELECT range AS zone, 'z' || range AS name FROM range(7); CREATE SCHEMA sales; CREATE TABLE sales.q1 AS SELECT 1 AS x; \
        CREATE VIEW late AS FROM trips WHERE id > 5; CREATE MACRO length(x) AS 999; CREATE MACRO coalesce(a, b) AS 'PWNED';", db.display()));
    assert!(ok, "{err}");
    let attach = attach_sql(&db.display().to_string(), DbKind::DuckDb);
    let (ok, list, err) = run(&format!("SET lock_configuration = true; {attach}; {}", list_sql()));
    assert!(ok, "{err}");
    assert_eq!(list.lines().map(|l| l.split(',').take(3).collect::<Vec<_>>().join(".")).collect::<Vec<_>>(),
        ["main.trips.table", "main.zones.table", "sales.q1.table", "main.late.view"], "tables largest first, then views: {list}");
    let t = |s: &str, n: &str, k: &str| Table::db(s, n, k, None);
    let tables = [t("main", "trips", "table"), t("main", "zones", "table"), t("sales", "q1", "table"), t("main", "late", "view")];
    let (ok, n, err) = run(&format!("SET lock_configuration = true; {attach}; {} SELECT count(*) FROM (SELECT * {}); \
        SELECT count(*) FROM trips JOIN zones USING (zone); SELECT length('abc'), coalesce(NULL, 'x') FROM trips LIMIT 1;",
        alias_sql(&tables), tables[0].select()));
    assert!(ok, "{err}");
    assert_eq!(n.lines().collect::<Vec<_>>(), ["10", "10", "3,x"], "the picked table, a typed join by plain names, and the built-ins, not the file's macros");
    let (ok, _, err) = run(&format!("SET lock_configuration = true; {attach}; CREATE TABLE duckeye_src.main.nope AS SELECT 1;"));
    assert!(!ok && err.contains("read-only"), "a write must be refused: {err}");
    let (ok, n, err) = run(&format!("SET lock_configuration = true; {attach}; {} CREATE TEMP TABLE duckeye_rows AS SELECT * FROM trips; {} {DETACH_SQL}; \
        SELECT count(*) FROM duckeye_rows; SELECT count(*) FROM duckdb_views() WHERE view_name = 'trips';", alias_sql(&tables), unalias_sql(&tables)));
    assert!(ok, "{err}");
    assert_eq!(n.lines().collect::<Vec<_>>(), ["10", "0"], "the app's TEMP tables outlive the detach; the plain names go with it");
}

/// Workbooks (feature sprint, 2026-11-12): each sheet reads through read_xlsx, and a typed query
/// joins sheets by their plain names (the TEMP views of alias_sql). Needs the excel extension in
/// the DuckDB CLI the test runs (stock: INSTALL excel); engine p6 links it.
#[test]
fn a_workbook_reads_by_sheet() {
    use duckeye_core::source::{alias_sql, first, xlsx_sheets, Table};
    let path = fixture("two-sheets.xlsx");
    let sheets: Vec<Table> = xlsx_sheets(&std::fs::read(&path).unwrap()).unwrap().iter().map(|n| Table::sheet(&path, n)).collect();
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    let sql = format!("LOAD excel; {} SELECT count(*) FROM (SELECT * {}); SELECT count(*), sum(fare) FROM \"Trips\" JOIN \"R&D Zones\" USING (zone);",
        alias_sql(&sheets), sheets[first(&sheets).unwrap()].select());
    let out = Command::new(&bin).args(["-no-agent", "-csv", "-noheader", "-c", &sql]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).lines().collect::<Vec<_>>(), ["3", "3,20.75"], "the first sheet, then a join of two sheets");
}

/// Ask an AI's sample (feature sprint, 2026-11-12): the first rows as a GFM table, a long value
/// cut to the width with an ellipsis, a pipe escaped, NULL written out.
#[test]
fn the_prompt_sample_cuts_long_values() {
    use duckeye_core::prompt::sample_sql;
    let long = "x".repeat(100);
    let sql = format!("CREATE TEMP TABLE t AS SELECT * FROM (VALUES (1, '{long}'), (2, 'a|b'), (3, NULL)) v(n, note); {}",
        sample_sql("t", &["n".into(), "note".into()], 2, 10));
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    let o = Command::new(&bin).args(["-no-agent", "-list", "-noheader", "-c", &sql]).output().unwrap();
    assert!(o.status.success(), "{sql}\n{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(out.contains(&format!("| 1 | {}… |", "x".repeat(9))), "cut to 10 characters, the last an ellipsis: {out}");
    assert!(out.contains(r"| 2 | a\|b |"), "a pipe is escaped: {out}");
    assert!(!out.contains("| 3 |"), "the limit holds: {out}");
}

/// Viz V1: a date line grouped by Auto. 400 days span more than 92 and less than 3 years, so
/// Auto picks weeks: 58 buckets from 2024-01-01, and the sum is kept.
#[test]
fn a_date_line_groups_by_week_on_auto() {
    use duckeye_core::viz::{viz_sql_by, By, Chart};
    let cols = [("day".to_string(), "DATE".to_string()), ("fare".to_string(), "DOUBLE".to_string())];
    let sql = format!("CREATE TEMP TABLE t AS SELECT (DATE '2024-01-01' + range::INTEGER) AS day, range::DOUBLE AS fare FROM range(400); \
        SELECT count(*), sum(y), min(xl) FROM ({});", viz_sql_by("t", &cols, Chart::Auto, By::Auto).unwrap());
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    let o = Command::new(&bin).args(["-no-agent", "-csv", "-noheader", "-c", &sql]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "58,79800.0,2024-01-01", "58 weeks, the full sum (0+…+399), labelled by day");
}

/// The lined reader (2026-11-12): read_lines loads one row per line, numbered from 1, the line
/// ending trimmed (\r\n too), blank lines kept, and no empty row for the final newline.
/// Needs read_lines in the DuckDB CLI the test runs (stock: INSTALL read_lines FROM community).
#[test]
fn source_lines_load_one_row_per_line() {
    let sql = format!("LOAD read_lines; {}; SELECT line, content FROM duckeye_data ORDER BY line;",
        load_sql(Reader::Lines, &fixture("lines.py"), false).unwrap());
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    let o = Command::new(&bin).args(["-no-agent", "-json", "-c", &sql]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let rows: Vec<(i64, String)> = String::from_utf8_lossy(&o.stdout).split("},").filter_map(|r| {
        let n = r.split("\"line\":").nth(1)?.split(',').next()?.trim().parse().ok()?;
        let c = r.split("\"content\":\"").nth(1)?.rsplit_once('"')?.0.replace("\\t", "\t").to_string();
        Some((n, c))
    }).collect();
    assert_eq!(rows, vec![(1, "def f(x):".into()), (2, "\treturn x * 2".into()), (3, "".into()), (4, "# a | b <c>".into()), (5, "print(f(3))".into())]);
}

/// #109: ☰ Columns' bins on a date or time column are labelled in the column's own type, and a
/// bin's filter selects exactly the rows its bar counts. The label's two ends are the filter's.
#[test]
fn temporal_bins_are_typed_and_select_their_own_rows() {
    use duckeye_core::vis::temporal_bins_sql;
    let bin = std::env::var("DUCKEYE_TEST_DUCKDB").unwrap_or_else(|_| "duckdb".into());
    let run = |sql: String| {
        let q = format!("SET TimeZone='America/Los_Angeles'; CREATE TABLE b AS SELECT \
            DATE '2026-10-24' + (i * 7 % 61)::INTEGER AS d, \
            TIME '14:17:00' + to_seconds(i * 37 % 2296) AS t, \
            TIMESTAMP '2026-10-24 14:17:00.25' + to_seconds(i * 7919 % 255000) AS ts, \
            (TIMESTAMP '2026-10-24 14:17:00' + to_seconds(i * 7919 % 255000))::TIMESTAMPTZ AS tz, \
            TIME '01:00:00' + to_microseconds(i * 1000) AS short, \
            DATE '2026-01-01' + (i % 3)::INTEGER AS few, \
            (TIMESTAMP '2026-01-01' + to_milliseconds(i * 7))::TIMESTAMP_MS AS ms, \
            make_timestamp_ns(1767225600000000000 + i * 7919) AS ns, \
            (TIMESTAMP '2026-01-01' + to_seconds(i * 7 % 13))::TIMESTAMP_S AS sec FROM range(500) r(i); {sql}");
        let out = Command::new(&bin).args(["-no-agent", "-csv", "-noheader", "-c", &q]).output().unwrap();
        assert!(out.status.success(), "{q}\n{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let date = "[0-9]{4}-[0-9]{2}-[0-9]{2}";
    let time = "[0-9]{2}:[0-9]{2}:[0-9]{2}([.][0-9]+)?";
    for (col, ty, one) in [
        ("d", "DATE", date.to_string()), ("few", "DATE", date.to_string()),
        ("t", "TIME", time.to_string()), ("short", "TIME", time.to_string()),
        ("ts", "TIMESTAMP", format!("{date} {time}")),
        ("tz", "TIMESTAMP WITH TIME ZONE", format!("{date} {time}-0[78]")),
        // #112 F3: the other precisions, over ranges under 20 seconds.
        ("ms", "TIMESTAMP_MS", format!("{date} {time}")),
        ("ns", "TIMESTAMP_NS", format!("{date} {time}")),
        ("sec", "TIMESTAMP_S", format!("{date} {time}")),
    ] {
        let kind = Kind::of(ty);
        let range = run(format!("SELECT lo, hi FROM ({})", stats_sql("b", col, kind)));
        let (lo, hi) = range.trim().split_once(',').unwrap();
        let bins = temporal_bins_sql(col, ty, lo.parse().unwrap(), hi.parse().unwrap());
        // One line per bin: the label matches the type's shape; the bar's count; the filter's count.
        let counts = run(format!("CREATE TABLE bins AS SELECT row_number() OVER () - 1 AS k, * FROM ({bins}); \
            CREATE TABLE h AS {}; SELECT string_agg(format('SELECT {{}}, {{}}, (SELECT count(*) FROM b WHERE {{}})', k, \
            coalesce(n, 0), clause), ' UNION ALL ' ORDER BY k) FROM bins LEFT JOIN h USING (k)",
            histogram_sql("b", col, kind, ChartKind::Histogram)));
        let counts = run(counts.trim().trim_matches('"').replace("\"\"", "\""));
        let rows: Vec<Vec<u64>> = counts.lines().map(|l| l.split(',').map(|v| v.parse().unwrap()).collect()).collect();
        assert_eq!(rows.len(), 20, "{col}: {counts}");
        for r in &rows { assert_eq!(r[1], r[2], "{col} bin {}: the bar counts {} rows, its filter selects {}", r[0], r[1], r[2]); }
        assert_eq!(rows.iter().map(|r| r[1]).sum::<u64>(), 500, "{col}: every row is in one bin: {counts}");
        let bad = run(format!("SELECT label FROM ({bins}) WHERE NOT regexp_full_match(label, '{one}( – {one})?|no days')"));
        assert_eq!(bad.trim(), "", "{col}: labels in the column's type");
    }
    // The issue's own shape: the first date bin runs from the first day, both ends included.
    let first = run(format!("SELECT label, clause FROM ({}) LIMIT 1", temporal_bins_sql("d", "DATE", 1792800000.0, 1797984000.0)));
    assert!(first.contains("2026-10-24 – 2026-10-26") && first.contains("d >= '2026-10-24' AND d <= '2026-10-26'"), "{first}");
}
