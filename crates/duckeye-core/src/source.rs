//! Sources with several tables (design: docs/superpowers/specs/2026-11-12-sources-and-tables-design.md).
//! Phase A: a DuckDB file, attached READ_ONLY as `duckeye_src` (Teague, 2026-11-12: "Open
//! databases read only for now"). Its tables are listed; the table box picks one or runs a
//! query inside it.
//!
//! A file can come from anyone, and it can hold SQL: macros and views. Measured 2026-11-12
//! (DuckDB v2.0.0): under `USE` of an attached file, its macro `length` replaced the built-in,
//! in the app's own queries too. So the file is never USE'd. A table is read by its full name;
//! each base table in `main` also gets a TEMP view of the same name, so a typed query names it
//! plainly. The file's views run only when picked and confirmed; its macros only when named
//! in full (duckeye_src.main.m(…)) in a typed query.

/// The attached database's name in the engine.
pub const DB: &str = "duckeye_src";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DbKind { DuckDb, Sqlite,
    /// An .xlsx workbook (feature sprint, 2026-11-12): its sheets are the tables, through
    /// read_xlsx (engine p6's excel). It is a file, not a database: nothing is attached.
    Workbook,
    /// A document as a database (#63): its tables are listed from its blocks; nothing is attached.
    Document }

/// A DuckDB file holds "DUCK" at bytes 8..12; an SQLite file starts "SQLite format 3\0".
pub fn sniff(head: &[u8]) -> Option<DbKind> {
    if head.len() >= 12 && &head[8..12] == b"DUCK" { Some(DbKind::DuckDb) }
    else if head.starts_with(b"SQLite format 3\0") { Some(DbKind::Sqlite) }
    else { None }
}

/// Whether `head` (a file's first bytes) is what `kind` says: DuckDB's and SQLite's magic (sniff),
/// or a workbook's zip header. A type or a name only claims a database; the bytes decide.
pub fn magic_matches(kind: DbKind, head: &[u8]) -> bool {
    match kind {
        DbKind::DuckDb | DbKind::Sqlite => sniff(head) == Some(kind),
        DbKind::Workbook => head.starts_with(b"PK\x03\x04"),
        DbKind::Document => true,
    }
}

/// ☰ "Parsed as" DuckDB or SQLite (#110): the MIME type and name that open the file at `path`
/// as that database, or why not (its first bytes, #106). None: `value` names no database.
pub fn parse_as_database(value: &str, path: &str, name: &str) -> Option<Result<(&'static str, String), String>> {
    let (kind, mime, what) = match value {
        "duckdb" => (DbKind::DuckDb, "application/vnd.duckdb", "a DuckDB"),
        "sqlite" => (DbKind::Sqlite, "application/vnd.sqlite3", "an SQLite"),
        _ => return None,
    };
    let mut head = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| std::io::Read::read_to_end(&mut std::io::Read::take(f, 16), &mut head));
    Some(if read.is_err() || !magic_matches(kind, &head) {
        Err(format!("{name} is not {what} database: its first bytes are not one's."))
    } else if by_name(None, Some(name)) == Some(kind) {
        Ok((mime, name.to_string()))
    } else {
        // A table pick finds the kind by the name's end, as for a linked database (link_name).
        Ok((mime, format!("{name}.{}", suffix(kind))))
    })
}

/// The database and workbook types and suffixes by_name knows (the manifest registers them).
pub const DB_MIMES: &[&str] = &["application/vnd.sqlite3", "application/x-sqlite3", "application/x-duckdb", "application/vnd.duckdb",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"];
pub const DB_SUFFIXES: &[&str] = &[".duckdb", ".ddb", ".sqlite", ".sqlite3", ".db3", ".db", ".xlsx"];

/// A database by its MIME type or name. `.db` names either, so its bytes decide (sniff).
pub fn by_name(mime: Option<&str>, name: Option<&str>) -> Option<DbKind> {
    let mime = mime.unwrap_or("").to_ascii_lowercase();
    if mime == "application/vnd.sqlite3" || mime == "application/x-sqlite3" { return Some(DbKind::Sqlite); }
    if mime == "application/x-duckdb" || mime == "application/vnd.duckdb" { return Some(DbKind::DuckDb); }
    if mime == "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" { return Some(DbKind::Workbook); }
    let name = name.unwrap_or("").to_ascii_lowercase();
    if name.ends_with(".duckdb") || name.ends_with(".ddb") { Some(DbKind::DuckDb) }
    else if name.ends_with(".sqlite") || name.ends_with(".sqlite3") || name.ends_with(".db3") { Some(DbKind::Sqlite) }
    else if name.ends_with(".xlsx") { Some(DbKind::Workbook) }
    else { None }
}

/// A fetched response as a database (a link to koowee.org's pond-sightings.duckdb, 2026-12-04):
/// by its Content-Type; a type that says nothing (octet-stream, none) lets the URL's path
/// decide. A typed page (text/html, application/pdf) is never a database, whatever its name.
pub fn by_response(content_type: Option<&str>, url: &str) -> Option<DbKind> {
    let mime = content_type.map(crate::reader::essence);
    match mime.as_deref() {
        None | Some("application/octet-stream") => by_name(None, Some(crate::reader::url_path(url))),
        m => by_name(m, None),
    }
}

/// The name of a database fetched from a link, for the box label and the title: the host it came
/// from, then the URL's file name ("koowee.org/pond-sightings.duckdb"). A file name without the kind's
/// suffix gets it, and with no file name the host alone does: a table pick finds the kind by the name's end.
pub fn link_name(host: &str, url_path: &str, kind: DbKind) -> String {
    let file = url_path.rsplit('/').next().unwrap_or("");
    if file.is_empty() { format!("{host}.{}", suffix(kind)) }
    else if by_name(None, Some(file)) == Some(kind) { format!("{host}/{file}") }
    else { format!("{host}/{file}.{}", suffix(kind)) }
}

/// The suffix of a database's cache copy, and of a fetched database's name that has none.
pub fn suffix(kind: DbKind) -> &'static str {
    match kind { DbKind::DuckDb => "duckdb", DbKind::Sqlite => "sqlite", DbKind::Workbook => "xlsx", DbKind::Document => "blocks" }
}

fn quote(s: &str) -> String { format!("'{}'", s.replace('\'', "''")) }
fn ident(s: &str) -> String { format!("\"{}\"", s.replace('"', "\"\"")) }

/// Attaches the file READ_ONLY. Never USE'd: see the module comment. The path stays as it is: ATTACH
/// takes a path literally, and the escape of data::glob_literal makes it fail (measured).
pub fn attach_sql(path: &str, kind: DbKind) -> String {
    let opts = match kind { DbKind::DuckDb => "READ_ONLY", DbKind::Sqlite => "TYPE sqlite, READ_ONLY", DbKind::Workbook | DbKind::Document => return String::new() };
    format!("ATTACH {} AS {DB} ({opts})", quote(path))
}

/// Closing the source. The TEMP views that name its tables go first (unalias_sql).
pub const DETACH_SQL: &str = "DETACH DATABASE IF EXISTS duckeye_src";

/// The app's own TEMP names; a table of the file with one of these names keeps only its full name.
const APP_NAMES: [&str; 4] = ["duckeye_data", "duckeye_rows", "data", "doc"];

fn aliased(tables: &[Table]) -> impl Iterator<Item = &Table> {
    tables.iter().filter(|t| (t.kind == "table" || t.kind == "sheet") && t.schema == "main" && !APP_NAMES.iter().any(|a| a.eq_ignore_ascii_case(&t.name)))
}

/// A TEMP view per base table in `main`, named as the table, so `FROM trips JOIN zones` works.
pub fn alias_sql(tables: &[Table]) -> String {
    aliased(tables).map(|t| format!("CREATE OR REPLACE TEMP VIEW {} AS {}; ", ident(&t.name), t.select())).collect()
}

/// Drops the views alias_sql made (before the detach: a view of a detached file fails).
pub fn unalias_sql(tables: &[Table]) -> String {
    aliased(tables).map(|t| format!("DROP VIEW IF EXISTS temp.main.{}; ", ident(&t.name))).collect()
}

/// Rows (schema, name, kind, rows): tables (largest first), then views; system views left out.
/// A table with a generated column is kind "generated", not "table": its expression runs on every
/// read, with the app's scalar functions, so it is the file's own SQL as a view is (CISO ruling 1,
/// 2026-12-07). A column's DEFAULT runs only on INSERT, so it does not count.
pub fn list_sql() -> String {
    format!("SELECT schema_name, table_name, \
                    CASE WHEN EXISTS (SELECT 1 FROM duckdb_columns() c WHERE c.database_name = t.database_name AND c.schema_name = t.schema_name \
                                      AND c.table_name = t.table_name AND c.is_generated) THEN 'generated' ELSE 'table' END AS kind, \
                    estimated_size::BIGINT AS size FROM duckdb_tables() t WHERE database_name = '{DB}' \
             UNION ALL SELECT schema_name, view_name, 'view', NULL::BIGINT FROM duckdb_views() WHERE database_name = '{DB}' AND NOT internal \
             ORDER BY kind = 'view', size DESC NULLS LAST, 1, 2")
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table { pub schema: String, pub name: String, pub kind: String, pub rows: Option<i64>,
    /// What reads it: duckeye_src."schema"."name", or read_xlsx('path', sheet := 'name').
    pub from: String }

impl Table {
    /// A table or view of the attached database.
    pub fn db(schema: &str, name: &str, kind: &str, rows: Option<i64>) -> Table {
        Table { schema: schema.into(), name: name.into(), kind: kind.into(), rows, from: format!("{DB}.{}.{}", ident(schema), ident(name)) }
    }
    /// A sheet of a workbook.
    pub fn sheet(path: &str, name: &str) -> Table {
        Table { schema: "main".into(), name: name.into(), kind: "sheet".into(), rows: None, from: format!("read_xlsx({}, sheet := {})", quote(&crate::data::glob_literal(path)), quote(name)) }
    }
    /// A document's table (#63): the app knows how to run it by name, so `from` stays empty.
    pub fn doc(name: &str, kind: &str) -> Table {
        Table { schema: "main".into(), name: name.into(), kind: kind.into(), rows: None, from: String::new() }
    }
    /// What the table box shows and matches: the name, with its schema unless that is main.
    pub fn label(&self) -> String { if self.schema == "main" { self.name.clone() } else { format!("{}.{}", self.schema, self.name) } }
    /// The table as a table expression.
    pub fn select(&self) -> String { format!("FROM {}", self.from) }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pick { Table(usize), Query, Unknown }

/// The table box (his: "a name or a query"). A table's label matches with any case; text that
/// starts SELECT, WITH or FROM, or a call such as read_parquet(…), is a query (the address's rule).
pub fn pick(text: &str, tables: &[Table]) -> Pick {
    let t = text.trim();
    if t.is_empty() { return Pick::Unknown; }
    if let Some(i) = tables.iter().position(|x| x.label() == t).or_else(|| tables.iter().position(|x| x.label().eq_ignore_ascii_case(t))) {
        return Pick::Table(i);
    }
    let first = t.split(|c: char| c.is_whitespace() || c == '(').next().unwrap_or("").to_ascii_uppercase();
    let call = t.find('(').is_some_and(|i| { let n = t[..i].trim_end(); !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') && !n.starts_with(|c: char| c.is_ascii_digit()) });
    if matches!(first.as_str(), "SELECT" | "WITH" | "FROM") || call { Pick::Query } else { Pick::Unknown }
}

/// The table a source opens on: the largest base table. Never a view: a view is the file's
/// own SQL, and opening a file must not run it (security review, 2026-11-12). None: open the
/// list of tables itself (list_sql).
pub fn first(tables: &[Table]) -> Option<usize> {
    tables.iter().enumerate().filter(|(_, t)| t.kind == "table" || t.kind == "sheet")
        .max_by(|(i, a), (j, b)| a.rows.unwrap_or(-1).cmp(&b.rows.unwrap_or(-1)).then(j.cmp(i))).map(|(i, _)| i)
}

/// The most a workbook's xl/workbook.xml may inflate to. A real one is a few kB; the cap stops a
/// zip bomb from filling the phone's memory.
const WORKBOOK_XML_MAX: u64 = 4 * 1024 * 1024;

/// A workbook's sheet names, in order, from xl/workbook.xml inside the .xlsx zip.
pub fn xlsx_sheets(bytes: &[u8]) -> Result<Vec<String>, String> {
    // The whole workbook, before read_xlsx reads its sheets (#104): the same cap as a docx.
    crate::reader::check_unpacked(bytes, "xlsx")?;
    let xml = zip_entry(bytes, "xl/workbook.xml", WORKBOOK_XML_MAX)?;
    let xml = String::from_utf8_lossy(&xml);
    let names = workbook_sheets(&xml);
    if names.is_empty() { Err("the workbook lists no sheets".into()) } else { Ok(names) }
}

/// One entry of a zip archive, stored or deflated, refused past `max` bytes inflated.
fn zip_entry(z: &[u8], want: &str, max: u64) -> Result<Vec<u8>, String> {
    let u16_at = |o: usize| z.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).ok_or("a truncated zip");
    let u32_at = |o: usize| z.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or("a truncated zip");
    let end = (0..z.len().saturating_sub(21)).rev().take(65_557).find(|&o| z[o..].starts_with(&[0x50, 0x4b, 0x05, 0x06]))
        .ok_or("not a zip file (an .xlsx is one)")?;
    let (count, mut at) = (u16_at(end + 10)?, u32_at(end + 16)?);
    for _ in 0..count {
        if !z.get(at..).is_some_and(|r| r.starts_with(&[0x50, 0x4b, 0x01, 0x02])) { return Err("a damaged zip directory".into()); }
        let (method, csize, usize_, nlen, xlen, clen, local) =
            (u16_at(at + 10)?, u32_at(at + 20)?, u32_at(at + 24)?, u16_at(at + 28)?, u16_at(at + 30)?, u16_at(at + 32)?, u32_at(at + 42)?);
        let name = z.get(at + 46..at + 46 + nlen).ok_or("a truncated zip")?;
        if name == want.as_bytes() {
            if usize_ as u64 > max { return Err(format!("{want} is too large ({usize_} bytes)")); }
            let start = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
            let data = z.get(start..start + csize).ok_or("a truncated zip")?;
            return match method {
                0 => Ok(data.to_vec()),
                8 => {
                    let mut out = Vec::new();
                    std::io::Read::read_to_end(&mut std::io::Read::take(flate2::read::DeflateDecoder::new(data), max + 1), &mut out).map_err(|e| e.to_string())?;
                    if out.len() as u64 > max { Err(format!("{want} is too large")) } else { Ok(out) }
                }
                m => Err(format!("{want} uses zip method {m}, which duckeye does not read")),
            };
        }
        at += 46 + nlen + xlen + clen;
    }
    Err(format!("the file has no {want}: not an .xlsx workbook"))
}

/// The name="…" of each <sheet> element (any namespace prefix), unescaped.
fn workbook_sheets(xml: &str) -> Vec<String> {
    let mut out = vec![];
    for (i, _) in xml.match_indices('<') {
        let rest = &xml[i + 1..];
        let tag: String = rest.chars().take_while(|c| !c.is_whitespace() && *c != '/' && *c != '>').collect();
        if tag.rsplit(':').next() != Some("sheet") { continue; }
        let head = &rest[..rest.find('>').unwrap_or(rest.len())];
        if let Some(v) = attr(head, "name") { out.push(unescape(v)); }
    }
    out
}

/// An attribute's raw value in a start tag's text: `name` after whitespace, any spacing around `=`,
/// either quote. Not `sheetname`: the name must follow whitespace.
fn attr<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    let b = head.as_bytes();
    let mut from = 0;
    while let Some(p) = head[from..].find(name).map(|p| p + from) {
        from = p + name.len();
        if p == 0 || !b[p - 1].is_ascii_whitespace() { continue; }
        let after = head[from..].trim_start();
        let Some(after) = after.strip_prefix('=') else { continue };
        let after = after.trim_start();
        let q = after.chars().next()?;
        if q != '"' && q != '\'' { continue; }
        let body = &after[1..];
        return body.find(q).map(|end| &body[..end]);
    }
    None
}

/// XML's five named entities, and numeric ones (&#233; and &#xE9;).
fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out += &rest[..i];
        let tail = &rest[i..];
        let end = tail.find(';').unwrap_or(0);
        let ent = &tail[1..end.max(1)];
        let ch = match ent {
            "lt" => Some('<'), "gt" => Some('>'), "quot" => Some('"'), "apos" => Some('\''), "amp" => Some('&'),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match (end, ch) { (e, Some(c)) if e > 0 => { out.push(c); rest = &tail[e + 1..]; } _ => { out.push('&'); rest = &tail[1..]; } }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(schema: &str, name: &str, kind: &str, rows: Option<i64>) -> Table { Table::db(schema, name, kind, rows) }
    fn fixture(name: &str) -> Vec<u8> { std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap() }

    // Workbooks (feature sprint, 2026-11-12): each sheet of an .xlsx is a table, read by
    // read_xlsx (the excel extension, engine p6). excel lists no sheets, so the app reads them
    // from xl/workbook.xml itself.
    // Code review of 0c34c2b (minor): only ` name="` after one space, and only five named entities.
    #[test] fn sheet_names_take_any_spacing_either_quote_and_numeric_entities() {
        let xml = "<sheets><sheet\n   name='Q1 &#233;tude' sheetId=\"1\"/><x:sheet r:id=\"rId2\"\tname=\"A&amp;B\"/><sheet sheetId=\"3\" name=\"B&#x41;\"/></sheets>";
        assert_eq!(workbook_sheets(xml), vec!["Q1 étude", "A&B", "BA"]);
        assert_eq!(workbook_sheets("<sheet sheetname=\"x\" name=\"real\"/>"), vec!["real"], "an attribute that ends in name is not name");
    }
    #[test] fn a_workbook_is_known_by_its_name_or_type() {
        assert_eq!(by_name(None, Some("Budget.XLSX")), Some(DbKind::Workbook));
        assert_eq!(by_name(Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"), None), Some(DbKind::Workbook));
    }
    #[test] fn a_workbook_lists_its_sheets_in_order() {
        assert_eq!(xlsx_sheets(&fixture("two-sheets.xlsx")), Ok(vec!["Trips".to_string(), "R&D Zones".to_string()]), "&amp; is unescaped");
    }
    #[test] fn a_bad_workbook_says_why() {
        assert!(xlsx_sheets(b"id,name\n1,a\n").unwrap_err().contains("not a zip"));
        let e = xlsx_sheets(&fixture("bomb.xlsx")).unwrap_err();
        assert!(e.contains("too large"), "a workbook.xml that inflates past the cap is refused: {e}");
        // Code review of 0c34c2b: bomb.xlsx declares its true size, so only the header check ran.
        // bomb-lies.xlsx says 100 bytes; only the cap while inflating can refuse it.
        let e = xlsx_sheets(&fixture("bomb-lies.xlsx")).unwrap_err();
        assert!(e.contains("too large") && !e.contains("bytes)"), "refused while inflating, not by the stated size: {e}");
    }
    /// #104: the sizes in a zip's directory, summed: an .xlsx that unpacks to more than a document may
    /// is refused as a docx is (reader::check_archive), before anything reads its parts.
    #[test] fn a_workbook_that_unpacks_past_the_cap_is_refused() {
        let mut cd = Vec::new();
        for (name, size) in [("xl/workbook.xml", 100u32), ("xl/worksheets/sheet1.xml", 300 << 20)] {
            cd.extend_from_slice(&0x02014b50u32.to_le_bytes());
            cd.extend_from_slice(&[20, 0, 20, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            cd.extend_from_slice(&100u32.to_le_bytes());
            cd.extend_from_slice(&size.to_le_bytes());
            cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
            cd.extend_from_slice(&[0; 16]);
            cd.extend_from_slice(name.as_bytes());
        }
        let mut z = vec![0u8; 50];
        let off = z.len() as u32;
        z.extend_from_slice(&cd);
        z.extend_from_slice(&0x06054b50u32.to_le_bytes());
        z.extend_from_slice(&[0, 0, 0, 0, 2, 0, 2, 0]);
        z.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        z.extend_from_slice(&off.to_le_bytes());
        z.extend_from_slice(&[0, 0]);
        let e = xlsx_sheets(&z).unwrap_err();
        assert!(e.contains("unpacks to 300"), "{e}");
    }
    #[test] fn a_sheet_reads_through_read_xlsx() {
        let s = Table::sheet("/c/it's.xlsx", "R&D Zones");
        assert_eq!(s.select(), "FROM read_xlsx('/c/it''s.xlsx', sheet := 'R&D Zones')");
        assert_eq!(s.label(), "R&D Zones");
        assert_eq!(alias_sql(&[s.clone()]), "CREATE OR REPLACE TEMP VIEW \"R&D Zones\" AS FROM read_xlsx('/c/it''s.xlsx', sheet := 'R&D Zones'); ",
            "a sheet gets its plain name too");
        assert_eq!(first(&[Table::sheet("/c/a.xlsx", "One"), Table::sheet("/c/a.xlsx", "Two")]), Some(0), "the first sheet");
        assert_eq!(attach_sql("/c/a.xlsx", DbKind::Workbook), "", "a workbook is not attached");
    }

    #[test] fn a_duckdb_file_is_known_by_its_bytes() {
        let mut head = vec![0u8; 64]; head[8..12].copy_from_slice(b"DUCK");
        assert_eq!(sniff(&head), Some(DbKind::DuckDb));
        assert_eq!(sniff(b"SQLite format 3\0and more"), Some(DbKind::Sqlite));
        assert_eq!(sniff(b"id,name\n1,a\n"), None);
        assert_eq!(sniff(b"DUCK"), None, "too short to hold the magic at byte 8");
    }
    #[test] fn a_database_is_known_by_its_name_or_type() {
        assert_eq!(by_name(Some("application/octet-stream"), Some("taxi.duckdb")), Some(DbKind::DuckDb));
        assert_eq!(by_name(None, Some("TAXI.DDB")), Some(DbKind::DuckDb));
        assert_eq!(by_name(None, Some("music.sqlite3")), Some(DbKind::Sqlite));
        assert_eq!(by_name(Some("application/vnd.sqlite3"), None), Some(DbKind::Sqlite));
        assert_eq!(by_name(None, Some("app.db")), None, ".db says nothing: its bytes decide");
        assert_eq!(by_name(Some("text/csv"), Some("a.csv")), None);
    }
    #[test] fn a_fetched_database_is_known_by_its_type_or_its_path() {
        let ex = "https://koowee.org/duckeye/examples/pond-sightings";
        assert_eq!(by_response(Some("application/vnd.duckdb"), &format!("{ex}.duckdb")), Some(DbKind::DuckDb));
        assert_eq!(by_response(Some("application/vnd.sqlite3"), &format!("{ex}.sqlite")), Some(DbKind::Sqlite));
        assert_eq!(by_response(Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet; charset=binary"), &format!("{ex}.xlsx")),
            Some(DbKind::Workbook), "parameters after ';' do not hide the type");
        assert_eq!(by_response(Some("application/octet-stream"), &format!("{ex}.duckdb")), Some(DbKind::DuckDb), "octet-stream says nothing: the path decides");
        assert_eq!(by_response(None, &format!("{ex}.sqlite?v=2")), Some(DbKind::Sqlite), "no type: the path decides, query left out");
        assert_eq!(by_response(Some("text/html"), "https://e.com/index.html"), None);
        assert_eq!(by_response(Some("text/html"), "https://e.com/report.duckdb"), None, "a typed page is a page, whatever its name");
        assert_eq!(by_response(Some("application/octet-stream"), "https://my.duckdb.org/"), None, "a host is not a file name");
        assert_eq!(by_response(Some("application/pdf"), "https://e.com/a.pdf"), None);
        assert_eq!(crate::reader::reader_for_page(Some("application/pdf"), "https://e.com/a.pdf"), Err("duckeye can't read application/pdf yet".into()),
            "every other refusal stays as it was");
    }
    #[test] fn attach_is_read_only_and_quotes_the_path() {
        assert_eq!(attach_sql("/c/it's.duckdb", DbKind::DuckDb), "ATTACH '/c/it''s.duckdb' AS duckeye_src (READ_ONLY)");
        assert_eq!(attach_sql("/c/a.db", DbKind::Sqlite), "ATTACH '/c/a.db' AS duckeye_src (TYPE sqlite, READ_ONLY)");
        assert!(!attach_sql("/c/a.duckdb", DbKind::DuckDb).contains("USE"), "a USE'd file's macros replace built-ins");
        assert_eq!(DETACH_SQL, "DETACH DATABASE IF EXISTS duckeye_src");
    }
    #[test] fn base_tables_in_main_get_plain_names_and_lose_them() {
        let tables = [t("main", "trips", "table", Some(10)), t("main", "late", "view", None), t("sales", "q1", "table", None), t("main", "Data", "table", None)];
        assert_eq!(alias_sql(&tables), "CREATE OR REPLACE TEMP VIEW \"trips\" AS FROM duckeye_src.\"main\".\"trips\"; ",
            "not the view (its SQL is the file's), not another schema, not an app name");
        assert_eq!(unalias_sql(&tables), "DROP VIEW IF EXISTS temp.main.\"trips\"; ");
    }
    #[test] fn a_table_reads_by_its_full_name() {
        assert_eq!(t("main", "trips", "table", None).select(), "FROM duckeye_src.\"main\".\"trips\"");
        assert_eq!(t("x\"y", "a b", "view", None).select(), "FROM duckeye_src.\"x\"\"y\".\"a b\"");
        assert_eq!(t("main", "trips", "table", None).label(), "trips", "main is not shown");
        assert_eq!(t("sales", "q1", "table", None).label(), "sales.q1");
    }
    #[test] fn the_table_box_takes_a_name_or_a_query() {
        let tables = [t("main", "trips", "table", Some(10)), t("main", "Zones", "table", Some(7)), t("sales", "q1", "view", None)];
        assert_eq!(pick("trips", &tables), Pick::Table(0));
        assert_eq!(pick("  zones ", &tables), Pick::Table(1), "a name matches with any case, once trimmed");
        assert_eq!(pick("sales.q1", &tables), Pick::Table(2));
        assert_eq!(pick("FROM trips JOIN zones USING (zone)", &tables), Pick::Query);
        assert_eq!(pick("select 1", &tables), Pick::Query);
        assert_eq!(pick("with a as (select 1) from a", &tables), Pick::Query);
        assert_eq!(pick("read_parquet('x.parquet')", &tables), Pick::Query);
        assert_eq!(pick("nope", &tables), Pick::Unknown);
        assert_eq!(pick("", &tables), Pick::Unknown);
    }
    #[test] fn the_first_table_is_the_largest_table() {
        let tables = [t("main", "v", "view", None), t("main", "small", "table", Some(3)), t("main", "big", "table", Some(900))];
        assert_eq!(first(&tables), Some(2));
        assert_eq!(first(&[t("main", "v", "view", None)]), None, "never a view: opening a file must not run its SQL");
        assert_eq!(first(&[]), None);
    }
    #[test] fn the_list_names_tables_then_views_in_the_source() {
        let sql = list_sql();
        assert!(sql.contains("duckdb_tables()") && sql.contains("duckdb_views()") && sql.contains("'duckeye_src'"), "{sql}");
        assert!(sql.contains("NOT internal"), "system views stay out: {sql}");
    }
    // CISO ruling (LOW, 2026-12-07): the box label of a linked database names where it came from.
    #[test] fn a_linked_database_is_named_by_its_host_and_its_file() {
        assert_eq!(link_name("koowee.org", "/data/pond-sightings.duckdb", DbKind::DuckDb), "koowee.org/pond-sightings.duckdb");
        assert_eq!(link_name("koowee.org", "/export", DbKind::Sqlite), "koowee.org/export.sqlite", "no suffix: the kind's, so a table pick finds the kind by the name");
        assert_eq!(link_name("koowee.org", "/", DbKind::DuckDb), "koowee.org.duckdb", "no file name: the host alone");
        for (path, kind) in [("/a.duckdb", DbKind::DuckDb), ("/b", DbKind::Sqlite), ("/", DbKind::Workbook)] {
            assert_eq!(by_name(None, Some(&link_name("h.example", path, kind))), Some(kind), "{path}");
        }
    }
}
