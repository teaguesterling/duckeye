//! Documents as databases (#63): every document is a source with a list of tables, listed eagerly
//! from the blocks it already loaded and run only when picked.
//! Spec: docs/superpowers/specs/2026-11-13-documents-as-databases-design.md

use crate::data::{glob_literal, reader_path};
use crate::reader::{blocks_from, table_for, Reader};

/// The tables every document lists, found or not. The caller adds `structured` for a web page.
pub const ALWAYS: &[&str] = &["document", "blocks", "sections", "code", "metadata", "tables", "links", "images", "headings"];

/// A table found in a document's blocks: where it is, what it is, and what names it.
#[derive(Debug, Clone, PartialEq)]
pub struct Found { pub order: i64, pub kind: String, pub heading: Option<String>, pub headers: Option<String>,
    /// The nearest heading's `attributes['id']` from the reader (#70), when it gave one.
    pub heading_id: Option<String> }

/// The listing: one row per real table (`table`) or embedded data block (`csv`, `tsv`, `json`,
/// `yaml`; jsonl counts as json), in document order, with the nearest preceding heading and a real
/// table's header cells, then that heading's id from the reader (#70; NULL when it has none). One `?`:
/// the path. It reads the blocks only; no table is parsed.
pub fn list_sql(reader: Reader, reading: bool) -> Option<String> {
    let blocks = blocks_from(table_for(reader)?, reading);
    Some(format!(
        "WITH d AS {blocks}, b AS (SELECT unnest(blocks) AS x FROM d), \
         e AS (SELECT x.element_order AS o, x.element_type AS t, x.content AS c, lower(x.attributes['language']) AS lang, \
                      x.attributes['id'] AS hid FROM b), \
         h AS (SELECT *, last_value(CASE WHEN t = 'heading' THEN [c, coalesce(hid, '')] END IGNORE NULLS) \
                 OVER (ORDER BY o ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING) AS hl FROM e) \
         SELECT o AS element_order, CASE WHEN t = 'table' THEN 'table' WHEN lang = 'jsonl' THEN 'json' ELSE lang END AS kind, hl[1] AS heading, \
                CASE WHEN t = 'table' THEN array_to_string(TRY(json_extract_string(c, '$.headers[*]')), ',') END AS headers, \
                nullif(hl[2], '') AS heading_id \
         FROM h WHERE t = 'table' OR (t = 'code' AND lang IN ('csv', 'tsv', 'json', 'jsonl', 'yaml')) ORDER BY o"))
}

/// Each found table's name: its nearest heading's id from the reader (#70, Teague 2026-11-16), so the
/// name is the heading's link target; a heading without an id slugged by pandoc's rule (`pandoc_slug`);
/// "-2", "-3" when a name repeats; and "table-N" (1-based) with no heading at all.
pub fn name_tables(found: &[Found]) -> Vec<String> {
    // Unique among themselves and against the built-ins (final review): a heading "Links" or a
    // second "Prices 2" takes the next free number instead.
    let mut used: std::collections::HashSet<String> = ALWAYS.iter().chain(["structured"].iter()).map(|s| s.to_string()).collect();
    found.iter().enumerate().map(|(i, f)| {
        let slug = f.heading_id.clone().filter(|id| !id.is_empty()).or_else(|| f.heading.as_deref().map(pandoc_slug)).unwrap_or_default();
        let base = if slug.is_empty() { format!("table-{}", i + 1) } else { slug };
        let name = if used.contains(&base) { (2..).map(|n| format!("{base}-{n}")).find(|c| !used.contains(c)).unwrap() } else { base };
        used.insert(name.clone());
        name
    }).collect()
}

fn lit(s: &str) -> String { format!("'{}'", s.replace('\'', "''")) }

/// The blocks of the document at `path` as one row each (`x.b`), under `WITH RECURSIVE`, so a
/// built-in table can add its own named parts after a comma.
fn blocks_cte(reader: Reader, reading: bool, path: &str) -> Option<String> {
    let blocks = blocks_from(table_for(reader)?, reading).replacen('?', &lit(&reader_path(reader, path)), 1);
    Some(format!("WITH RECURSIVE d AS {blocks}, x AS (SELECT unnest(blocks) AS b FROM d)"))
}

/// A built-in table as a table expression over the document at `path`: blocks, headings, code,
/// sections, metadata. None for the tables the app serves itself (document, tables, links, images,
/// structured). `sections` mocks duck_blocks_sections (duck_block_utils#82) with its columns and
/// rules: a section runs to the next heading of any rank; text before the first heading is none;
/// its id is the title's slug, its parent the nearest earlier heading of a lower level.
pub fn builtin_sql(name: &str, reader: Reader, reading: bool, path: &str) -> Option<String> {
    let w = blocks_cte(reader, reading, path)?;
    let heading_before = "last_value(CASE WHEN b.element_type = 'heading' THEN b.content END IGNORE NULLS) OVER (ORDER BY b.element_order ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING)";
    Some(match name {
        "blocks" => format!("{w} SELECT unnest(b) FROM x ORDER BY b.element_order"),
        "headings" => format!("{w} SELECT TRY_CAST(b.attributes['heading_level'] AS INTEGER) AS level, b.content AS title, b.attributes['id'] AS id, b.element_order \
                              FROM x WHERE b.element_type = 'heading' ORDER BY b.element_order"),
        "code" => format!("{w}, h AS (SELECT b, {heading_before} AS section FROM x) \
                          SELECT b.attributes['language'] AS language, b.content AS text, section, b.element_order FROM h WHERE b.element_type = 'code' ORDER BY b.element_order"),
        "metadata" => format!("{w}, l AS (SELECT unnest(string_split(b.content, chr(10))) AS line FROM x WHERE b.element_type = 'metadata') \
                              SELECT trim(split_part(line, ':', 1)) AS key, trim(substr(line, strpos(line, ':') + 1)) AS value FROM l WHERE strpos(line, ':') > 1"),
        "sections" => format!("{w}, last AS (SELECT max(b.element_order) AS m FROM x), \
             h AS (SELECT b.element_order AS o, TRY_CAST(b.attributes['heading_level'] AS INTEGER) AS level, b.content AS title, \
                   trim(regexp_replace(lower(b.content), '[^a-z0-9]+', '-', 'g'), '-') AS section_id FROM x WHERE b.element_type = 'heading'), \
             s AS (SELECT h.*, coalesce(lead(o) OVER (ORDER BY o) - 1, (SELECT m FROM last)) AS end_order, \
                   (SELECT q.o FROM h q WHERE q.o < h.o AND q.level < h.level ORDER BY q.o DESC LIMIT 1) AS parent_o FROM h), \
             path(o, section_path) AS (SELECT o, section_id FROM s WHERE parent_o IS NULL \
                   UNION ALL SELECT c.o, path.section_path || '/' || c.section_id FROM s c JOIN path ON c.parent_o = path.o) \
             SELECT s.section_id, path.section_path, s.level, s.title, \
                    duck_blocks_to_text((SELECT list(x.b ORDER BY x.b.element_order) FROM x WHERE x.b.element_order > s.o AND x.b.element_order <= s.end_order)) AS content, \
                    p.section_id AS parent_id, s.o AS start_order, s.end_order, \
                    (SELECT list(x.b ORDER BY x.b.element_order) FROM x WHERE x.b.element_order BETWEEN s.o AND s.end_order) AS blocks \
             FROM s JOIN path USING (o) LEFT JOIN s p ON p.o = s.parent_o ORDER BY s.o"),
        _ => return None,
    })
}

/// The `tables` table: one row per found table, with the name name_tables gave it. `names` are
/// in the listing's order.
pub fn tables_sql(reader: Reader, reading: bool, path: &str, names: &[String]) -> Option<String> {
    let list = list_sql(reader, reading)?.replacen('?', &lit(&reader_path(reader, path)), 1);
    let named = if names.is_empty() { "SELECT NULL::BIGINT AS i, NULL::VARCHAR AS name WHERE false".to_string() }
        else { format!("SELECT * FROM (VALUES {}) n(i, name)", names.iter().enumerate().map(|(i, n)| format!("({}, {})", i + 1, lit(n))).collect::<Vec<_>>().join(", ")) };
    Some(format!("SELECT n.name, l.kind, l.heading, l.headers, l.element_order FROM (SELECT *, row_number() OVER (ORDER BY element_order) AS i FROM ({list})) l \
                  JOIN ({named}) n USING (i) ORDER BY l.element_order"))
}

/// The extension a picked embedded block is written with, for the app's data readers.
pub fn embedded_ext(kind: &str) -> Option<&'static str> {
    match kind { "csv" => Some("csv"), "tsv" => Some("tsv"), "json" => Some("json"), "yaml" => Some("yaml"), _ => None }
}

/// An embedded csv or tsv block, checked as duck_block_utils#79's strict parser will: a header
/// row, then records with as many fields (RFC 4180 quoting). DuckDB's sniffer would read a ragged
/// block quietly (measured), so the mock refuses it here, naming the row.
pub fn check_csv(text: &str, delim: char) -> Result<(), String> {
    let mut counts = vec![];
    let (mut fields, mut quoted, mut any) = (1usize, false, false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        // A blank line is not a record (minor 11): only a character other than a line end counts.
        if quoted || (c != '\n' && c != '\r') { any = true; }
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => { chars.next(); }
            ('"', _) => quoted = !quoted,
            (c, false) if c == delim => fields += 1,
            ('\r', false) => {}
            ('\n', false) => { if any { counts.push(fields); } fields = 1; any = false; }
            _ => {}
        }
    }
    if any { counts.push(fields); }
    let Some(&header) = counts.first() else { return Err("no header row".into()) };
    match counts.iter().enumerate().skip(1).find(|(_, n)| **n != header) {
        Some((i, n)) => Err(format!("row {} has {n} fields; the header has {header}", i + 1)),
        None => Ok(()),
    }
}

/// How the app reads a picked table's file back: a pinned dialect, a header row, no delimiter
/// sniffing, as duck_block_utils#79 reads (final review: the sniffer took `|` and `;` for
/// delimiters and numeric headers for data, measured). `ext` is csv, tsv, json or yaml.
pub fn found_read_sql(ext: &str, file: &str) -> String {
    // csv, tsv and json glob their path (data::glob_literal). read_yaml is left as it was (out of scope: not measured).
    let g = lit(&glob_literal(file));
    let f = lit(file);
    match ext {
        "csv" => format!("FROM read_csv({g}, delim = ',', quote = '\"', escape = '\"', header = true)"),
        "tsv" => format!("FROM read_csv({g}, delim = '\t', quote = '\"', escape = '\"', header = true)"),
        "json" => format!("FROM read_json_auto({g})"),
        _ => format!("FROM read_yaml({f})"),
    }
}

/// One block's content by its order. Two `?`: the path, then the element_order.
pub fn block_content_sql(reader: Reader, reading: bool) -> Option<String> {
    let blocks = blocks_from(table_for(reader)?, reading);
    Some(format!("WITH d AS {blocks}, b AS (SELECT unnest(blocks) AS x FROM d) SELECT x.content FROM b WHERE x.element_order = ?"))
}

/// A real table block's JSON (`{"headers": [...], "rows": [[...]]}`, as webbed and markdown write
/// it) as RFC 4180 CSV with a header row; a short row is padded with empty fields. The mock that
/// duck_block_table_read (duck_block_utils#78) replaces: the app writes this to a file and reads
/// it with its CSV reader, whose sniffer types the columns.
pub fn table_csv(json: &str) -> Result<String, String> {
    let bad = || "a table block that is not {headers, rows}".to_string();
    let v = Json::parse(json).ok_or_else(bad)?;
    let (Some(Json::Arr(headers)), Some(Json::Arr(rows))) = (v.get("headers"), v.get("rows")) else { return Err(bad()) };
    let cell = |j: &Json| match j { Json::Str(s) => s.clone(), Json::Num(n) => n.clone(), Json::Null => String::new(), _ => String::new() };
    let field = |s: &str| if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() };
    // Rectangular, every column named (final review): as wide as the widest row; an empty or
    // missing header cell is "columnN" (1-based), so no row is taken for a header.
    let mut grid = vec![];
    for row in rows { let Json::Arr(cells) = row else { return Err(bad()) }; grid.push(cells.iter().map(cell).collect::<Vec<_>>()); }
    let width = grid.iter().map(Vec::len).max().unwrap_or(0).max(headers.len());
    let names: Vec<String> = (0..width).map(|i| match headers.get(i).map(cell) { Some(h) if !h.trim().is_empty() => h, _ => format!("column{}", i + 1) }).collect();
    let mut out = names.iter().map(|h| field(h)).collect::<Vec<_>>().join(",") + "\r\n";
    for mut r in grid { r.resize(width, String::new()); out += &(r.iter().map(|c| field(c)).collect::<Vec<_>>().join(",") + "\r\n"); }
    Ok(out)
}

/// Just enough JSON for a table block: objects, arrays, strings, numbers, true/false/null.
#[derive(Debug, Clone)]
enum Json { Obj(Vec<(String, Json)>), Arr(Vec<Json>), Str(String), Num(String), Null }
impl Json {
    fn get(&self, k: &str) -> Option<&Json> { if let Json::Obj(m) = self { m.iter().find(|(x, _)| x == k).map(|(_, v)| v) } else { None } }
    fn parse(s: &str) -> Option<Json> { let mut p = s.trim().chars().peekable(); let v = Self::value(&mut p)?; Some(v) }
    fn ws(p: &mut std::iter::Peekable<std::str::Chars>) { while p.peek().is_some_and(|c| c.is_whitespace()) { p.next(); } }
    fn value(p: &mut std::iter::Peekable<std::str::Chars>) -> Option<Json> {
        Self::ws(p);
        match *p.peek()? {
            '{' => { p.next(); let mut m = vec![]; loop { Self::ws(p); if p.peek() == Some(&'}') { p.next(); break; }
                let Json::Str(k) = Self::value(p)? else { return None }; Self::ws(p); if p.next()? != ':' { return None; }
                m.push((k, Self::value(p)?)); Self::ws(p); match p.next()? { ',' => {}, '}' => break, _ => return None } } Some(Json::Obj(m)) }
            '[' => { p.next(); let mut a = vec![]; loop { Self::ws(p); if p.peek() == Some(&']') { p.next(); break; }
                a.push(Self::value(p)?); Self::ws(p); match p.next()? { ',' => {}, ']' => break, _ => return None } } Some(Json::Arr(a)) }
            '"' => { p.next(); let mut s = String::new(); loop { match p.next()? { '"' => break, '\\' => match p.next()? {
                'n' => s.push('\n'), 't' => s.push('\t'), 'r' => s.push('\r'), 'b' => s.push('\u{8}'), 'f' => s.push('\u{c}'),
                'u' => { let h: String = (0..4).filter_map(|_| p.next()).collect(); s.push(char::from_u32(u32::from_str_radix(&h, 16).ok()?).unwrap_or('\u{fffd}')); }
                c => s.push(c) }, c => s.push(c) } } Some(Json::Str(s)) }
            'n' => { for _ in 0..4 { p.next(); } Some(Json::Null) }
            't' => { for _ in 0..4 { p.next(); } Some(Json::Num("true".into())) }
            'f' => { for _ in 0..5 { p.next(); } Some(Json::Num("false".into())) }
            _ => { let mut n = String::new(); while p.peek().is_some_and(|c| c.is_ascii_digit() || "+-.eE".contains(*c)) { n.push(p.next()?); }
                if n.is_empty() { None } else { Some(Json::Num(n)) } }
        }
    }
}

/// pandoc's auto_identifiers rule, as webbed #276 and markdown #113 apply it: lowercase; keep letters and
/// numbers of any script, `_`, `-` and `.`; join the words with "-"; drop everything before the first
/// letter; "section" when nothing is left.
fn pandoc_slug(s: &str) -> String {
    let kept: String = s.to_lowercase().chars().filter(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.') || c.is_whitespace()).collect();
    let words = kept.split_whitespace().collect::<Vec<_>>().join("-");
    match words.find(char::is_alphabetic) { Some(i) => words[i..].to_string(), None => "section".to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ruling 2 (plan): the nearest heading, slugged; numbered when it repeats; table-N without one.
    // Task 2: a picked real table becomes CSV; each cell stays whole; a short row is padded.
    #[test] fn a_table_block_becomes_csv() {
        let json = r#"{"headers": ["bird", "note"], "rows": [["Heron, grey", "say \"hi\"\nnow"], ["a | b"], ["Coot", ""]]}"#;
        assert_eq!(table_csv(json).unwrap(), "bird,note\r\n\"Heron, grey\",\"say \"\"hi\"\"\nnow\"\r\na | b,\r\nCoot,\r\n");
        assert!(table_csv("[1, 2]").unwrap_err().contains("not {headers, rows}"));
    }
    // Ruling (task 2): DuckDB's sniffer reads a ragged csv without complaint (measured: it takes the
    // header as data, strict_mode too). duck_block_utils#79 is strict, so the mock checks first.
    #[test] fn a_ragged_embedded_csv_is_refused_with_a_reason() {
        assert_eq!(check_csv("day,count\n2026-09-03,1,extra\n", ','), Err("row 2 has 3 fields; the header has 2".to_string()));
        assert_eq!(check_csv("a,b\n\"x, y\",\"say \"\"hi\"\"\nnow\"\n1,2", ','), Ok(()), "quoted commas, quotes and newlines are one field");
        assert_eq!(check_csv("a\tb\n1\t2\n", '\t'), Ok(()));
        assert!(check_csv("", ',').is_err(), "no header");
        // Final review, minor 11: a blank line is not a record (DuckDB skips it too).
        assert_eq!(check_csv("a,b\n1,2\n\n3,4\n\n", ','), Ok(()));
    }
    #[test] fn embedded_kinds_map_to_extensions() {
        assert_eq!(["csv", "tsv", "json", "yaml", "table", "py"].map(embedded_ext), [Some("csv"), Some("tsv"), Some("json"), Some("yaml"), None, None]);
    }
    // Final review, finding 3: names must be unique among themselves and against the built-ins.
    #[test] fn names_never_repeat_or_take_a_built_in_name() {
        let f = |h: &str| Found { order: 0, kind: "table".into(), heading: Some(h.into()), heading_id: None, headers: None };
        let n = name_tables(&[f("Prices"), f("Prices"), f("Prices 2"), f("Links"), f("Document"), f("Structured")]);
        let mut u = n.clone(); u.sort(); u.dedup();
        assert_eq!(u.len(), n.len(), "all distinct: {n:?}");
        for b in ALWAYS.iter().chain(["structured"].iter()) { assert!(!n.contains(&b.to_string()), "{b} is a built-in: {n:?}"); }
        assert_eq!(n[..2], ["prices".to_string(), "prices-2".to_string()]);
    }
    // Final review, finding 2: the CSV is rectangular and every column has a name.
    #[test] fn a_table_csv_is_rectangular_with_named_columns() {
        assert_eq!(table_csv(r#"{"headers": [], "rows": [["1", "2"]]}"#).unwrap(), "column1,column2\r\n1,2\r\n", "no header cells");
        assert_eq!(table_csv(r#"{"headers": ["A"], "rows": [["1", "2"]]}"#).unwrap(), "A,column2\r\n1,2\r\n", "a row wider than its header");
        assert_eq!(table_csv(r#"{"headers": ["", "B"], "rows": [["1", "2"]]}"#).unwrap(), "column1,B\r\n1,2\r\n", "an empty header cell");
    }
    // #70 (Teague, 2026-11-16): a table is named by its heading's id from the reader, so the name is the
    // heading's link target. A heading the reader gave no id is slugged by pandoc's auto_identifiers rule,
    // the rule webbed #276 and markdown #113 follow, not by duckeye's own rule.
    #[test] fn names_take_the_readers_heading_id() {
        let f = |h: &str, id: Option<&str>| Found { order: 0, kind: "table".into(), heading: Some(h.into()), heading_id: id.map(str::to_string), headers: None };
        assert_eq!(name_tables(&[f("What's unique to each", Some("whats-unique-to-each"))]), vec!["whats-unique-to-each"]);
        assert_eq!(name_tables(&[f("Prices", Some("price-list"))]), vec!["price-list"], "an author's id wins over the text");
        assert_eq!(name_tables(&[f("Prices", Some("p")), f("Prices", Some("p"))]), vec!["p", "p-2"], "readers do not de-duplicate ids; names still do");
        assert_eq!(name_tables(&[f("Links", Some("links"))]), vec!["links-2"], "an id that is a built-in's name still takes a number");
        assert_eq!(name_tables(&[f("Prices", Some(""))]), vec!["prices"], "an empty id is no id");
    }
    #[test] fn a_heading_without_an_id_gets_pandocs_slug() {
        let f = |h: &str| Found { order: 0, kind: "table".into(), heading: Some(h.into()), heading_id: None, headers: None };
        let n = |h: &str| name_tables(&[f(h)]).remove(0);
        assert_eq!(n("What's unique to each"), "whats-unique-to-each", "punctuation is dropped, not a word break");
        assert_eq!(n("Café 日本"), "café-日本", "letters of any script stay");
        assert_eq!(n("2026 results: v1.2_final"), "results-v1.2_final", "everything before the first letter goes; _ - . stay");
        assert_eq!(n("  Two   spaces  "), "two-spaces");
        assert_eq!(n("!!! 42"), "section", "no letter at all: pandoc's 'section'");
    }
    #[test] fn name_tables_slugs_headings_and_numbers_repeats() {
        let f = |h: Option<&str>| Found { order: 0, kind: "table".into(), heading: h.map(str::to_string), heading_id: None, headers: None };
        let found = [f(Some("Prices")), f(Some("Prices")), f(None), f(None), f(Some("Daily rain!"))];
        assert_eq!(name_tables(&found), vec!["prices", "prices-2", "table-3", "table-4", "daily-rain"]);
    }
}
