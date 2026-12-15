//! Which DuckDB reader handles a share.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reader {
    Html,
    Markdown,
    Text,
    /// Source code (Teague, 2026-11-12): a lined reader. Doc shows numbered, ruled, unwrapped
    /// lines; Data reads it with read_lines (engine p6), one row per line.
    Lines,
    /// Data files (phase 2d): duckeye reads them with read_csv, read_json, read_parquet.
    Csv,
    Json,
    Parquet,
    /// A typed table expression whose rows are duck_blocks (phase 2j), saved as parquet: it
    /// opens as a document (Doc renders the rows) and as data.
    Blocks,
    /// panduck's formats (phase 3), each read by its read_<format>_blocks.
    Docx,
    Odt,
    Epub,
    Rtf,
    Ipynb,
    Latex,
    Rst,
    Org,
    MediaWiki,
    Textile,
}

impl Reader {
    /// A data file: it opens in Data mode and has no document view.
    pub fn is_data(self) -> bool {
        matches!(self, Reader::Csv | Reader::Json | Reader::Parquet)
    }
    /// A document: it has Doc (rendered blocks) and Data (its blocks as rows).
    pub fn is_document(self) -> bool {
        table_for(self).is_some() || self == Reader::Blocks
    }
    /// Each reader's name ("Parsed as" and About), file extension, MIME type and parser.
    pub fn info(self) -> (&'static str, &'static str, &'static str, &'static str) {
        use Reader::*;
        match self {
            Html => ("html", "html", "text/html", "read_html_blocks (webbed)"),
            Markdown => ("markdown", "md", "text/markdown", "read_markdown_blocks (markdown)"),
            Text => ("text", "txt", "text/plain", "none: plain text"),
            Lines => ("lines", "txt", "text/plain", "read_lines (read_lines)"),
            Csv => ("csv", "csv", "text/csv", "read_csv (core)"),
            Json => ("json", "json", "application/json", "read_json (json)"),
            Parquet => ("parquet", "parquet", "application/vnd.apache.parquet", "read_parquet (parquet)"),
            Blocks => ("blocks", "parquet", "application/vnd.apache.parquet", "a typed expression's blocks (saved as parquet)"),
            Docx => ("docx", "docx", "application/vnd.openxmlformats-officedocument.wordprocessingml.document", "read_docx_blocks (panduck)"),
            Odt => ("odt", "odt", "application/vnd.oasis.opendocument.text", "read_odt_blocks (panduck)"),
            Epub => ("epub", "epub", "application/epub+zip", "read_epub_blocks (panduck)"),
            Rtf => ("rtf", "rtf", "application/rtf", "read_rtf_blocks (panduck)"),
            Ipynb => ("ipynb", "ipynb", "application/x-ipynb+json", "read_ipynb_blocks (panduck), cells expanded"),
            Latex => ("latex", "tex", "application/x-tex", "read_latex_blocks (panduck)"),
            Rst => ("rst", "rst", "text/x-rst", "read_rst_blocks (panduck)"),
            Org => ("org", "org", "text/org", "read_org_blocks (panduck)"),
            MediaWiki => ("mediawiki", "wiki", "text/x-wiki", "read_mediawiki_blocks (panduck)"),
            Textile => ("textile", "textile", "text/x-textile", "read_textile_blocks (panduck)"),
        }
    }
    /// The reader whose name is `name` ("Parsed as").
    pub fn named(name: &str) -> Option<Reader> {
        use Reader::*;
        [Html, Markdown, Text, Lines, Csv, Json, Parquet, Blocks, Docx, Odt, Epub, Rtf, Ipynb, Latex, Rst, Org, MediaWiki, Textile]
            .into_iter().find(|r| r.info().0 == name)
    }

    /// A zip archive, not text: 🦆 Text shows a note, not its bytes.
    pub fn is_binary(self) -> bool {
        matches!(self, Reader::Parquet | Reader::Blocks | Reader::Docx | Reader::Odt | Reader::Epub)
    }
}

/// The largest page or file duckeye opens. It stops an endless download, not a real document.
pub const MAX_BYTES: u64 = 256 * 1024 * 1024;

// TEMPORARY: replaced by duckeye_formats (SQL-core design, phase 5)
const BY_MIME: &[(&str, Reader)] = &[
    ("text/html", Reader::Html),
    ("text/markdown", Reader::Markdown),
    ("text/x-markdown", Reader::Markdown),
    ("text/plain", Reader::Text),
    ("text/csv", Reader::Csv),
    ("text/tab-separated-values", Reader::Csv),
    ("application/json", Reader::Json),
    ("application/x-ndjson", Reader::Json),
    ("application/jsonl", Reader::Json),
    ("application/vnd.apache.parquet", Reader::Parquet),
    ("application/x-parquet", Reader::Parquet),
    ("application/vnd.openxmlformats-officedocument.wordprocessingml.document", Reader::Docx),
    ("application/vnd.oasis.opendocument.text", Reader::Odt),
    ("application/epub+zip", Reader::Epub),
    ("application/rtf", Reader::Rtf),
    ("text/rtf", Reader::Rtf),
    ("application/x-ipynb+json", Reader::Ipynb),
    ("application/x-tex", Reader::Latex),
    ("application/x-latex", Reader::Latex),
    ("text/x-tex", Reader::Latex),
    ("text/x-rst", Reader::Rst),
    ("text/org", Reader::Org),
    ("text/x-org", Reader::Org),
];
// TEMPORARY: replaced by duckeye_formats (SQL-core design, phase 5)
const BY_SUFFIX: &[(&str, Reader)] = &[
    (".html", Reader::Html),
    (".htm", Reader::Html),
    (".md", Reader::Markdown),
    (".markdown", Reader::Markdown),
    (".txt", Reader::Text),
    (".csv", Reader::Csv),
    (".tsv", Reader::Csv),
    (".json", Reader::Json),
    (".jsonl", Reader::Json),
    (".ndjson", Reader::Json),
    (".parquet", Reader::Parquet),
    (".pq", Reader::Parquet),
    (".docx", Reader::Docx),
    (".odt", Reader::Odt),
    (".epub", Reader::Epub),
    (".rtf", Reader::Rtf),
    (".ipynb", Reader::Ipynb),
    (".tex", Reader::Latex),
    (".latex", Reader::Latex),
    (".rst", Reader::Rst),
    (".org", Reader::Org),
    (".wiki", Reader::MediaWiki),
    (".mediawiki", Reader::MediaWiki),
    (".textile", Reader::Textile),
];

/// Source files, by suffix, with the language a fenced code block names (the lined reader).
const CODE_SUFFIXES: &[(&str, &str)] = &[
    (".py", "python"), (".pyi", "python"), (".rs", "rust"), (".js", "javascript"), (".mjs", "javascript"), (".cjs", "javascript"),
    (".ts", "typescript"), (".tsx", "tsx"), (".jsx", "jsx"), (".go", "go"), (".java", "java"), (".kt", "kotlin"), (".kts", "kotlin"),
    (".c", "c"), (".h", "c"), (".cc", "cpp"), (".cpp", "cpp"), (".cxx", "cpp"), (".hpp", "cpp"), (".hh", "cpp"), (".cs", "csharp"),
    (".sh", "bash"), (".bash", "bash"), (".zsh", "zsh"), (".fish", "fish"), (".sql", "sql"), (".swift", "swift"), (".rb", "ruby"),
    (".lua", "lua"), (".php", "php"), (".pl", "perl"), (".r", "r"), (".scala", "scala"), (".dart", "dart"), (".zig", "zig"),
    (".hs", "haskell"), (".ex", "elixir"), (".exs", "elixir"), (".erl", "erlang"), (".clj", "clojure"), (".el", "elisp"),
    (".vim", "vim"), (".mk", "make"), (".cmake", "cmake"), (".gradle", "groovy"), (".groovy", "groovy"), (".toml", "toml"),
    (".ini", "ini"), (".cfg", "ini"), (".conf", "conf"), (".diff", "diff"), (".patch", "diff"), (".css", "css"), (".scss", "scss"),
    (".xml", "xml"), (".proto", "protobuf"), (".tf", "hcl"), (".hcl", "hcl"), (".nix", "nix"), (".yml", "yaml"), (".yaml", "yaml"),
    // Not code, but read the same way: numbered lines, which the log summary links into (#24).
    (".log", "log"),
];
/// Source code by type: any text/x-* that no reader names, and these.
const CODE_MIMES: &[&str] = &["application/javascript", "application/x-javascript", "application/typescript", "application/sql",
    "application/x-sh", "application/x-shellscript", "application/x-python", "application/x-python-code", "application/x-httpd-php",
    "application/x-perl", "application/x-ruby", "application/xml", "application/toml", "application/x-yaml", "application/yaml"];
/// Every MIME type some reader or source handles, for the manifest's Share and Open with filters
/// (Teague, 2026-11-12: "register duckeye as a handler for our mimetypes and extensions").
pub fn registered_mimes() -> Vec<&'static str> {
    BY_MIME.iter().map(|(m, _)| *m).chain(CODE_MIMES.iter().copied()).chain(crate::source::DB_MIMES.iter().copied()).collect()
}
/// Every file suffix some reader or source handles, for the manifest's Open with by extension.
pub fn registered_suffixes() -> Vec<&'static str> {
    BY_SUFFIX.iter().map(|(s, _)| *s).chain(CODE_SUFFIXES.iter().map(|(s, _)| *s)).chain(crate::source::DB_SUFFIXES.iter().copied()).collect()
}
fn is_code_mime(m: &str) -> bool { m.starts_with("text/x-") || CODE_MIMES.contains(&m) }

/// The language of a source file, by suffix ("" when unknown): a fenced block's info string.
pub fn language_of(name: &str) -> &'static str {
    let name = name.to_ascii_lowercase();
    CODE_SUFFIXES.iter().find(|(s, _)| name.ends_with(s)).map(|(_, l)| *l).unwrap_or("")
}

/// A URL's path alone: no scheme, host, port, query or fragment. A host's ".org" or ".md" is not
/// a file suffix (Teague, 2026-11-18: wikipedia.org was read as Org). "" when the URL has no path.
pub fn url_path(url: &str) -> &str {
    let url = url.split(['?', '#']).next().unwrap_or(url);
    match url.split_once("://") {
        Some((_, rest)) => rest.find('/').map_or("", |i| &rest[i..]),
        None => url,
    }
}

/// The reader for a copy duckeye saved: by the copy's own name first. A fetched page's copy is
/// named for its reader (cache_ext), while the page itself is named by its host, and a host's
/// ".org" is not a suffix. A copy without a suffix falls back to the name it was shared with.
pub fn reader_for_saved_copy(path: &str, name: &str) -> Option<Reader> {
    reader_for(None, Some(path)).or_else(|| reader_for(None, Some(name)))
}

/// The language of a source file at a URL: its path's suffix.
pub fn language_of_url(url: &str) -> &'static str {
    language_of(url_path(url))
}

/// The suffix of a fetched file's cache copy: the reader's own, except that a source file keeps its
/// URL's code suffix (sitting_duck's read_ast reads only a file named for its language: #23).
pub fn cache_ext(reader: Reader, url: &str) -> String {
    if reader == Reader::Lines {
        let path = url_path(url).to_ascii_lowercase();
        if let Some((s, _)) = CODE_SUFFIXES.iter().find(|(s, _)| path.ends_with(s)) { return s.trim_start_matches('.').to_string(); }
    }
    reader.info().1.to_string()
}

pub(crate) fn essence(content_type: &str) -> String {
    content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase()
}

fn by_suffix(name: &str) -> Option<Reader> {
    let name = name.to_ascii_lowercase();
    BY_SUFFIX.iter().find(|(s, _)| name.ends_with(s)).map(|(_, r)| *r)
        .or_else(|| CODE_SUFFIXES.iter().any(|(s, _)| name.ends_with(s)).then_some(Reader::Lines))
}

/// The reader for a shared file: its MIME type first, then its name's suffix.
/// `application/octet-stream` says nothing, so it counts as no MIME type. `text/plain` is
/// weak: Android's Files and many servers label markdown as text/plain, so a suffix that
/// names another reader wins over it.
pub fn reader_for(mime: Option<&str>, name: Option<&str>) -> Option<Reader> {
    let by_mime = mime
        .map(essence)
        .and_then(|m| BY_MIME.iter().find(|(k, _)| *k == m).map(|(_, r)| *r));
    let by_name = name.and_then(by_suffix);
    let code = mime.map(essence).is_some_and(|m| is_code_mime(&m));
    match by_mime {
        Some(Reader::Text) => by_name.or(Some(Reader::Text)),
        Some(r) => Some(r),
        None => by_name.or(code.then_some(Reader::Lines)),
    }
}

/// The reader for a fetched page: its `Content-Type`, with `text/plain` weak against the
/// URL path's suffix (raw.githubusercontent.com serves README.md as text/plain). With no
/// `Content-Type` (koowee.org's guard.md, 0.2.0 S1), the suffix chooses, else HTML. A header that
/// says nothing (empty, or `application/octet-stream`, as in `reader_for`) counts as none (#100).
pub fn reader_for_page(content_type: Option<&str>, url: &str) -> Result<Reader, String> {
    let content_type = content_type.filter(|c| !matches!(essence(c).as_str(), "" | "application/octet-stream"));
    let Some(content_type) = content_type else {
        return Ok(by_suffix(url_path(url)).unwrap_or(Reader::Html));
    };
    let r = reader_for_content_type(content_type)?;
    if r != Reader::Text {
        return Ok(r);
    }
    Ok(by_suffix(url_path(url)).unwrap_or(Reader::Text))
}

/// The reader for a fetched page, from its `Content-Type` header.
pub fn reader_for_content_type(content_type: &str) -> Result<Reader, String> {
    let m = essence(content_type);
    BY_MIME
        .iter()
        .find(|(k, _)| *k == m)
        .map(|(_, r)| *r)
        .or(is_code_mime(&m).then_some(Reader::Lines))
        .ok_or_else(|| format!("duckeye can't read {m} yet"))
}

/// Refuses more than MAX_BYTES. A copy or download that stopped at MAX_BYTES + 1 bytes
/// does not know the real size, so its message says "more than".
/// Checks a file duckeye saved earlier (a shared copy or a browser-view page) before it is
/// opened again, and marks it the newest: the Kotlin pruning keeps the newest files, so the
/// page on screen survives it. "gone:" tells the page the copy was pruned.
pub fn open_saved_copy(path: &str, name: &str) -> Result<(), String> {
    let file = match std::fs::File::options().write(true).open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!("gone: the saved copy of {name} is no longer on this phone. Share or open it again."))
        }
        Err(e) => return Err(e.to_string()),
    };
    check_size(file.metadata().map_err(|e| e.to_string())?.len())?;
    let _ = file.set_modified(std::time::SystemTime::now()); // best effort: pruning order only
    Ok(())
}

pub fn check_size(len: u64) -> Result<(), String> {
    if len <= MAX_BYTES {
        Ok(())
    } else if len == MAX_BYTES + 1 {
        Err(format!("this is more than {} MiB; duckeye opens at most {} MiB", MAX_BYTES / (1024 * 1024), MAX_BYTES / (1024 * 1024)))
    } else {
        Err(format!(
            "this is {:.1} MiB; duckeye opens at most {} MiB",
            len as f64 / (1024.0 * 1024.0),
            MAX_BYTES / (1024 * 1024)
        ))
    }
}

/// What the view shows. Each one is a duckeye output type (`duckeye -t html|text|md`),
/// except RenderedMarkdown (the markdown parsed again, shown as HTML) and Source (the bytes
/// as fetched or shared, shown as text).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Output {
    Html,
    Text,
    Markdown,
    RenderedMarkdown,
    Source,
    /// pandoc's JSON AST (phase 3 export): the desktop's pandoc writes DOCX, ODT, LaTeX from it.
    Pandoc,
    /// The document's duck_blocks as a JSON array (`duckeye -t blocks`), for export beside
    /// Pandoc (Teague, 2026-12-02: "an export mode for panduck json as well as pandoc").
    Blocks,
}

/// The blocks, as duckeye builds its `doc`: in reading mode, through panduck's doc_reader_blocks.
pub(crate) fn blocks_from(table: &str, reading: bool) -> String {
    let list = block_list(table);
    if reading {
        // duckeye's own reading-mode SQL (the `if [[ -n $reader ]]` block of the script, since
        // duckeye 3d98bec): panduck's doc_reader_blocks chooses which blocks stay, by list
        // position, and list_select takes them unchanged and in order. Needs panduck v0.10.0+.
        format!("(WITH __read AS MATERIALIZED (SELECT {list} AS blocks FROM {table}(?) b) \
SELECT list_select((SELECT blocks FROM __read), coalesce(list(element_order ORDER BY element_order), [])) AS blocks \
FROM doc_reader_blocks((SELECT list_transform(blocks, lambda b, i: struct_update(b, element_order := i::INTEGER)) FROM __read)))")
    } else {
        format!("(SELECT {list} AS blocks FROM {table}(?) b)")
    }
}

/// The block list a reader's rows make. A notebook's markdown cells come raw from
/// read_ipynb_blocks (it takes no expand option in panduck 0.9.0); panduck_expand_embedded
/// parses them into blocks.
fn block_list(table: &str) -> &'static str {
    if table == "read_ipynb_blocks" { "panduck_expand_embedded(list(b))" } else { "list(b)" }
}

pub(crate) fn table_for(reader: Reader) -> Option<&'static str> {
    match reader {
        Reader::Html => Some("read_html_blocks"),
        Reader::Markdown => Some("read_markdown_blocks"),
        Reader::Docx => Some("read_docx_blocks"),
        Reader::Odt => Some("read_odt_blocks"),
        Reader::Epub => Some("read_epub_blocks"),
        Reader::Rtf => Some("read_rtf_blocks"),
        Reader::Ipynb => Some("read_ipynb_blocks"),
        Reader::Latex => Some("read_latex_blocks"),
        Reader::Rst => Some("read_rst_blocks"),
        Reader::Org => Some("read_org_blocks"),
        Reader::MediaWiki => Some("read_mediawiki_blocks"),
        Reader::Textile => Some("read_textile_blocks"),
        _ => None,
    }
}

/// The Contents: duckeye -T --json, a JSON array of {title, level, indent, element_order},
/// or NULL when the document has no headings.
pub fn toc_sql(reader: Reader, reading: bool) -> Option<String> {
    let doc = blocks_from(table_for(reader)?, reading);
    // A first heading that repeats the next one (pandoc's EPUB title page, then the chapter's own
    // h1) is listed once (Teague's screenshot pass, 2026-11-12). A deviation from duckeye -T,
    // which lists both; the page itself keeps both.
    Some(format!(
        "WITH doc AS MATERIALIZED {doc}, t0 AS (SELECT r.* FROM doc, duck_blocks_toc_rows(doc.blocks) r), \
         t AS (SELECT * FROM (SELECT *, row_number() OVER w AS n, lead(title) OVER w AS next_title, lead(level) OVER w AS next_level \
               FROM t0 WINDOW w AS (ORDER BY element_order)) WHERE NOT (n = 1 AND title = next_title AND level = next_level)) \
         SELECT to_json(list(struct_pack(title := t.title, level := t.level, indent := t.indent, element_order := t.element_order) ORDER BY t.element_order))::VARCHAR \
         FROM t HAVING count(*) > 0"
    ))
}

/// A source file's Contents (#23, free): its named classes and functions from sitting_duck's
/// read_ast, as duckeye's outline picks them (is_definition, is_construct, a name), each nested
/// under the definitions that contain it, with the line it starts on. One `?`: the file's path.
/// `language` is language_of's name for the file: a cache copy's name need not keep its suffix,
/// so read_ast is told. None for a language engine p7 has no grammar for.
pub fn code_toc_sql(language: &str) -> Option<String> {
    const P7_GRAMMARS: &[&str] = &["bash", "c", "cpp", "go", "java", "javascript", "python", "rust", "sql", "typescript"];
    if !P7_GRAMMARS.contains(&language) { return None; }
    Some(format!("{} SELECT to_json(list(struct_pack(title := name || CASE WHEN callable THEN '()' ELSE '' END, \
            level := nest + 1, indent := nest, line := start_line) ORDER BY start_line, node_id))::VARCHAR FROM n WHERE nest <= {} HAVING count(*) > 0",
        crate::classes::definitions_cte(language), crate::classes::MAX_NEST))
}

/// The SQL that renders a file: one `?` parameter (the path), one VARCHAR result.
/// The expressions are duckeye's `emit()` writers (duckeye script, `case $out_fmt`).
/// None for plain text (it has no DuckDB reader here) and for Source: the view shows the
/// file's bytes as they are.
pub fn render_sql(reader: Reader, output: Output, reading: bool) -> Option<String> {
    render_sql_capped(reader, output, reading, None)
}

/// A document's first blocks (Teague, 2026-11-12: "limit to 100K"); a ⋮ after them loads more.
pub const DOC_CAP: usize = 100_000;

/// render_sql on at most `cap` blocks; None is every block. A document under the cap renders
/// byte for byte as render_sql does.
pub fn render_sql_capped(reader: Reader, output: Output, reading: bool, cap: Option<usize>) -> Option<String> {
    let table = table_for(reader)?;
    if output == Output::Source {
        return None;
    }
    let expr = match output {
        Output::Html => "duck_blocks_to_html(list(b))::VARCHAR",
        Output::Text => "duck_blocks_to_text(list(b))",
        Output::Markdown => "duck_blocks_to_md(list(b))",
        Output::RenderedMarkdown => {
            "duck_blocks_to_html(parse_markdown_to_duck_blocks(duck_blocks_to_md(list(b))))::VARCHAR"
        }
        Output::Pandoc => "panduck_blocks_to_pandoc_json(list(b))",
        Output::Blocks => "to_json(list(b))::VARCHAR",
        Output::Source => unreachable!("Source has no SQL"),
    };
    let cut = |list: &str| match cap { Some(n) => format!("list_slice({list}, 1, {n})"), None => list.to_string() };
    if !reading {
        let expr = expr.replace("list(b)", &cut(block_list(table)));
        return Some(format!("SELECT {expr} FROM {table}(?) b")); // unchanged since phase 2, but a notebook's cells
    }
    Some(format!("SELECT {} FROM {}", expr.replace("list(b)", &cut("blocks")), blocks_from(table, true)))
}

/// render_sql_capped with a second column: the document's whole block count, from the same scan,
/// so a cut document is read once.
pub fn render_and_count_sql(reader: Reader, output: Output, reading: bool, cap: usize) -> Option<String> {
    let table = table_for(reader)?;
    let list = if reading { "blocks" } else { block_list(table) };
    let sql = render_sql_capped(reader, output, reading, Some(cap))?;
    let at = sql.find(" FROM ")?;
    Some(format!("{}, len({list}) AS duckeye_blocks{}", &sql[..at], &sql[at..]))
}

/// How many blocks the document has (the note under a cut document says how many are left).
pub fn block_count_sql(reader: Reader, reading: bool) -> Option<String> {
    Some(format!("SELECT len(blocks) FROM {}", blocks_from(table_for(reader)?, reading)))
}

/// Doc mode under a query (phase 2f): the rows of duckeye_rows, rebuilt as duck_blocks in the
/// query's order, rendered as `output`. A query that drops a block column fails to bind; the
/// page says to use Data mode for that.
pub fn doc_query_sql(output: Output) -> Option<String> {
    let expr = match output {
        Output::Html => "duck_blocks_to_html(blocks)::VARCHAR",
        Output::Text => "duck_blocks_to_text(blocks)",
        Output::Markdown => "duck_blocks_to_md(blocks)",
        Output::RenderedMarkdown => "duck_blocks_to_html(parse_markdown_to_duck_blocks(duck_blocks_to_md(blocks)))::VARCHAR",
        Output::Pandoc => "panduck_blocks_to_pandoc_json(blocks)",
        Output::Blocks => "to_json(blocks)::VARCHAR",
        Output::Source => return None,
    };
    Some(format!(
        "SELECT {expr} FROM (SELECT coalesce(list(struct_pack(kind := q.kind, element_type := q.element_type, content := q.content, \
         level := q.level, encoding := q.encoding, attributes := q.attributes, element_order := q.element_order) ORDER BY q.r), []) AS blocks \
         FROM (SELECT row_number() OVER () AS r, * FROM duckeye_rows) q)"
    ))
}

/// Text and markdown source are shown as preformatted text, not as HTML.
pub fn is_preformatted(output: Output) -> bool {
    matches!(output, Output::Text | Output::Markdown | Output::Source | Output::Pandoc | Output::Blocks)
}

/// The total unpacked size a zip archive claims, from its central directory (security
/// review, 2026-11-12: a 1 MB .docx that unpacks to 1 GB took panduck to 2.1 GB of memory,
/// measured). Refuses zip64, which a bomb needs past 4 GB and a phone document does not.
/// The sizes are claims, but panduck's zip reader (miniz) holds the stream to them: a 1 GB
/// bomb whose headers claim 2,000 bytes failed in 0.13 s at 43 MB (x86 engine p4, measured
/// 2026-11-12), so understating does not get past this check.
pub fn zip_unpacked_size(bytes: &[u8]) -> Result<u64, String> {
    let u16_at = |i: usize| bytes.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u64);
    let u32_at = |i: usize| bytes.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64);
    // The end-of-central-directory record: its signature, searched from the end (a comment
    // of up to 64 KiB may follow it).
    let floor = bytes.len().saturating_sub(22 + 65535);
    let eocd = (floor..bytes.len().saturating_sub(21)).rev()
        .find(|&i| u32_at(i) == Some(0x06054b50)).ok_or("not a zip archive")?;
    let entries = u16_at(eocd + 10).ok_or("not a zip archive")?;
    let mut at = u32_at(eocd + 16).ok_or("not a zip archive")? as usize;
    if entries == 0xFFFF || at as u64 == 0xFFFF_FFFF { return Err("a zip64 archive: duckeye reads only ordinary zips".into()); }
    let mut total = 0u64;
    for _ in 0..entries {
        if u32_at(at) != Some(0x02014b50) { return Err("a damaged zip archive".into()); }
        let size = u32_at(at + 24).ok_or("a damaged zip archive")?;
        if size == 0xFFFF_FFFF { return Err("a zip64 archive: duckeye reads only ordinary zips".into()); }
        total += size;
        let (n, x, c) = (u16_at(at + 28), u16_at(at + 30), u16_at(at + 32));
        at += 46 + (n.ok_or("a damaged zip archive")? + x.ok_or("a damaged zip archive")? + c.ok_or("a damaged zip archive")?) as usize;
    }
    Ok(total)
}

/// Refuses a zip whose parts unpack to more than MAX_BYTES; `ext` names it in the message.
pub fn check_unpacked(bytes: &[u8], ext: &str) -> Result<(), String> {
    let total = zip_unpacked_size(bytes)?;
    if total > MAX_BYTES {
        return Err(format!("this .{ext} unpacks to {} MiB; duckeye opens at most {} MiB", total >> 20, MAX_BYTES >> 20));
    }
    Ok(())
}

/// Refuses a docx, odt or epub whose parts unpack to more than MAX_BYTES.
pub fn check_archive(reader: Reader, path: &str) -> Result<(), String> {
    if !matches!(reader, Reader::Docx | Reader::Odt | Reader::Epub) { return Ok(()); }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    check_unpacked(&bytes, reader.info().1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] fn file_reader_from_mime_then_suffix() {
        assert_eq!(reader_for(Some("text/html"), None), Some(Reader::Html));
        assert_eq!(reader_for(Some("application/octet-stream"), Some("notes.md")), Some(Reader::Markdown));
        assert_eq!(reader_for(None, Some("README.markdown")), Some(Reader::Markdown));
        assert_eq!(reader_for(Some("text/plain"), Some("a.txt")), Some(Reader::Text));
        assert_eq!(reader_for(Some("application/zip"), Some("a.zip")), None);
    }
    #[test] fn content_type_with_charset() {
        assert_eq!(reader_for_content_type("text/html; charset=ISO-8859-1"), Ok(Reader::Html));
    }
    #[test] fn content_type_pdf_is_unsupported() {
        assert_eq!(reader_for_content_type("application/pdf"), Err("duckeye can't read application/pdf yet".into()));
    }
    #[test] fn text_plain_with_md_name_is_markdown() { // Files labels .md as text/plain (review #4)
        assert_eq!(reader_for(Some("text/plain"), Some("notes.md")), Some(Reader::Markdown));
        assert_eq!(reader_for(Some("text/plain"), Some("notes.txt")), Some(Reader::Text));
        assert_eq!(reader_for(Some("text/plain"), None), Some(Reader::Text));
    }
    #[test] fn raw_markdown_page_is_markdown() { // raw.githubusercontent.com serves .md as text/plain
        assert_eq!(reader_for_page(Some("text/plain; charset=utf-8"), "https://raw.githubusercontent.com/o/r/main/README.md"), Ok(Reader::Markdown));
        assert_eq!(reader_for_page(Some("text/html"), "https://e.com/a.md"), Ok(Reader::Html));
        assert_eq!(reader_for_page(Some("text/plain"), "https://e.com/notes"), Ok(Reader::Text));
    }
    /// #100: a header that is present but says nothing (empty, blank, octet-stream) is no type,
    /// as it is for a shared file (reader_for): the URL path's suffix chooses, else HTML.
    #[test] fn an_empty_or_octet_stream_content_type_is_no_type() {
        for ct in ["", "   ", "application/octet-stream", "Application/Octet-Stream; charset=binary"] {
            assert_eq!(reader_for_page(Some(ct), "https://e.com/a.md"), Ok(Reader::Markdown), "{ct:?}");
            assert_eq!(reader_for_page(Some(ct), "https://e.com/data/a.csv?x=1"), Ok(Reader::Csv), "{ct:?}");
            assert_eq!(reader_for_page(Some(ct), "https://e.com/notes"), Ok(Reader::Html), "{ct:?}");
        }
        // A type that names a reader the app lacks stays an error: only "says nothing" is no type.
        assert!(reader_for_page(Some("application/pdf"), "https://e.com/a.md").is_err());
    }
    #[test] fn no_content_type_reads_the_path_suffix() { // 0.2.0 phone run S1: guard.md came with no Content-Type
        // A page with no Content-Type header: its URL path's suffix chooses the reader.
        assert_eq!(reader_for_page(None, "https://koowee.org/duckeye/checks/guard.md"), Ok(Reader::Markdown));
        assert_eq!(reader_for_page(None, "https://e.com/data/a.csv?x=1"), Ok(Reader::Csv));
        // No suffix, an unknown suffix, or a suffix only in the host: HTML, as before.
        assert_eq!(reader_for_page(None, "https://e.com/notes"), Ok(Reader::Html));
        assert_eq!(reader_for_page(None, "https://e.com/a.zzz"), Ok(Reader::Html));
        assert_eq!(reader_for_page(None, "https://obsidian.md/"), Ok(Reader::Html));
        // A header that is present still wins, unless it is text/plain.
        assert_eq!(reader_for_page(Some("text/html"), "https://e.com/a.md"), Ok(Reader::Html));
    }
    #[test] fn a_host_is_not_a_file_suffix() { // Teague, 2026-11-18: wikipedia.org was read as an Org file
        // Only the URL's path names a file: a host's .org, .md or .sh says nothing about the page.
        assert_eq!(reader_for_page(Some("text/plain"), "https://wikipedia.org"), Ok(Reader::Text));
        assert_eq!(reader_for_page(Some("text/plain"), "https://www.wikipedia.org/"), Ok(Reader::Text));
        assert_eq!(reader_for_page(Some("text/plain"), "https://obsidian.md?x=1"), Ok(Reader::Text));
        assert_eq!(reader_for_page(Some("text/plain"), "https://get.example.sh#top"), Ok(Reader::Text));
        assert_eq!(reader_for_page(Some("text/plain"), "https://user@notes.org:8443"), Ok(Reader::Text));
        // A path's suffix still counts, with or without a port, query or fragment.
        assert_eq!(reader_for_page(Some("text/plain"), "https://wikipedia.org/notes.org"), Ok(Reader::Org));
        assert_eq!(reader_for_page(Some("text/plain"), "https://e.org:8443/a/README.md?raw=1#x"), Ok(Reader::Markdown));
        assert_eq!(language_of_url("https://get.example.py"), "");
        assert_eq!(language_of_url("https://e.org/src/main.py?x"), "python");
    }
    #[test] fn a_saved_page_is_read_by_its_copy_not_its_host() { // lib.rs: a page's table, picked from Recent
        // A fetched page is named by its host; its saved copy is named for its reader by cache_ext.
        assert_eq!(reader_for_saved_copy("/c/fetched/page-3.html", "www.wikipedia.org"), Some(Reader::Html));
        assert_eq!(reader_for_saved_copy("/c/browser/1.html", "obsidian.md"), Some(Reader::Html));
        // A shared file keeps its own name, and a copy without a suffix falls back to it.
        assert_eq!(reader_for_saved_copy("/c/shared/notes.org", "notes.org"), Some(Reader::Org));
        assert_eq!(reader_for_saved_copy("/c/shared/17", "notes.md"), Some(Reader::Markdown));
        assert!(reader_for_page(Some("application/pdf"), "https://e.com/a.pdf").is_err());
    }
    #[test] fn truncated_input_says_more_than() { // a capped copy is MAX_BYTES + 1 long (review #3)
        let e = check_size(MAX_BYTES + 1).unwrap_err();
        assert!(e.contains("more than 256 MiB") && !e.contains("256.0"), "{e}");
        let e = check_size(300 * 1024 * 1024).unwrap_err();
        assert!(e.contains("300.0 MiB"), "{e}");
    }
    #[test] fn data_files_by_suffix_and_mime() { // phase 2d
        assert_eq!(reader_for(None, Some("a.csv")), Some(Reader::Csv));
        assert_eq!(reader_for(None, Some("a.TSV")), Some(Reader::Csv));
        assert_eq!(reader_for(Some("text/plain"), Some("a.csv")), Some(Reader::Csv));
        assert_eq!(reader_for(Some("text/csv"), None), Some(Reader::Csv));
        assert_eq!(reader_for(None, Some("a.jsonl")), Some(Reader::Json));
        assert_eq!(reader_for(Some("application/json"), Some("x")), Some(Reader::Json));
        assert_eq!(reader_for(None, Some("a.parquet")), Some(Reader::Parquet));
        assert_eq!(reader_for(Some("application/vnd.apache.parquet"), None), Some(Reader::Parquet));
        assert_eq!(reader_for_page(Some("application/json; charset=utf-8"), "https://e.com/api"), Ok(Reader::Json));
        assert!(Reader::Csv.is_data() && !Reader::Html.is_data());
    }
    #[test] fn data_readers_have_no_document_sql() {
        assert_eq!(render_sql(Reader::Csv, Output::Html, false), None);
        assert_eq!(toc_sql(Reader::Parquet, false), None);
    }
    #[test] fn doc_query_rebuilds_the_blocks() {
        let sql = doc_query_sql(Output::Html).unwrap();
        assert!(sql.contains("struct_pack(kind := q.kind, element_type := q.element_type") && sql.contains("FROM (SELECT row_number() OVER () AS r, * FROM duckeye_rows) q"), "{sql}");
        assert_eq!(doc_query_sql(Output::Source), None);
    }
    #[test] fn panduck_formats_by_suffix_and_mime() { // phase 3
        for (name, r) in [("a.docx", Reader::Docx), ("a.odt", Reader::Odt), ("a.epub", Reader::Epub), ("a.rtf", Reader::Rtf),
                          ("a.ipynb", Reader::Ipynb), ("a.tex", Reader::Latex), ("a.latex", Reader::Latex), ("a.rst", Reader::Rst),
                          ("a.org", Reader::Org), ("a.wiki", Reader::MediaWiki), ("a.mediawiki", Reader::MediaWiki), ("a.textile", Reader::Textile)] {
            assert_eq!(reader_for(None, Some(name)), Some(r), "{name}");
        }
        assert_eq!(reader_for(Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document"), None), Some(Reader::Docx));
        assert_eq!(reader_for(Some("application/epub+zip"), None), Some(Reader::Epub));
        assert_eq!(reader_for(Some("text/plain"), Some("notes.rst")), Some(Reader::Rst), "text/plain stays weak");
        assert_eq!(reader_for(Some("application/json"), Some("a.ipynb")), Some(Reader::Json), "a JSON type wins; Parsed as can say notebook");
        assert!(Reader::Docx.is_binary() && !Reader::Rst.is_binary() && Reader::Docx.is_document() && !Reader::Csv.is_document());
        assert_eq!(Reader::named("mediawiki"), Some(Reader::MediaWiki));
        assert_eq!(Reader::Latex.info().1, "tex");
    }
    #[test] fn panduck_formats_render_through_their_reader() {
        assert_eq!(render_sql(Reader::Docx, Output::Html, false).unwrap(), "SELECT duck_blocks_to_html(list(b))::VARCHAR FROM read_docx_blocks(?) b");
        assert!(render_sql(Reader::Ipynb, Output::Html, false).unwrap().contains("panduck_expand_embedded(list(b))"), "a notebook's markdown cells are blocks");
        assert!(toc_sql(Reader::Ipynb, false).unwrap().contains("panduck_expand_embedded"));
        assert_eq!(render_sql(Reader::Html, Output::Pandoc, false).unwrap(), "SELECT panduck_blocks_to_pandoc_json(list(b)) FROM read_html_blocks(?) b");
        // Teague, 2026-11-12: a document shows its first 100,000 blocks; a ⋮ loads more.
        assert_eq!(render_sql_capped(Reader::Docx, Output::Html, false, Some(5)).unwrap(), "SELECT duck_blocks_to_html(list_slice(list(b), 1, 5))::VARCHAR FROM read_docx_blocks(?) b");
        assert!(render_sql_capped(Reader::Ipynb, Output::Html, false, Some(5)).unwrap().contains("list_slice(panduck_expand_embedded(list(b)), 1, 5)"), "a notebook is cut after its cells are expanded");
        assert!(render_sql_capped(Reader::Html, Output::Markdown, true, Some(5)).unwrap().contains("duck_blocks_to_md(list_slice(blocks, 1, 5))"), "reading mode is cut after the reader trims");
        assert_eq!(render_sql_capped(Reader::Docx, Output::Html, false, None), render_sql(Reader::Docx, Output::Html, false), "no cap is render_sql");
        assert_eq!(DOC_CAP, 100_000);
        // #24: a .log opens as numbered lines, which the log summary links into.
        assert_eq!(reader_for(None, Some("ci-build.log")), Some(Reader::Lines));
        assert_eq!(reader_for(Some("application/octet-stream"), Some("CI.LOG")), Some(Reader::Lines));
        // #23: the outline names the language, since a cache copy's name need not keep its suffix.
        assert!(code_toc_sql("rust").unwrap().contains("read_ast(?, 'rust')"), "read_ast's language is its second, positional argument");
        // Measured on x86 p7: read_ast finds no file whose name lacks a suffix of its language, even
        // with the language given. A fetched source file keeps its URL's suffix in the cache.
        assert_eq!(cache_ext(Reader::Lines, "https://raw.githubusercontent.com/o/r/main/src/pond.py?x=1#L3"), "py");
        assert_eq!(cache_ext(Reader::Lines, "https://example.com/notes"), "txt", "no code suffix: the reader's own");
        assert_eq!(cache_ext(Reader::Html, "https://example.com/a.py"), "html", "only the lined reader keeps the URL's suffix");
        assert_eq!(language_of_url("https://raw.githubusercontent.com/o/r/main/src/pond.py?x=1"), "python");
        assert_eq!(code_toc_sql("kotlin"), None, "no Kotlin grammar in engine p7: no outline");
        assert_eq!(code_toc_sql(""), None);
        assert_eq!(render_and_count_sql(Reader::Docx, Output::Html, false, 5).unwrap(),
            "SELECT duck_blocks_to_html(list_slice(list(b), 1, 5))::VARCHAR, len(list(b)) AS duckeye_blocks FROM read_docx_blocks(?) b");
        assert!(is_preformatted(Output::Pandoc));
    }
    /// A zip with one entry per (name, unpacked size); the data is not real, only the central directory.
    fn fake_zip(entries: &[(&str, u32)]) -> Vec<u8> {
        let mut cd = Vec::new();
        for (name, size) in entries {
            cd.extend_from_slice(&0x02014b50u32.to_le_bytes());
            cd.extend_from_slice(&[20, 0, 20, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            cd.extend_from_slice(&100u32.to_le_bytes());          // compressed
            cd.extend_from_slice(&size.to_le_bytes());            // uncompressed
            cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
            cd.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            cd.extend_from_slice(name.as_bytes());
        }
        let mut z = vec![0u8; 50];
        let off = z.len() as u32;
        z.extend_from_slice(&cd);
        z.extend_from_slice(&0x06054b50u32.to_le_bytes());
        z.extend_from_slice(&[0, 0, 0, 0]);
        z.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        z.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        z.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        z.extend_from_slice(&off.to_le_bytes());
        z.extend_from_slice(&[0, 0]);
        z
    }
    #[test] fn a_zip_bomb_is_refused_before_panduck_reads_it() {
        assert_eq!(zip_unpacked_size(&fake_zip(&[("a", 10), ("word/document.xml", 2000)])), Ok(2010));
        let bomb = fake_zip(&[("word/document.xml", 300 << 20)]);
        assert_eq!(zip_unpacked_size(&bomb), Ok(300 << 20));
        assert!(zip_unpacked_size(&fake_zip(&[("x", u32::MAX)])).unwrap_err().contains("zip64"));
        assert!(zip_unpacked_size(b"not a zip").is_err());
        let path = std::env::temp_dir().join("duckeye-bomb.docx");
        std::fs::write(&path, &bomb).unwrap();
        assert!(check_archive(Reader::Docx, path.to_str().unwrap()).unwrap_err().contains("unpacks to 300"));
        assert!(check_archive(Reader::Rst, path.to_str().unwrap()).is_ok(), "only zip formats are checked");
        let real = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/formats/guide.docx");
        assert!(check_archive(Reader::Docx, real).is_ok());
    }
    #[test] fn source_has_no_sql() {
        assert_eq!(render_sql(Reader::Html, Output::Source, false), None);
    }
    #[test] fn source_is_preformatted() { assert!(is_preformatted(Output::Source)); }
    #[test] fn size_over_limit_is_refused() {
        assert!(check_size(MAX_BYTES).is_ok());
        let e = check_size(MAX_BYTES + 1).unwrap_err();
        assert!(e.contains("256 MiB"), "{e}");
    }
}

#[cfg(test)]
mod saved_copy_tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    #[test] fn missing_copy_says_it_is_gone_and_names_it() { // the cache was pruned under history
        let e = open_saved_copy("/nonexistent/duckeye/page-1.html", "medium.com").unwrap_err();
        assert!(e.starts_with("gone:") && e.contains("medium.com"), "{e}");
    }
    #[test] fn reopening_a_copy_makes_it_the_newest() { // pruning keeps the newest; the page on screen must survive it
        let p = std::env::temp_dir().join(format!("duckeye-saved-{}.html", std::process::id()));
        std::fs::write(&p, "<p>x</p>").unwrap();
        let old = SystemTime::now() - Duration::from_secs(86_400);
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(old).unwrap();
        open_saved_copy(p.to_str().unwrap(), "x").unwrap();
        let m = std::fs::metadata(&p).unwrap().modified().unwrap();
        std::fs::remove_file(&p).unwrap();
        assert!(m > old + Duration::from_secs(3600), "mtime not refreshed");
    }

    // The lined reader (Teague, 2026-11-12: "Technically it can read code.. it's just text. We
    // should however implement a lined reader"). Source files route to Lines, by suffix or type.
    #[test] fn source_files_route_to_lines() {
        for n in ["a.py", "a.rs", "a.js", "a.ts", "a.go", "a.java", "a.kt", "a.c", "a.cpp", "a.h", "a.sh", "a.sql", "Makefile.mk", "a.swift", "a.rb", "a.lua"] {
            assert_eq!(reader_for(None, Some(n)), Some(Reader::Lines), "{n}");
        }
        assert_eq!(reader_for(Some("text/x-python"), Some("a.py")), Some(Reader::Lines), "the share sheet's type");
        assert_eq!(reader_for(Some("text/x-python"), None), Some(Reader::Lines), "any text/x-* is source");
        assert_eq!(reader_for(Some("application/javascript"), None), Some(Reader::Lines));
        assert_eq!(reader_for(Some("text/plain"), Some("main.rs")), Some(Reader::Lines), "text/plain stays weak");
        assert_eq!(reader_for(Some("text/x-markdown"), Some("a.md")), Some(Reader::Markdown), "a text/x-* that names a reader keeps it");
        assert_eq!(reader_for(Some("text/plain"), Some("notes.txt")), Some(Reader::Text), "plain text is not code");
        assert_eq!(reader_for_page(Some("text/plain"), "https://e.com/src/main.py"), Ok(Reader::Lines), "a fetched raw file");
    }
    #[test] fn a_source_file_names_its_language() {
        assert_eq!(language_of("src/main.rs"), "rust");
        assert_eq!(language_of("A.PY"), "python");
        assert_eq!(language_of("x.unknownext"), "");
    }
}
