//! Data mode (phase 2d): everything DuckDB reads becomes one temp table,
//! `duckeye_data`. A data file is its rows; a document is its duck_blocks, one row per block.
use crate::reader::{blocks_from, table_for, Reader};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    /// A document or web page.
    Doc,
    /// A source file.
    Code,
    /// A build or test log.
    Log,
    /// The table behind the file; its Chart variant draws crate::viz.
    Data,
}

/// A file name is not a glob (B1). DuckDB's `read_csv`, `read_json`, `read_parquet`, `read_lines`,
/// `read_text`, `read_html_blocks` and `read_xlsx` read their path as a glob when it holds `[`, `*`
/// or `?`: `a[1].csv` opens `a1.csv`, and `a*` opens every file that starts with `a` (measured).
/// `[[]`, `[*]` and `[?]` match those characters themselves, so the path names its own file.
/// A path with a backslash stays as it is: a glob reads `\` as an escape, so the escape does not
/// find the file (measured), and DuckDB opens the file named by the plain path.
pub fn glob_literal(path: &str) -> std::borrow::Cow<'_, str> {
    if path.contains('\\') || !path.contains(['[', '*', '?']) { return path.into(); }
    path.chars().map(|c| match c { '[' => "[[]".to_string(), '*' => "[*]".to_string(), '?' => "[?]".to_string(), c => c.to_string() }).collect::<String>().into()
}

/// `path` as `reader`'s DuckDB function takes it: escaped for the readers that glob (above), as it
/// is for the ones that open the path literally. Measured: `read_markdown_blocks`, panduck's
/// `read_<format>_blocks` (docx, odt, epub, rtf, ipynb, latex, rst, org, mediawiki, textile),
/// `read_ast`, `read_duck_hunt_log` and `ATTACH` take a path literally, and the escape makes the
/// pandoc readers and ATTACH fail with "file not found".
pub fn reader_path(reader: Reader, path: &str) -> std::borrow::Cow<'_, str> {
    match reader {
        Reader::Html | Reader::Lines | Reader::Csv | Reader::Json | Reader::Parquet | Reader::Blocks => glob_literal(path),
        _ => path.into(),
    }
}

/// `read_text` globs its path too: the quoted literal of `path`, escaped.
pub(crate) fn read_text_lit(path: &str) -> String { lit(&glob_literal(path)) }

/// The SQL that loads `path` into `duckeye_data`. None for plain text. `CREATE` cannot be
/// prepared, so the path is a quoted literal.
pub fn load_sql(reader: Reader, path: &str, reading: bool) -> Option<String> {
    load_sql_encoding(reader, path, reading, None)
}

/// A CSV that is not UTF-8 (the FDIC banks list, measured on the phone) is read again as
/// Latin-1, which DuckDB's read_csv knows (encoding = 'latin-1').
pub fn needs_latin1(error: &str) -> bool {
    error.contains("not utf-8 encoded")
}

/// load_sql with a CSV encoding.
pub fn load_sql_encoding(reader: Reader, path: &str, reading: bool, encoding: Option<&str>) -> Option<String> {
    let lit = lit(&reader_path(reader, path));
    let from = match reader {
        Reader::Csv => match encoding {
            Some(e) => format!("SELECT * FROM read_csv({lit}, encoding = {})", self::lit(e)),
            None => format!("SELECT * FROM read_csv({lit})"),
        },
        Reader::Json => format!("SELECT * FROM read_json({lit})"),
        Reader::Parquet | Reader::Blocks => format!("SELECT * FROM read_parquet({lit})"),
        // The lined reader: one row per line, the newline trimmed (read_lines keeps it, measured).
        Reader::Lines => format!("SELECT line_number AS line, rtrim(content, chr(13) || chr(10)) AS content FROM read_lines({lit})"),
        _ => {
            let blocks = blocks_from(table_for(reader)?, reading).replace('?', &lit);
            format!("SELECT unnest(blocks, recursive := true) FROM {blocks}")
        }
    };
    Some(format!("CREATE OR REPLACE TEMP TABLE duckeye_data AS {from}"))
}

/// The columns of `duckeye_data`, in order: (name, type).
pub fn columns_sql(table: &str) -> String {
    format!("SELECT column_name, data_type FROM information_schema.columns WHERE table_name = '{table}' ORDER BY ordinal_position")
}
/// The row count of `table` (duckeye_data, or duckeye_rows under a filter).
pub fn count_sql(table: &str) -> String { format!("SELECT count(*) FROM {table}") }

/// A table expression typed in the address bar (Teague, 2026-11-11): a query (SELECT, WITH,
/// or DuckDB's FROM-first) as written, or anything else as `SELECT * FROM <it>`, so
/// `read_parquet('a.pq')` works. One statement only, as for the ⛁ query.
pub fn sql_source(text: &str) -> Result<String, String> {
    let q = text.trim().trim_end_matches(';').trim_end();
    if q.is_empty() { return Err("an empty table expression".into()); }
    if has_bare_semicolon(q) { return Err("one SQL statement only".into()); }
    let first = q.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
    Ok(if matches!(first.as_str(), "SELECT" | "WITH" | "FROM") { q.to_string() } else { format!("SELECT * FROM {q}") })
}

/// The `'https://…'` literals of a typed query (#134): where each is, and its address.
pub fn https_literals(q: &str) -> Vec<(std::ops::Range<usize>, String)> {
    let mut out = vec![];
    walk(q, |at, quoted| {
        if !quoted { return; }
        let text = q[at.start + 1..at.end - 1].replace("''", "'");
        if text.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://")) { out.push((at, text)); }
    });
    out
}

/// Is the literal at `at` an address the query reads (#136): the first argument of a read
/// function, or a table named after FROM or JOIN, alone or in a list? Any other string is data.
/// A form not named here is not offered, so the locked engine refuses it.
pub fn is_read_path(q: &str, at: &std::ops::Range<usize>) -> bool {
    // The tokens before the literal: a word in lower case, a string as "'", else one character.
    let (mut t, mut end) = (Vec::<String>::new(), 0);
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    walk(q, |r, quoted| {
        let c = q.as_bytes()[r.start];
        if r.start >= at.start || (!quoted && c.is_ascii_whitespace()) { return; }
        if quoted { t.push("'".into()); return; }
        let c_lower = c.to_ascii_lowercase() as char;
        match t.last_mut() {
            Some(w) if word(c) && end == r.start && word(w.as_bytes()[0]) => w.push(c_lower),
            _ => t.push(c_lower.to_string()),
        }
        end = r.end;
    });
    // A path in a list stands where its list stands: back over `[` and the paths before it.
    let mut n = t.len();
    while n >= 2 && t[n - 1] == "," && t[n - 2] == "'" { n -= 2; }
    let t = if n > 0 && t[n - 1] == "[" { &t[..n - 1] } else { &t[..] };
    let n = t.len();
    match t.last().map(String::as_str) {
        None => true, // the whole text: `'https://…'` is read as a table
        Some("(") => n >= 2 && { let f = t[n - 2].as_str(); f.starts_with("read_") || f.starts_with("parquet_") || f.ends_with("_scan") || f == "sniff_csv" || f == "st_read" },
        Some("from") => n < 2 || t[n - 2] != "distinct", // IS DISTINCT FROM compares
        Some("join") => true,
        Some(",") => {
            // `FROM a, 'b'`: the nearest clause word outside brackets is FROM or JOIN.
            let mut depth = 0;
            for w in t.iter().rev() {
                match w.as_str() {
                    ")" | "]" => depth += 1,
                    "(" | "[" if depth == 0 => return false,
                    "(" | "[" => depth -= 1,
                    "from" | "join" if depth == 0 => return true,
                    "select" | "where" | "by" | "having" | "on" | "using" | "values" | "limit" | "qualify" if depth == 0 => return false,
                    _ => {}
                }
            }
            false
        }
        _ => false,
    }
}

/// The table expression's result, saved as parquet: from then on it is a file like any other.
pub fn copy_parquet_sql(source: &str, path: &str) -> String {
    format!("COPY ({source}\n) TO {} (FORMAT parquet)", lit(path))
}

/// Rows with exactly the duck_block fields are a document.
pub fn is_block_shaped(columns: &[&str]) -> bool {
    let mut c: Vec<&str> = columns.to_vec();
    c.sort_unstable();
    c == ["attributes", "content", "element_order", "element_type", "encoding", "kind", "level"]
}

/// Source mode's Extract (Teague, 2026-11-12): webbed's helpers over a snapshot of the live
/// page. Links and images are one row each; tables go through `tables_sql` and `table_sql`.
/// `structured` and `meta` (feature sprint, 2026-11-12) are what the page says about itself.
pub fn extract_sql(kind: &str, path: &str) -> String {
    match kind {
        "structured" => structured_sql(path),
        "meta" => meta_sql(path),
        _ => {
            let f = if kind == "images" { "html_extract_images" } else { "html_extract_links" };
            format!("SELECT unnest({f}(content), recursive := true) FROM read_text({})", read_text_lit(path))
        }
    }
}

/// The page's JSON-LD (schema.org) as one row per item: its @type (a list joined with commas),
/// its name, and the item itself as JSON to query further. An item is a single object, each
/// member of an @graph, or each member of a top-level array. A script that is not valid JSON is
/// skipped: one broken block must not hide the others.
fn structured_sql(path: &str) -> String {
    format!("WITH s AS (SELECT unnest(html_extract_text(content, '//script[@type=\"application/ld+json\"]')) AS j FROM read_text({})), \
             v AS (SELECT j::JSON AS j FROM s WHERE json_valid(j)), \
             items AS (SELECT unnest(CASE WHEN json_type(j) = 'ARRAY' THEN json_extract(j, '$[*]') \
                                          WHEN json_type(j, '$.\"@graph\"') = 'ARRAY' THEN json_extract(j, '$.\"@graph\"[*]') \
                                          ELSE [j] END) AS item FROM v) \
             SELECT CASE WHEN json_type(item, '$.\"@type\"') = 'ARRAY' \
                         THEN array_to_string(from_json(json_extract(item, '$.\"@type\"'), '[\"VARCHAR\"]'), ',') \
                         ELSE json_extract_string(item, '$.\"@type\"') END AS type, \
                    json_extract_string(item, '$.name') AS name, item AS json FROM items", read_text_lit(path))
}

/// The page's own description of itself as key and value rows: the title, each meta tag that
/// has a name or property and a content (description, og:*, twitter:*), and the canonical link.
fn meta_sql(path: &str) -> String {
    let x = |xpath: &str| format!("html_extract_text(content, '{xpath}')");
    format!("WITH c AS (SELECT content FROM read_text({})) \
             SELECT 'title' AS key, unnest({}) AS value FROM c \
             UNION ALL SELECT unnest({}), unnest({}) FROM c \
             UNION ALL SELECT unnest({}), unnest({}) FROM c \
             UNION ALL SELECT 'canonical', unnest({}) FROM c", read_text_lit(path),
        x("//title"),
        x("//meta[@name and @content]/@name"), x("//meta[@name and @content]/@content"),
        x("//meta[@property and @content]/@property"), x("//meta[@property and @content]/@content"),
        x("//link[@rel=\"canonical\"]/@href"))
}

/// The page's tables: index, size and header cells, one row each, in order.
pub fn tables_sql(path: &str) -> String {
    format!("WITH c AS (SELECT unnest(html_extract_table_rows(content), recursive := true) FROM read_text({})) \
             SELECT table_index, max(num_columns) AS columns, count(DISTINCT row_index) FILTER (WHERE row_type = 'data') AS rows, \
             coalesce(string_agg(cell_value, ' · ' ORDER BY column_index) FILTER (WHERE row_type = 'header'), '') AS headers \
             FROM c GROUP BY table_index ORDER BY table_index", read_text_lit(path))
}

/// One table rebuilt from its cells: a row per data row, a column per header (an empty
/// header is named column_<n>), in the page's order.
pub fn table_sql(path: &str, table: i64, headers: &[String]) -> String {
    let cols = headers.iter().enumerate().map(|(i, h)| {
        let name = if h.trim().is_empty() { format!("column_{}", i + 1) } else { h.trim().to_string() };
        format!("max(cell_value) FILTER (WHERE column_index = {i}) AS {}", ident(&name))
    }).collect::<Vec<_>>().join(", ");
    format!("WITH c AS (SELECT unnest(html_extract_table_rows(content), recursive := true) FROM read_text({})) \
             SELECT {cols} FROM c WHERE table_index = {table} AND row_type = 'data' GROUP BY row_index ORDER BY row_index", read_text_lit(path))
}

/// The names a query uses (phase 2f, Teague: "SELECT * FROM doc|data"). Both are the loaded table.
pub const VIEWS_SQL: &str = "CREATE OR REPLACE TEMP VIEW data AS SELECT * FROM duckeye_data; \
     CREATE OR REPLACE TEMP VIEW doc AS SELECT * FROM duckeye_data";

/// The reader's query (Teague: "Narrow the view"): its result becomes duckeye_rows, which every
/// view then reads. One statement only: CREATE cannot be prepared, so the SQL runs as a batch,
/// and a second statement would run too.
pub fn query_sql(query: &str) -> Result<String, String> {
    let q = query.trim().trim_end_matches(';').trim_end();
    if has_bare_semicolon(q) { return Err("one SQL statement only".into()); }
    // The ) on its own line: a trailing -- comment would swallow it (measured).
    Ok(format!("CREATE OR REPLACE TEMP TABLE duckeye_rows AS ({q}\n)"))
}

/// Walks a query past its strings ('…', E'…' with \\ escapes, "…", $$…$$) and comments (-- and /* */):
/// `f` gets each other byte (quoted false), and each plain '…' string as a whole (quoted true).
fn walk(q: &str, mut f: impl FnMut(std::ops::Range<usize>, bool)) {
    let b = q.as_bytes();
    let mut i = 0;
    while i < b.len() {
        // Bytes, not &q[i..]: i may stand inside a multi-byte character.
        let rest = &b[i..];
        let find = |pat: &[u8], from: usize| rest[from..].windows(pat.len()).position(|w| w == pat);
        if rest.starts_with(b"--") {
            i += find(b"\n", 0).unwrap_or(rest.len());
        } else if rest.starts_with(b"/*") {
            i += find(b"*/", 2).map(|n| n + 4).unwrap_or(rest.len());
        } else if rest.starts_with(b"$$") {
            i += find(b"$$", 2).map(|n| n + 4).unwrap_or(rest.len());
        } else if b[i] == b'\'' || b[i] == b'"' {
            let (quote, start) = (b[i], i);
            let escapes = quote == b'\'' && i > 0 && (b[i - 1] == b'E' || b[i - 1] == b'e');
            i += 1;
            while i < b.len() {
                if escapes && b[i] == b'\\' { i += 2; continue; }
                if b[i] == quote {
                    if b.get(i + 1) == Some(&quote) { i += 2; continue; } // '' or "" inside
                    break;
                }
                i += 1;
            }
            i += 1;
            if quote == b'\'' && !escapes && i <= b.len() { f(start..i, true); }
        } else {
            f(i..i + 1, false);
            i += 1;
        }
    }
}

/// A ; outside strings and comments.
fn has_bare_semicolon(q: &str) -> bool {
    let mut found = false;
    walk(q, |at, quoted| found |= !quoted && q.as_bytes()[at.start] == b';');
    found
}

/// The most rows the table view shows.
pub const TABLE_ROWS: usize = 1000;

/// The row limit chosen in ☰ (Teague, 2026-11-12): how many rows Table, CSV, JSON, YAML and MD
/// show. 0 is "No limit" (Teague: "make it optional"): every row, as LIMIT i64::MAX, the largest
/// LIMIT DuckDB takes.
pub const ROW_LIMITS: [usize; 5] = [0, 100, 1000, 10_000, 100_000];
pub const NO_LIMIT: usize = i64::MAX as usize;
pub fn row_limit(n: usize) -> Result<usize, String> {
    match n {
        0 => Ok(NO_LIMIT),
        n if ROW_LIMITS.contains(&n) => Ok(n),
        n => Err(format!("row limit {n}: choose no limit, 100, 1,000, 10,000 or 100,000")),
    }
}

/// Data › MD's caption (Teague, 2026-11-12: "an agent-friendly data table, maybe with some
/// caption"): what the table is, how much of it is shown, its columns with their types, and the
/// query in force. Markdown, so an agent and a person read the same text.
/// What a caption names (Teague, 2026-11-12): a fetched file's whole address, or else the title (a
/// shared file's own name, or "file › table" for a database). A host alone says too little.
pub fn caption_source(title: &str, base_url: Option<&str>) -> String {
    match base_url { Some(u) if u.starts_with("https://") || u.starts_with("http://") => u.to_string(), _ => title.to_string() }
}

/// `read_as` names the format the file was read as ("Parquet"); "" leaves it out (a database table).
pub fn markdown_caption(title: &str, read_as: &str, shown: u64, total: u64, columns: &[(String, String)], query: &str) -> String {
    let n = |v: u64| { let s = v.to_string(); let mut o = String::new();
        for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 { o.push(','); } o.push(c); } o };
    let md = |t: &str| t.chars().flat_map(|c| if "\\`*_[]<>|#".contains(c) { vec!['\\', c] } else { vec![c] }).collect::<String>();
    let code = |t: &str| if t.contains('`') { format!("``{t}``") } else { format!("`{t}`") };
    let rows = if shown < total { format!("{} of {} rows", n(shown), n(total)) } else { format!("{} rows", n(total)) };
    let read = if read_as.is_empty() { String::new() } else { format!(" (read as {})", md(read_as)) };
    let mut c = format!("**{}**{read}: {rows}, {} columns.\n\nColumns: {}\n\n", md(title), columns.len(),
        columns.iter().map(|(name, ty)| format!("{} {ty}", code(name))).collect::<Vec<_>>().join(", "));
    if !query.trim().is_empty() { c += &format!("Query:\n\n```sql\n{}\n```\n\n", query.trim()); }
    c
}

/// The first `limit` rows, every value as VARCHAR (NULL stays NULL), in file order.
/// Order comes from DuckDB's insertion-order guarantee (a scan, LIMIT, COPY and an empty
/// OVER () keep it), not from rowid: a column named rowid hides that pseudo-column (item C).
pub fn rows_sql(table: &str, limit: usize) -> String {
    format!("SELECT COLUMNS(*)::VARCHAR FROM (SELECT * FROM {table} LIMIT {limit})")
}
/// duckeye -d -t json: `[` the rows as JSON objects joined by `,\n` `]`. One VARCHAR.
pub fn json_sql(table: &str, limit: usize) -> String {
    format!("SELECT '[' || coalesce(string_agg(j, ',' || chr(10) ORDER BY r), '') || ']' \
             FROM (SELECT row_number() OVER () AS r, to_json(d)::VARCHAR AS j FROM {table} d LIMIT {limit})")
}
/// duckeye -d -t csv: RFC 4180 quoting, CRLF after every line, NULL as `NULL`. One VARCHAR.
pub fn csv_sql(table: &str, columns: &[String], limit: usize) -> String {
    // The DuckDB CLI's csv mode quotes a field holding anything outside printable ASCII, or
    // a comma, a double quote or an apostrophe (measured: O'Brien, café, a tab), and an
    // empty string. concat_ws keeps the expression flat: a || chain of 600 columns passed
    // DuckDB's depth limit of 1000 (review of 809019d).
    let quote = |e: &str| format!("CASE WHEN {e} = '' OR regexp_matches({e}, '[^ !#-&(-+\\--~]') THEN '\"' || replace({e}, '\"', '\"\"') || '\"' ELSE {e} END");
    let header = columns.iter().map(|c| quote(&lit(c))).collect::<Vec<_>>().join(", ");
    let row = columns.iter().map(|c| format!("coalesce({}, 'NULL')", quote(&format!("{}::VARCHAR", ident(c))))).collect::<Vec<_>>().join(", ");
    format!("SELECT concat_ws(',', {header}) || chr(13) || chr(10) || coalesce(string_agg(concat_ws(',', {row}) || chr(13) || chr(10), '' ORDER BY duckeye_r), '') \
             FROM (SELECT row_number() OVER () AS duckeye_r, * FROM {table} LIMIT {limit})")
}
/// A GFM table: `|` escaped, a newline as `<br>`, NULL as `NULL`. One VARCHAR.
/// Deviation from duckeye -d -t md (flagged in the spec): no padding or alignment.
pub fn markdown_sql(table: &str, columns: &[String], limit: usize) -> String {
    let cell = |e: &str| format!("replace(replace({e}, '|', '\\|'), chr(10), '<br>')");
    let header = columns.iter().map(|c| cell(&lit(c))).collect::<Vec<_>>().join(", ");
    let rule = vec!["---"; columns.len()].join(" | ");
    let row = columns.iter().map(|c| format!("coalesce({}, 'NULL')", cell(&format!("{}::VARCHAR", ident(c))))).collect::<Vec<_>>().join(", ");
    format!("SELECT '| ' || concat_ws(' | ', {header}) || ' |' || chr(10) || '| {rule} |' || coalesce(string_agg(chr(10) || '| ' || concat_ws(' | ', {row}) || ' |', '' ORDER BY duckeye_r), '') \
             FROM (SELECT row_number() OVER () AS duckeye_r, * FROM {table} LIMIT {limit})")
}

/// A SQL string literal.
pub fn lit(s: &str) -> String { format!("'{}'", s.replace('\'', "''")) }
/// A SQL identifier, quoted.
pub(crate) fn ident(s: &str) -> String { format!("\"{}\"", s.replace('"', "\"\"")) }
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
/// A DuckDB type that the table aligns right.
pub fn is_numeric(ty: &str) -> bool {
    let t = ty.to_ascii_uppercase();
    ["TINYINT", "SMALLINT", "INTEGER", "BIGINT", "HUGEINT", "UTINYINT", "USMALLINT", "UINTEGER", "UBIGINT", "UHUGEINT", "FLOAT", "DOUBLE", "DECIMAL"]
        .iter().any(|n| t == *n || t.starts_with("DECIMAL("))
}

/// What the table view shows.
pub struct Rows {
    pub columns: Vec<(String, String)>,
    pub rows: Vec<Vec<Option<String>>>,
    pub total: u64,
    /// No limit on a big table: (the index in `rows` where the tail starts, the rows not loaded).
    pub gap: Option<(usize, u64)>,
}

/// No limit (Teague, 2026-11-12, after the code review): a big table shows its first HEAD and last
/// TAIL rows, as duckeye's CLI does, and a ⋮ between them loads more. Other row limits are unchanged.
pub const HEAD: usize = 2_000;
pub const TAIL: usize = 2_000;

/// The (head, tail) to load from `total` rows, with `more` rows added to the head; None loads all.
pub fn window(total: u64, more: usize) -> Option<(u64, u64)> {
    let head = (HEAD as u64).saturating_add(more as u64);
    if head.saturating_add(TAIL as u64) >= total { None } else { Some((head, TAIL as u64)) }
}

/// A temp view, duckeye_window, of the first `head` and last `tail` of `total` rows, in file order
/// (an empty OVER () keeps insertion order, as rows_sql relies on).
pub fn window_sql(table: &str, head: u64, tail: u64, total: u64) -> String {
    format!("CREATE OR REPLACE TEMP VIEW duckeye_window AS SELECT * EXCLUDE (duckeye_rn) FROM \
             (SELECT *, row_number() OVER () AS duckeye_rn FROM {table}) \
             WHERE duckeye_rn <= {head} OR duckeye_rn > {} ORDER BY duckeye_rn", total.saturating_sub(tail))
}

/// 1234567 as "1,234,567".
pub fn thousands(v: u64) -> String {
    let s = v.to_string(); let mut o = String::new();
    for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 { o.push(','); } o.push(c); }
    o
}

/// Data › MD with a gap: a row "… N rows not loaded …" after the first `head` rows, so the table
/// stays one table. `md` is the header, its rule, then one line per row.
pub fn markdown_gap(md: &str, head: usize, skipped: u64, ncols: usize) -> String {
    let mut lines: Vec<String> = md.lines().map(str::to_string).collect();
    let at = (2 + head).min(lines.len());
    lines.insert(at, format!("| … {} rows not loaded … |{}", thousands(skipped), "  |".repeat(ncols.saturating_sub(1))));
    lines.join("\n") + if md.ends_with('\n') { "\n" } else { "" }
}

/// The table view's HTML fragment: a count line, then the table. Numbers align right.
pub fn table_html(rows: &Rows) -> String {
    let num: Vec<bool> = rows.columns.iter().map(|(_, t)| is_numeric(t)).collect();
    let mut h = format!("<p class=\"data-note\">{} rows · showing {}</p><div class=\"data-wrap\"><table class=\"data\"><thead><tr>",
        rows.total, rows.rows.len());
    for ((name, ty), n) in rows.columns.iter().zip(&num) {
        // data-col: the page offers WHERE, SELECT/EXCLUDE and ORDER for the column (phase 2f).
        h += &format!("<th{} data-col=\"{}\" title=\"{}\">{}<small>{}</small></th>", if *n { " class=\"num\"" } else { "" }, escape(name), escape(ty), escape(name), type_tag(ty));
    }
    h += "</tr></thead><tbody>";
    for (i, row) in rows.rows.iter().enumerate() {
        if let Some((at, skipped)) = rows.gap { if i == at {
            h += &format!("<tr class=\"gap\" data-skipped=\"{skipped}\"><td colspan=\"{}\">⋮ {} rows not loaded</td></tr>", rows.columns.len(), thousands(skipped));
        } }
        h += "<tr>";
        for (v, n) in row.iter().zip(&num) {
            h += &cell(v.as_deref(), *n);
        }
        h += "</tr>";
    }
    h + "</tbody></table></div>"
}

/// ⫼ Columns (DuckDB's `.columns`): one row per column, the records across.
pub fn columns_html(rows: &Rows) -> String {
    let mut h = format!("<p class=\"data-note\">{} rows · showing {} · one row per column</p><div class=\"data-wrap\"><table class=\"data columns\"><tbody>",
        rows.total, rows.rows.len());
    for (i, (name, ty)) in rows.columns.iter().enumerate() {
        let num = is_numeric(ty);
        h += &format!("<tr><th data-col=\"{}\" title=\"{}\">{}<small>{}</small></th>", escape(name), escape(ty), escape(name), type_tag(ty));
        for (j, row) in rows.rows.iter().enumerate() {
            if let Some((at, skipped)) = rows.gap { if j == at {
                h += &format!("<td class=\"gap\" data-skipped=\"{skipped}\" title=\"{} rows not loaded\">⋮</td>", thousands(skipped));
            } }
            h += &cell(row[i].as_deref(), num);
        }
        h += "</tr>";
    }
    h + "</tbody></table></div>"
}

fn cell(v: Option<&str>, num: bool) -> String {
    let class = match (v.is_none(), num) { (true, true) => " class=\"null num\"", (true, false) => " class=\"null\"", (false, true) => " class=\"num\"", _ => "" };
    format!("<td{class}>{}</td>", v.map(escape).unwrap_or_else(|| "NULL".into()))
}
/// ▤ Cards: one card per record, its fields as a list.
pub fn cards_html(rows: &Rows) -> String {
    // One card per record; in it one field per column, the name and its type tag above the
    // value (Teague, 2026-11-11). A tap on the name opens the column sheet (data-col).
    let mut h = format!("<p class=\"data-note\">{} rows · showing {}</p><div class=\"cards\">", rows.total, rows.rows.len());
    for (i, row) in rows.rows.iter().enumerate() {
        if let Some((at, skipped)) = rows.gap { if i == at {
            h += &format!("<div class=\"gap\" data-skipped=\"{skipped}\">⋮ {} rows not loaded</div>", thousands(skipped));
        } }
        h += "<div class=\"card\">";
        for ((name, ty), v) in rows.columns.iter().zip(row) {
            let value = match v { Some(v) => format!("<div class=\"value\">{}</div>", escape(v)), None => "<div class=\"value null\">NULL</div>".into() };
            h += &format!("<div class=\"field\"><span class=\"name\" data-col=\"{}\" title=\"{}\">{}<small>{}</small></span>{value}</div>",
                escape(name), escape(ty), escape(name), type_tag(ty));
        }
        h += "</div>";
    }
    h + "</div>"
}

/// A short type indicator, shown wherever a column is named (the full type is its title).
pub fn type_tag(ty: &str) -> &'static str {
    let t = ty.to_ascii_uppercase();
    if t.ends_with(']') { "[]" }
    else if t.starts_with("MAP") || t.starts_with("STRUCT") || t.starts_with("UNION") || t == "JSON" { "{}" }
    else if t == "BOOLEAN" { "t/f" }
    else if t == "DATE" { "date" }
    else if t.starts_with("TIMESTAMP") || t.starts_with("TIME") || t == "INTERVAL" { "time" }
    else if t.starts_with("DECIMAL") || t == "DOUBLE" || t == "FLOAT" || t == "REAL" { "1.0" }
    else if is_numeric(&t) { "123" }
    else if t == "VARCHAR" || t == "TEXT" || t == "STRING" { "abc" }
    else { "?" }
}
/// YAML (Teague, 2026-11-11: the yaml extension's default shape, linked into the engine): the
/// first `limit` rows of `table` written by the yaml extension to `path`. COPY cannot be
/// prepared, so the path is a quoted literal.
pub fn yaml_copy_sql(table: &str, path: &str, limit: usize) -> String {
    format!("COPY (SELECT * FROM {table} LIMIT {limit}) TO {} (FORMAT yaml, LAYOUT sequence, STYLE block)", lit(path))
}


/// SQL autocomplete (engine p4's autocomplete extension): suggestions for the text up to the
/// cursor, one `?` parameter. Columns: suggestion, suggestion_start, suggestion_type.
pub const COMPLETE_SQL: &str = "SELECT suggestion, suggestion_start, suggestion_type FROM sql_auto_complete(?) LIMIT 60";

/// The suggestions a person sees: duckeye's own tables left out, a name offered both bare and
/// quoted only once (the first wins), at most 30.
pub fn keep_completions(raw: Vec<(String, i64, String)>) -> Vec<(String, i64, String)> {
    let mut seen = std::collections::HashSet::new();
    raw.into_iter()
        .filter(|(t, _, _)| {
            let key = t.trim().trim_matches('"').to_string();
            !key.starts_with("duckeye_") && seen.insert(key)
        })
        .take(30)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] fn data_files_load_with_duckeyes_readers() {
        assert_eq!(load_sql(Reader::Csv, "/c/a.csv", false).unwrap(),
            "CREATE OR REPLACE TEMP TABLE duckeye_data AS SELECT * FROM read_csv('/c/a.csv')");
        assert!(load_sql(Reader::Json, "/c/a.json", false).unwrap().ends_with("read_json('/c/a.json')"));
        assert!(load_sql(Reader::Parquet, "/c/a.pq", false).unwrap().ends_with("read_parquet('/c/a.pq')"));
    }
    #[test] fn a_quote_in_the_path_is_doubled() {
        assert!(load_sql(Reader::Csv, "/c/it's.csv", false).unwrap().ends_with("read_csv('/c/it''s.csv')"));
    }
    #[test] fn documents_load_their_blocks() {
        let sql = load_sql(Reader::Markdown, "/c/a.md", false).unwrap();
        assert!(sql.contains("unnest(blocks, recursive := true)") && sql.contains("read_markdown_blocks('/c/a.md')"), "{sql}");
        let sql = load_sql(Reader::Html, "/c/a.html", true).unwrap();
        assert!(sql.contains("doc_reader_blocks("), "reading mode filters the blocks: {sql}");
    }
    #[test] fn table_escapes_and_marks_nulls_and_numbers() {
        let r = Rows { columns: vec![("a".into(), "VARCHAR".into()), ("n".into(), "BIGINT".into())],
            rows: vec![vec![Some("<b>".into()), None]], total: 5, gap: None };
        let h = table_html(&r);
        assert!(h.contains("&lt;b&gt;") && !h.contains("<b>"), "{h}");
        assert!(h.contains("<td class=\"null num\">NULL</td>") || h.contains("<td class=\"num null\">NULL</td>"), "{h}");
        assert!(h.contains("5 rows") && h.contains("showing 1"), "{h}");
        assert!(h.contains("<th class=\"num\" data-col=\"n\" title=\"BIGINT\">n<small>123</small>"), "{h}");
    }
    #[test] fn sql_quotes_column_names() {
        let sql = csv_sql("duckeye_data", &["it\"s".into()], 10);
        assert!(sql.contains("\"it\"\"s\""), "an identifier quote is doubled: {sql}");
    }
    // Teague, 2026-11-12: with No limit, a big table shows its first and last 2,000 rows, and a ⋮
    // between them loads 1,000 or 10,000 more, or all. Copies hold what is loaded.
    #[test] fn no_limit_shows_the_head_and_the_tail() {
        assert_eq!(window(4_000, 0), None, "4,000 rows fit: all of them");
        assert_eq!(window(5_000, 0), Some((2_000, 2_000)));
        assert_eq!(window(5_000, 1_000), None, "+1,000 reaches the tail");
        assert_eq!(window(10_000_000, 10_000), Some((12_000, 2_000)));
        assert_eq!(window(10_000_000, usize::MAX), None, "All");
    }
    #[test] fn the_gap_shows_where_rows_are_not_loaded() {
        let mut r = sample(); r.total = 1_000; r.gap = Some((1, 998));
        let t = table_html(&r);
        let (first, gap, second) = (t.find("<td class=\"num\">1</td>").unwrap(), t.find("<tr class=\"gap\"").unwrap(), t.find("&lt;x&gt;").unwrap());
        assert!(first < gap && gap < second, "the gap sits between the head and the tail: {t}");
        assert!(t.contains("⋮ 998 rows not loaded") && t.contains("colspan=\"3\""), "{t}");
        assert!(columns_html(&r).contains("class=\"gap\""), "Columns marks the gap too");
        assert!(cards_html(&r).contains("class=\"gap\""), "Cards marks the gap too");
        assert!(!table_html(&sample()).contains("class=\"gap\""), "no gap, no marker");
    }
    #[test] fn markdown_marks_the_gap() {
        assert_eq!(markdown_gap("| a | b |\n| --- | --- |\n| 1 | x |\n| 2 | y |\n", 1, 4_998, 2),
            "| a | b |\n| --- | --- |\n| 1 | x |\n| … 4,998 rows not loaded … |  |\n| 2 | y |\n");
    }
    fn sample() -> Rows {
        Rows { columns: vec![("n".into(), "BIGINT".into()), ("b, c".into(), "VARCHAR".into()), ("ok".into(), "BOOLEAN".into())],
            rows: vec![vec![Some("1".into()), Some("say \"hi\"\nnow".into()), Some("true".into())], vec![None, Some("<x>".into()), None]], total: 2, gap: None }
    }
    #[test] fn yaml_is_the_yaml_extensions_writer() { // Teague, 2026-11-11: link yaml, not a copy of its rules
        assert_eq!(yaml_copy_sql("duckeye_rows", "/c/it's.yaml", 5),
            "COPY (SELECT * FROM duckeye_rows LIMIT 5) TO '/c/it''s.yaml' (FORMAT yaml, LAYOUT sequence, STYLE block)");
    }
    #[test] fn columns_view_is_transposed() {
        let h = columns_html(&sample());
        assert_eq!(h.matches("<tr>").count(), 3, "one row per column: {h}");
        assert!(h.contains("b, c") && h.contains("&lt;x&gt;"), "{h}");
    }
    #[test] fn cards_view_has_one_card_per_record() {
        let h = cards_html(&sample());
        assert_eq!(h.matches("<div class=\"card\">").count(), 2, "{h}");
        assert!(h.contains(">b, c<small>") && h.contains("&lt;x&gt;") && !h.contains("<x>"), "{h}");
    }
    #[test] fn a_query_makes_duckeye_rows() { // phase 2f: the box holds a whole SELECT
        assert_eq!(query_sql("SELECT * FROM data WHERE level > 1").unwrap(),
            "CREATE OR REPLACE TEMP TABLE duckeye_rows AS (SELECT * FROM data WHERE level > 1\n)");
        assert_eq!(query_sql("SELECT 1;  ").unwrap(), "CREATE OR REPLACE TEMP TABLE duckeye_rows AS (SELECT 1\n)", "a trailing ; is fine");
        assert!(query_sql("SELECT 1; DROP VIEW data").is_err(), "one statement only");
        assert!(query_sql("SELECT ';' AS x").is_ok(), "a ; inside a string is text");
        assert!(query_sql("SELECT \"a;b\" FROM data").is_ok(), "a ; inside a quoted name is text");
        // Review of 379709d..b01456f (measured: a trailing -- comment swallowed the wrapper's ')').
        assert!(query_sql("SELECT 1 AS x -- note").unwrap().ends_with("-- note\n)"), "the ) is on its own line");
        assert!(query_sql("SELECT 1 /* ' */); DROP VIEW data; SELECT (1 /* ' */").is_err(), "a quote in a comment hides no ;");
        assert!(query_sql("SELECT $$;$$ AS a").is_ok(), "a ; in a $$ string is text");
        assert!(query_sql("SELECT 1 -- a;b").is_ok(), "a ; in a comment is text");
        assert!(query_sql("SELECT E'\\'';' AS a; DROP VIEW data").is_err(), "an E'' string with \\' ends where it ends");
    }
    #[test] fn the_views_name_the_table_for_people() {
        assert!(VIEWS_SQL.contains("TEMP VIEW data AS SELECT * FROM duckeye_data") && VIEWS_SQL.contains("TEMP VIEW doc AS SELECT * FROM duckeye_data"));
        assert!(columns_sql("duckeye_rows").contains("table_name = 'duckeye_rows'"));
    }
    #[test] fn headers_name_their_column() {
        let r = Rows { columns: vec![("it's".into(), "VARCHAR".into())], rows: vec![], total: 0, gap: None };
        assert!(table_html(&r).contains("<th data-col=\"it's\" title=\"VARCHAR\">"), "{}", table_html(&r));
        assert!(columns_html(&r).contains("<th data-col=\"it's\" title=\"VARCHAR\">"));
    }
    #[test] fn data_sql_reads_the_named_table() {
        assert!(rows_sql("duckeye_rows", 5).contains("FROM duckeye_rows"));
        assert!(json_sql("duckeye_rows", 5).contains("FROM duckeye_rows"));
        assert!(csv_sql("duckeye_rows", &["a".into()], 5).contains("FROM duckeye_rows"));
        assert!(count_sql("duckeye_rows").contains("FROM duckeye_rows"));
    }
    #[test] fn completions_hide_internals_and_quoted_twins() {
        let c = |t: &str| (t.to_string(), 14, "table_name".to_string());
        let got = keep_completions(vec![c("\"data\""), c("data "), c("duckeye_data"), c("duckeye_rows"), c("day "), c("Day")]);
        let names: Vec<_> = got.iter().map(|g| g.0.as_str()).collect();
        assert_eq!(names, ["\"data\"", "day ", "Day"], "a quoted twin and duckeye's tables go; case differs is kept");
        assert_eq!(keep_completions((0..50).map(|i| c(&format!("c{i}"))).collect()).len(), 30);
    }
    #[test] fn a_csv_that_is_not_utf8_retries_as_latin1() { // the FDIC banks list on the phone, 2026-11-11
        assert!(load_sql_encoding(Reader::Csv, "/c/a.csv", false, Some("latin-1")).unwrap().ends_with("read_csv('/c/a.csv', encoding = 'latin-1')"));
        assert!(needs_latin1("Invalid unicode (byte sequence mismatch) detected. This file is not utf-8 encoded."));
        assert!(!needs_latin1("CSV Error on Line: 2"));
    }
    #[test] fn type_tags_are_short() {
        for (ty, tag) in [("VARCHAR", "abc"), ("BIGINT", "123"), ("DOUBLE", "1.0"), ("DECIMAL(18,3)", "1.0"), ("BOOLEAN", "t/f"),
                          ("DATE", "date"), ("TIMESTAMP WITH TIME ZONE", "time"), ("MAP(VARCHAR, VARCHAR)", "{}"), ("INTEGER[]", "[]"), ("STRUCT(a INTEGER)", "{}")] {
            assert_eq!(type_tag(ty), tag, "{ty}");
        }
    }
    #[test] fn cards_stack_the_name_and_tag_above_the_value() {
        let h = cards_html(&sample());
        assert!(h.contains("<div class=\"field\"><span class=\"name\" data-col=\"b, c\" title=\"VARCHAR\">b, c<small>abc</small></span>"), "{h}");
    }
    #[test] fn glob_characters_in_a_path_name_themselves() { // B1: a[1].csv is a file, not the pattern for a1.csv
        assert_eq!(glob_literal("/c/a[1]*?.csv"), "/c/a[[]1][*][?].csv");
        assert_eq!(glob_literal("/c/it's {x}.csv"), "/c/it's {x}.csv");
        assert_eq!(glob_literal("/c/a\\[1].csv"), "/c/a\\[1].csv", "a backslash keeps the path as it is: the escape fails with one (measured)");
        assert_eq!(load_sql(Reader::Csv, "/c/a[1].csv", false).unwrap(), "CREATE OR REPLACE TEMP TABLE duckeye_data AS SELECT * FROM read_csv('/c/a[[]1].csv')");
        assert!(extract_sql("links", "/c/a*.html").ends_with("FROM read_text('/c/a[*].html')"));
        for r in [Reader::Markdown, Reader::Text, Reader::Docx, Reader::Odt, Reader::Epub, Reader::Rtf, Reader::Ipynb, Reader::Latex, Reader::Rst, Reader::Org, Reader::MediaWiki, Reader::Textile] {
            assert_eq!(reader_path(r, "/c/a[1]"), "/c/a[1]", "{r:?} takes its path literally (measured), so it is not escaped");
        }
        for r in [Reader::Html, Reader::Lines, Reader::Csv, Reader::Json, Reader::Parquet, Reader::Blocks] { assert_eq!(reader_path(r, "/c/a[1]"), "/c/a[[]1]", "{r:?}"); }
    }
    #[test] fn only_single_quoted_https_literals_count() { // #134: the confirm is for what the user typed as an address
        let q = "FROM read_csv(['https://a.test/1.csv', 'HTTPS://b.test/o''k']) -- 'https://comment.test'\n/* 'https://c.test' */ WHERE x = 'see https://d.test' AND y = 'http://e.test' AND z = 's3://f' AND \"https://ident.test\" = E'https://esc.test' AND w = $$'https://dollar.test'$$";
        let got = https_literals(q);
        assert_eq!(got.iter().map(|(_, u)| u.as_str()).collect::<Vec<_>>(), ["https://a.test/1.csv", "HTTPS://b.test/o'k"]);
        assert_eq!(&q[got[0].0.clone()], "'https://a.test/1.csv'");
    }

    #[test] fn only_a_literal_that_is_read_is_a_read_path() { // #136: data that looks like an address is data
        let reads = |q: &str| https_literals(q).iter().filter(|(at, _)| is_read_path(q, at)).map(|(_, u)| u.clone()).collect::<Vec<_>>();
        for q in ["'https://r'", "['https://r']", "read_csv('https://r')", "READ_PARQUET ( 'https://r' )", "read_json_auto(/* c */'https://r')",
            "parquet_scan('https://r')", "FROM 'https://r'", "SELECT * FROM t JOIN 'https://r' USING (a)", "FROM read_csv('x', delim = ','), 'https://r'",
            "SELECT * FROM (FROM 'https://r')"] {
            assert_eq!(reads(q), ["https://r"], "{q}");
        }
        assert_eq!(reads("read_csv(['https://a', 'https://b'], header = true)"), ["https://a", "https://b"]);
        for q in ["SELECT 'https://d' AS u", "SELECT a, 'https://d' FROM t", "FROM t WHERE x LIKE 'https://d'", "FROM t WHERE starts_with(x, 'https://d')",
            "FROM t WHERE x = 'https://d'", "FROM t WHERE x IN ('https://a', 'https://d')", "FROM t WHERE x IN ['https://d']",
            "FROM t WHERE x IS DISTINCT FROM 'https://d'", "FROM t ORDER BY a, 'https://d'", "SELECT lower('https://d')", "read_csv('x', nullstr = 'https://d')"] {
            assert!(reads(q).is_empty(), "{q}");
        }
    }

    #[test] fn a_typed_table_expression_becomes_a_query() { // Teague: a call such as read_parquet('…') in the address bar
        assert_eq!(sql_source("read_parquet('a.pq')").unwrap(), "SELECT * FROM read_parquet('a.pq')");
        assert_eq!(sql_source("  SELECT 1 AS x; ").unwrap(), "SELECT 1 AS x");
        assert_eq!(sql_source("FROM read_csv('a.csv') LIMIT 3").unwrap(), "FROM read_csv('a.csv') LIMIT 3");
        assert_eq!(sql_source("with t as (select 1) select * from t").unwrap(), "with t as (select 1) select * from t");
        assert!(sql_source("SELECT 1; DROP VIEW data").is_err());
        assert_eq!(copy_parquet_sql("SELECT 1", "/c/q.parquet"), "COPY (SELECT 1\n) TO '/c/q.parquet' (FORMAT parquet)");
    }
    #[test] fn block_shaped_results_are_documents() {
        assert!(is_block_shaped(&["kind", "element_type", "content", "level", "encoding", "attributes", "element_order"]));
        assert!(!is_block_shaped(&["kind", "content"]));
        assert_eq!(load_sql(Reader::Blocks, "/c/q.parquet", false).unwrap(), "CREATE OR REPLACE TEMP TABLE duckeye_data AS SELECT * FROM read_parquet('/c/q.parquet')");
    }
    #[test] fn extract_links_and_images_from_a_saved_page() { // Source mode's Extract (Teague, 2026-11-12)
        assert_eq!(extract_sql("links", "/c/p.html"), "SELECT unnest(html_extract_links(content), recursive := true) FROM read_text('/c/p.html')");
        assert_eq!(extract_sql("images", "/c/it's.html"), "SELECT unnest(html_extract_images(content), recursive := true) FROM read_text('/c/it''s.html')");
    }
    #[test] fn a_table_is_rebuilt_from_its_cells() {
        let sql = table_sql("/c/p.html", 1, &["n".into(), "it's".into(), "".into()]);
        assert!(sql.contains("max(cell_value) FILTER (WHERE column_index = 0) AS \"n\""), "{sql}");
        assert!(sql.contains("FILTER (WHERE column_index = 1) AS \"it's\""), "{sql}");
        assert!(sql.contains("FILTER (WHERE column_index = 2) AS \"column_3\""), "an empty header gets a name: {sql}");
        assert!(sql.contains("table_index = 1") && sql.contains("row_type = 'data'") && sql.contains("GROUP BY row_index ORDER BY row_index"), "{sql}");
    }
    #[test] fn plain_text_has_no_table() { assert_eq!(load_sql(Reader::Text, "/c/a.txt", false), None); }

    // Data › MD (Teague, 2026-11-12): "an agent-friendly data table, maybe with some caption".
    // Teague, 2026-11-12, on the phone: "in MD the domain isn't really useful. Should be the whole url
    // or at least the actual filename and what format was read".
    #[test] fn the_caption_names_the_whole_address_or_the_file() {
        assert_eq!(caption_source("koowee.org", Some("https://koowee.org/data/pond-sightings.parquet")), "https://koowee.org/data/pond-sightings.parquet");
        assert_eq!(caption_source("pond-sightings.csv", None), "pond-sightings.csv", "a shared file: its name, not the cache path");
        assert_eq!(caption_source("page.html", Some("file:///data/cache/page.html")), "page.html", "a local base URL is not an address");
    }
    #[test] fn the_caption_says_what_format_was_read() {
        let cols = [("n".to_string(), "BIGINT".to_string())];
        let c = markdown_caption("https://koowee.org/data/pond_sightings.parquet", "Parquet", 5, 120, &cols, "");
        assert!(c.starts_with("**https://koowee.org/data/pond\\_sightings.parquet** (read as Parquet): 5 of 120 rows, 1 columns.\n"), "{c}");
    }
    #[test] fn the_md_caption_says_what_the_table_is() {
        let cols = [("id".to_string(), "BIGINT".to_string()), ("city".to_string(), "VARCHAR".to_string())];
        let c = markdown_caption("taxi.duckdb › trips", "", 2, 1_200_000, &cols, "");
        assert_eq!(c, "**taxi.duckdb › trips**: 2 of 1,200,000 rows, 2 columns.\n\nColumns: `id` BIGINT, `city` VARCHAR\n\n");
        let c = markdown_caption("a.csv", "", 3, 3, &cols, "SELECT * FROM data WHERE id > 1");
        assert!(c.starts_with("**a.csv**: 3 rows, 2 columns.\n"), "all rows: no 'of': {c}");
        assert!(c.contains("Query:\n\n```sql\nSELECT * FROM data WHERE id > 1\n```\n\n"), "{c}");
    }
    #[test] fn the_md_caption_escapes_markdown_in_names() {
        let cols = [("a|b`c".to_string(), "VARCHAR".to_string())];
        let c = markdown_caption("x*y", "", 1, 1, &cols, "");
        assert!(c.contains("**x\\*y**") && c.contains("``a|b`c``"), "{c}");
    }
    // The row limit in ☰ (Teague, 2026-11-12): 100 to 100,000; anything else is refused.
    #[test] fn the_row_limit_is_one_of_four() {
        assert_eq!(row_limit(1000), Ok(1000));
        assert_eq!(row_limit(100_000), Ok(100_000));
        assert_eq!(row_limit(0), Ok(NO_LIMIT), "0 is No limit (Teague: \"make it optional\")");
        assert!(row_limit(1_000_000).is_err() && row_limit(250).is_err());
    }

    #[test] fn source_lines_load_through_read_lines() {
        assert_eq!(load_sql(Reader::Lines, "/c/it's.py", false).unwrap(),
            "CREATE OR REPLACE TEMP TABLE duckeye_data AS SELECT line_number AS line, rtrim(content, chr(13) || chr(10)) AS content FROM read_lines('/c/it''s.py')");
    }
}
