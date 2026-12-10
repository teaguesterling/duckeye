//! duckeyefs (spike): mount a folder read-only. Every file stays as it is, and each markdown
//! or source file also gets a companion folder `<name>@/` with duckeye's views of it as
//! plain files:
//!
//! ```text
//! README.md@/outline.md            the headings, each linked to its section file
//! README.md@/sections/03-install.md one heading and everything under it
//! README.md@/as/md                 the whole document as duckeye renders it
//! server.py@/outline.md            classes and functions, with lines
//! server.py@/functions/Api.get.py  one definition's source
//! ```
//!
//! Companions are hidden from directory listings (so `grep -r` and `find` do not parse every
//! document) unless `--show` is given; a lookup by name always works. Views are built on the
//! first lookup inside a companion, with one long-lived DuckDB connection, and kept until the
//! file's size or mtime changes. Linux only, read-only, no write-back.

use duckdb::Connection;
use fuser::{
    FileAttr, FileType, Filesystem, MountOption, ReplyAttr, ReplyData, ReplyDirectory, ReplyEntry, Request,
};
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

const TTL: Duration = Duration::from_secs(1);
const MARK: &str = "@";

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Node {
    /// A real file or folder, by its path under the source ("" is the root).
    Real(PathBuf),
    /// The companion folder of a real file.
    Comp(PathBuf),
    /// A file or folder inside a companion: "outline.md", "sections", "sections/01-intro.md".
    View(PathBuf, String),
}

#[derive(Clone, Copy)]
enum Kind {
    /// A document, read into blocks by this table function (markdown, or panduck's readers).
    Doc(&'static str),
    Code(&'static str),
}

fn kind_of(name: &str) -> Option<Kind> {
    let l = name.to_ascii_lowercase();
    for (ext, reader) in DOC_READERS {
        if l.ends_with(ext) {
            return Some(Kind::Doc(reader));
        }
    }
    let lang = duckeye_core::reader::language_of(name);
    duckeye_core::classes::definitions_sql(lang).map(|_| Kind::Code(lang))
}

/// One file's views, keyed by their path inside the companion.
struct Views {
    mtime_ns: i64,
    size: u64,
    files: BTreeMap<String, Vec<u8>>,
}

impl Views {
    fn is_dir(&self, p: &str) -> bool {
        let pre = format!("{p}/");
        self.files.keys().any(|k| k.starts_with(&pre))
    }
    /// The names directly inside folder `dir` ("" is the companion itself), with is_dir.
    fn children(&self, dir: &str) -> Vec<(String, bool)> {
        let pre = if dir.is_empty() { String::new() } else { format!("{dir}/") };
        let mut out: Vec<(String, bool)> = Vec::new();
        for k in self.files.keys() {
            let Some(rest) = k.strip_prefix(&pre) else { continue };
            let (name, is_dir) = match rest.split_once('/') {
                Some((n, _)) => (n, true),
                None => (rest, false),
            };
            if out.last().map(|(n, _)| n.as_str()) != Some(name) {
                out.push((name.to_string(), is_dir));
            }
        }
        out
    }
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

/// A name that is safe as one path component and unique in `used`.
fn unique(name: String, used: &mut HashMap<String, u32>) -> String {
    let n = used.entry(name.clone()).or_insert(0);
    *n += 1;
    if *n == 1 { name } else { format!("{name}~{n}") }
}

/// Document formats and the table function that reads each into blocks. All but markdown
/// come from panduck.
const DOC_READERS: [(&str, &str); 6] = [
    (".md", "read_markdown_blocks"),
    (".markdown", "read_markdown_blocks"),
    (".docx", "read_docx_blocks"),
    (".odt", "read_odt_blocks"),
    (".epub", "read_epub_blocks"),
    (".rst", "read_rst_blocks"),
];

const SECTIONS_SQL: &str = "\
WITH d AS MATERIALIZED (SELECT duck_blocks_reorder(list(b)) AS blocks FROM READER(?) b), \
t AS (SELECT row_number() OVER (ORDER BY r.element_order) AS n, r.title, r.level, r.element_order \
      FROM d, duck_blocks_toc_rows(d.blocks) r), \
s AS (SELECT t.*, (SELECT min(u.element_order) FROM t u WHERE u.element_order > t.element_order AND u.level <= t.level) AS stop FROM t), \
f AS (SELECT min(element_order) AS first FROM t) \
SELECT 0::BIGINT AS n, '' AS title, 0 AS level, \
       duck_blocks_to_md(list_filter(d.blocks, lambda x: x.element_order < f.first)) AS md \
FROM d, f WHERE len(list_filter(d.blocks, lambda x: x.element_order < f.first)) > 0 \
UNION ALL \
SELECT s.n, s.title, s.level::INTEGER, \
       duck_blocks_to_md(list_filter(d.blocks, lambda x: x.element_order >= s.element_order AND (s.stop IS NULL OR x.element_order < s.stop))) \
FROM s, d ORDER BY n";

const WHOLE_SQL: &str = "SELECT duck_blocks_to_md(list(b)) FROM READER(?) b";

fn build_doc(db: &Connection, reader: &str, path: &str) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut files = BTreeMap::new();
    let mut st = db.prepare_cached(&SECTIONS_SQL.replace("READER", reader)).map_err(|e| e.to_string())?;
    let rows: Vec<(i64, String, i32, Option<String>)> = st
        .query_map([path], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let width = rows.len().to_string().len().max(2);
    let mut outline = String::new();
    let mut used = HashMap::new();
    for (n, title, level, md) in rows {
        let file = if n == 0 {
            format!("{:0width$}-top.md", 0)
        } else if compact() {
            format!("{:0width$}.md", n)
        } else {
            unique(format!("{:0width$}-{}.md", n, slug(&title)), &mut used)
        };
        if n > 0 {
            let indent = "  ".repeat((level.max(1) - 1) as usize);
            if compact() {
                outline += &format!("{indent}{:0width$} {title}\n", n);
            } else {
                outline += &format!("{indent}- [{title}](sections/{file})\n");
            }
        }
        files.insert(format!("sections/{file}"), md.unwrap_or_default().into_bytes());
    }
    if outline.is_empty() {
        outline = "(no headings)\n".into();
    } else if compact() {
        outline = format!("Open sections/NNN.md for heading NNN and everything under it.\n{outline}");
    }
    files.insert("outline.md".into(), outline.into_bytes());
    let whole: Option<String> = db
        .prepare_cached(&WHOLE_SQL.replace("READER", reader))
        .and_then(|mut s| s.query_row([path], |r| r.get(0)))
        .map_err(|e| e.to_string())?;
    files.insert("as/md".into(), whole.unwrap_or_default().into_bytes());
    files.insert("search/README".into(), SEARCH_README.as_bytes().to_vec());
    Ok(files)
}

/// Functions, methods and the things that hold them get a file; a field, an enum variant or a
/// nested variable does not (a 1,271-line Rust file listed 224 files before this rule, 76 after).
fn worth_a_file(kind: &str, nest: usize) -> bool {
    let k = kind.to_ascii_lowercase();
    if k.contains("field") || k.contains("variant") || k.contains("parameter") || k.contains("enumerator") {
        return false;
    }
    const HOLDERS: &[&str] = &["function", "method", "class", "struct", "impl", "trait", "interface", "mod", "namespace", "enum", "macro"];
    nest == 0 || HOLDERS.iter().any(|h| k.contains(h))
}

/// DUCKEYEFS_COMPACT=1: shorter outlines (section files are `sections/NNN.md`, and an
/// outline line drops the link), tried after the first agent test found outlines were the
/// biggest part of what the mount sends.
fn compact() -> bool {
    std::env::var_os("DUCKEYEFS_COMPACT").is_some()
}

fn build_code(db: &Connection, path: &str, lang: &str, ext: &str) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let inner = duckeye_core::classes::definitions_sql(lang).ok_or("no grammar")?;
    let sql = format!(
        "SELECT name, kind, signature, start_line::BIGINT, end_line::BIGINT, nest::BIGINT FROM ({inner}) q ORDER BY start_line, nest"
    );
    let mut st = db.prepare_cached(&sql).map_err(|e| e.to_string())?;
    let rows: Vec<(String, String, String, i64, i64, i64)> = st
        .query_map([path], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let lines: Vec<&str> = text.lines().collect();
    let mut files = BTreeMap::new();
    let mut outline = String::new();
    let mut used = HashMap::new();
    let mut stack: Vec<String> = Vec::new();
    let mut defs = String::new();
    for (name, kind, sig, start, end, nest) in rows {
        let nest = nest.max(0) as usize;
        if !worth_a_file(&kind, nest) {
            continue;
        }
        stack.truncate(nest);
        stack.push(name.replace('/', "_"));
        let qual = unique(stack.join("."), &mut used);
        let file = format!("{qual}{ext}");
        let (a, b) = ((start.max(1) - 1) as usize, (end.max(start) as usize).min(lines.len()));
        let mut body = lines.get(a..b).unwrap_or(&[]).join("\n");
        body.push('\n');
        files.insert(format!("functions/{file}"), body.into_bytes());
        defs += &format!("{qual}\t{start}\t{end}\n");
        let short = kind.replace("_definition", "").replace("_declaration", "").replace("_item", "");
        if compact() {
            let sig: String = sig.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(70).collect();
            outline += &format!("{}{qual} {short} L{start}-{end}: {sig}\n", "  ".repeat(nest));
        } else {
            outline += &format!("{}- {short} `{sig}` L{start}-{end} → functions/{file}\n", "  ".repeat(nest));
        }
    }
    if outline.is_empty() {
        outline = "(no definitions)\n".into();
    } else if compact() {
        outline = format!("Open functions/<first word of a line>{ext} for that definition's source.\n{outline}");
    }
    files.insert("outline.md".into(), outline.into_bytes());
    files.insert("search/README".into(), SEARCH_README.as_bytes().to_vec());
    files.insert("search/.defs".into(), defs.into_bytes());
    files.insert("search/.src".into(), text.into_bytes());
    Ok(files)
}

const SEARCH_README: &str = "cat search/WORDS (words joined by +, any case) lists each line that holds all the words, \
with the section or definition it is in. Example: cat 'search/reference+count'\n";
const SEARCH_MAX: usize = 60;

/// `search/<words>`: the lines that hold every word, each tagged with the section (documents)
/// or the innermost definition (code) it sits in, so one read finds and places the matches.
fn search(files: &BTreeMap<String, Vec<u8>>, q: &str) -> Vec<u8> {
    let words: Vec<String> = q.split(['+', ' ']).filter(|w| !w.is_empty()).map(|w| w.to_lowercase()).collect();
    if words.is_empty() {
        return SEARCH_README.as_bytes().to_vec();
    }
    let hit = |l: &str| {
        let l = l.to_lowercase();
        words.iter().all(|w| l.contains(w.as_str()))
    };
    let clip = |l: &str| -> String { l.trim().chars().take(160).collect() };
    let mut out: Vec<String> = Vec::new();
    if let Some(src) = files.get("search/.src") {
        let src = String::from_utf8_lossy(src);
        let defs: Vec<(String, usize, usize)> = String::from_utf8_lossy(files.get("search/.defs").map(|v| v.as_slice()).unwrap_or(b""))
            .lines()
            .filter_map(|l| {
                let mut it = l.split('\t');
                Some((it.next()?.to_string(), it.next()?.parse().ok()?, it.next()?.parse().ok()?))
            })
            .collect();
        for (i, l) in src.lines().enumerate() {
            let n = i + 1;
            if hit(l) {
                let inner = defs.iter().filter(|(_, a, z)| *a <= n && n <= *z).min_by_key(|(_, a, z)| z - a);
                let at = inner.map(|(q, _, _)| q.as_str()).unwrap_or("(top level)");
                out.push(format!("L{n} {at}: {}", clip(l)));
            }
        }
    } else {
        for (k, v) in files.range("sections/".to_string()..) {
            let Some(id) = k.strip_prefix("sections/") else { break };
            let text = String::from_utf8_lossy(v);
            let mut lines = text.lines();
            let title = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim_start_matches('#').trim().split(" {#").next().unwrap_or("").to_string();
            let mut fence = false;
            let mut first = true;
            for l in lines.by_ref() {
                if l.trim_start().starts_with("```") {
                    fence = !fence;
                }
                if !fence && l.starts_with('#') {
                    if first {
                        first = false;
                    } else {
                        break;
                    }
                }
                if hit(l) {
                    out.push(format!("{} {}: {}", id.trim_end_matches(".md"), title.chars().take(50).collect::<String>(), clip(l)));
                }
            }
        }
    }
    let total = out.len();
    out.truncate(SEARCH_MAX);
    let mut s = if total == 0 { "no matches\n".to_string() } else { out.join("\n") + "\n" };
    if total > SEARCH_MAX {
        s += &format!("... {} more; add a word to narrow it\n", total - SEARCH_MAX);
    }
    s.into_bytes()
}

struct DuckeyeFs {
    src: PathBuf,
    show: bool,
    log: bool,
    db: Connection,
    inos: HashMap<Node, u64>,
    nodes: Vec<Node>,
    views: HashMap<PathBuf, Views>,
    uid: u32,
    gid: u32,
}

impl DuckeyeFs {
    fn ino(&mut self, n: Node) -> u64 {
        if let Some(i) = self.inos.get(&n) {
            return *i;
        }
        self.nodes.push(n.clone());
        let i = self.nodes.len() as u64; // the root, Real(""), is pushed first: inode 1
        self.inos.insert(n, i);
        i
    }
    fn node(&self, ino: u64) -> Option<Node> {
        self.nodes.get((ino as usize).wrapping_sub(1)).cloned()
    }
    fn abs(&self, rel: &Path) -> PathBuf {
        self.src.join(rel)
    }

    /// The views of real file `rel`, built or rebuilt when its size or mtime changed.
    fn ensure(&mut self, rel: &Path) -> Option<&Views> {
        let abs = self.abs(rel);
        let md = fs::metadata(&abs).ok()?;
        let stamp = md.mtime() * 1_000_000_000 + md.mtime_nsec();
        let fresh = matches!(self.views.get(rel), Some(v) if v.mtime_ns == stamp && v.size == md.len());
        if !fresh {
            let name = rel.file_name()?.to_string_lossy().to_string();
            let kind = kind_of(&name)?;
            let t = Instant::now();
            let p = abs.to_string_lossy().to_string();
            let built = match kind {
                Kind::Doc(reader) => build_doc(&self.db, reader, &p),
                Kind::Code(lang) => {
                    let ext = rel.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
                    build_code(&self.db, &p, lang, &ext)
                }
            };
            let files = built.unwrap_or_else(|e| BTreeMap::from([("error.txt".to_string(), format!("{e}\n").into_bytes())]));
            if self.log {
                eprintln!("duckeyefs: built {} views of {} in {:.1} ms", files.len(), rel.display(), t.elapsed().as_secs_f64() * 1e3);
            }
            self.views.insert(rel.to_path_buf(), Views { mtime_ns: stamp, size: md.len(), files });
        }
        self.views.get(rel)
    }

    /// Views, with `search/<words>` made on first use.
    fn view(&mut self, rel: &Path, p: &str) -> Option<&Views> {
        self.ensure(rel)?;
        let v = self.views.get_mut(rel)?;
        if let Some(q) = p.strip_prefix("search/") {
            if !q.contains('/') && !v.files.contains_key(p) {
                let b = search(&v.files, q);
                v.files.insert(p.to_string(), b);
            }
        }
        self.views.get(rel)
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
    fn attr_view(&self, ino: u64, dir: bool, size: u64, mtime: std::time::SystemTime) -> FileAttr {
        FileAttr {
            ino,
            size,
            blocks: size.div_ceil(512),
            atime: mtime,
            mtime,
            ctime: mtime,
            crtime: mtime,
            kind: if dir { FileType::Directory } else { FileType::RegularFile },
            perm: if dir { 0o555 } else { 0o444 },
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
            Node::Comp(rel) => {
                let m = fs::metadata(self.abs(rel)).ok()?.modified().ok()?;
                kind_of(&rel.file_name()?.to_string_lossy())?;
                Some(self.attr_view(ino, true, 0, m))
            }
            Node::View(rel, p) => {
                let m = fs::metadata(self.abs(rel)).ok()?.modified().ok()?;
                let v = self.view(rel, p)?;
                if let Some(b) = v.files.get(p) {
                    let len = b.len() as u64;
                    Some(self.attr_view(ino, false, len, m))
                } else if v.is_dir(p) {
                    Some(self.attr_view(ino, true, 0, m))
                } else {
                    None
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
            Node::Real(dir) => match name.strip_suffix(MARK) {
                Some(base) if kind_of(base).is_some() && self.abs(&dir.join(base)).is_file() => Node::Comp(dir.join(base)),
                _ => Node::Real(dir.join(&name)),
            },
            Node::Comp(rel) => Node::View(rel, name),
            Node::View(rel, p) => Node::View(rel, format!("{p}/{name}")),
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
            Node::View(rel, p) => match self.view(&rel, &p).and_then(|v| v.files.get(&p)) {
                Some(b) => {
                    let a = (offset as usize).min(b.len());
                    let z = (a + size as usize).min(b.len());
                    reply.data(&b[a..z])
                }
                None => reply.error(libc::ENOENT),
            },
            Node::Comp(_) => reply.error(libc::EISDIR),
        }
    }

    fn readdir(&mut self, _req: &Request, ino: u64, _fh: u64, offset: i64, mut reply: ReplyDirectory) {
        let Some(n) = self.node(ino) else { return reply.error(libc::ENOENT) };
        let mut entries: Vec<(Node, FileType, String)> = Vec::new();
        match &n {
            Node::Real(dir) => {
                let Ok(rd) = fs::read_dir(self.abs(dir)) else { return reply.error(libc::ENOTDIR) };
                let mut names: Vec<(String, bool)> = rd
                    .flatten()
                    .map(|e| (e.file_name().to_string_lossy().to_string(), e.path().is_dir()))
                    .collect();
                names.sort();
                for (name, is_dir) in names {
                    let kind = if is_dir { FileType::Directory } else { FileType::RegularFile };
                    if self.show && !is_dir && kind_of(&name).is_some() {
                        entries.push((Node::Comp(dir.join(&name)), FileType::Directory, format!("{name}{MARK}")));
                    }
                    entries.push((Node::Real(dir.join(&name)), kind, name));
                }
            }
            Node::Comp(rel) | Node::View(rel, _) => {
                let sub = if let Node::View(_, p) = &n { p.clone() } else { String::new() };
                let Some(v) = self.ensure(rel) else { return reply.error(libc::ENOENT) };
                for (name, is_dir) in v.children(&sub) {
                    let p = if sub.is_empty() { name.clone() } else { format!("{sub}/{name}") };
                    let kind = if is_dir { FileType::Directory } else { FileType::RegularFile };
                    entries.push((Node::View(rel.clone(), p), kind, name));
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let show = args.iter().any(|a| a == "--show");
    let pos: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    if pos.len() != 2 {
        eprintln!("usage: duckeyefs [--show] SOURCE MOUNTPOINT\n  DUCKEYEFS_LOG=1 prints each build's time");
        std::process::exit(2);
    }
    let src = fs::canonicalize(pos[0]).expect("source folder");
    let db = Connection::open_in_memory().expect("duckdb");
    // A stock libduckdb needs the extensions loaded; a build with them linked in has them already.
    for e in ["markdown", "duck_block_utils", "sitting_duck", "panduck"] {
        let _ = db.execute_batch(&format!("LOAD {e};"));
    }
    let mut fs = DuckeyeFs {
        src,
        show,
        log: std::env::var_os("DUCKEYEFS_LOG").is_some(),
        db,
        inos: HashMap::new(),
        nodes: Vec::new(),
        views: HashMap::new(),
        uid: unsafe { libc::getuid() },
        gid: unsafe { libc::getgid() },
    };
    fs.ino(Node::Real(PathBuf::new()));
    let opts = [MountOption::RO, MountOption::FSName("duckeyefs".into()), MountOption::Subtype("duckeyefs".into())];
    fuser::mount2(fs, pos[1], &opts).expect("mount");
}
