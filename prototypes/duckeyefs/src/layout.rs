//! `--layout ab|a|b|c`: where the companions sit and what their folders are called. A node always
//! holds the path of layout a; only lookups, listings and READMEs use the plain names.

use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Layout {
    /// `.@/` and a visible `@parsed/` for the same views, and a root `AGENTS.md`. The default.
    AB,
    A,
    B,
    C,
}

/// Layout ab: the visible name of the same companions as `.@`, and the guide at the root.
pub const PARSED: &str = "@parsed";
pub const GUIDE_NAME: &str = "AGENTS.md";
pub const GUIDE: &str = "# Parsed copies of files\n\n\
Every folder here has an `@parsed/` entry. For each raw file it holds a folder of parsed copies, for example \
`@parsed/FILE/`. The parts of the file are plain text: sections of a document, sheets of a workbook, levels of a \
log, functions of a source file. Read `@parsed/FILE/outline.tsv` first.\n\n\
The raw file may be hard to read, or read-only. Read the parsed copy instead. To change a file, edit its parsed \
copy, not the raw file. The change is applied to the raw file for you. If the mount is read-only, the write is refused.\n\n\
`.@/` is a short name for the same folders.\n";

impl Layout {
    /// The companion entry of a source folder; in c also the suffix of each file's entry.
    pub fn entry(self) -> &'static str {
        match self {
            Layout::A | Layout::AB => DOT,
            Layout::B => "_views",
            Layout::C => ".views",
        }
    }
    /// The folder's own companion among the companions of its entries.
    pub fn folder(self) -> &'static str {
        match self {
            Layout::B => "folder",
            _ => self.entry(),
        }
    }
    pub fn plain(self) -> bool {
        matches!(self, Layout::B | Layout::C)
    }
}

/// Old and new names at a companion's top, and of the kind folders.
const TOP: [(&str, &str); 4] = [("doc", "document"), ("ast", "syntax"), ("doc.md", "document.md"), ("dynamic", "query")];
const KINDS: [(&str, &str); 11] = [
    ("sec", "sections"), ("code", "code-blocks"), ("table", "tables"), ("fn", "functions"), ("type", "classes"), ("var", "variables"),
    ("mod", "modules"), ("col", "columns"), ("sheet", "sheets"), ("level", "levels"), ("source", "sources"),
];

/// The renames of the names in folder `dir`. In a database, `data/` holds schema and object
/// names, which stay.
fn renames(dir: &str, db: bool) -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    let top = dir.is_empty();
    let kinds = matches!(dir, "doc" | "ast" | "log" | "edit")
        || (dir == "data" && !db)
        || (top && !db)
        || (db && dir.starts_with("data/") && dir.matches('/').count() == 2);
    TOP.iter().filter(move |_| top).chain(KINDS.iter().filter(move |_| kinds))
}

pub fn inner<'a>(dir: &str, name: &'a str, db: bool) -> &'a str {
    renames(dir, db).find(|(_, new)| *new == name).map_or(name, |(old, _)| old)
}

pub fn outer<'a>(dir: &str, name: &'a str, db: bool) -> &'a str {
    renames(dir, db).find(|(old, _)| *old == name).map_or(name, |(_, new)| new)
}

/// A path inside a companion (a link's target) in the plain names.
pub fn outer_path(path: &str, db: bool) -> String {
    let mut dir = String::new();
    let mut out = Vec::new();
    for part in path.split('/') {
        out.push(outer(&dir, part, db));
        dir = join(&dir, part);
    }
    out.join("/")
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") }
}

/// Names that still work but are not listed.
pub fn unlisted(dir: &str, name: &str) -> bool {
    (dir.is_empty() && name == "as") || (dir == "bin" && name == "select")
}

pub const RESULTS_README: &str = "# Results\n\n## Entries\n\n- `hits`: each match with a header line\n- `hits.md`: the matches as markdown\n\
- `hits.json`: one JSON object a match\n- `units.tsv`: one row for each unit matched\n- `error.txt`: why the query failed, when it did\n";

const EXAMPLES: &str = "## Examples\n\n- `cat query/text:timeout/hits` (blocks that hold the word)\n\
- `cat 'query/sel:.fn#main/hits'` (a duckeye CSS selector; this replaces `bin/select`)\n- `cat 'query/kind:fn/name:get*/units.tsv'`\n\
- `cat query/in:setup/text:port/hits.md`\n";

/// What one entry of folder `dir` holds, in one line.
fn what(dir: &str, name: &str, is_dir: bool, db: bool) -> String {
    let fixed = match name {
        "outline.tsv" => "one row per unit: kind, name, lines, and the path to read",
        "outline.json" => "the outline as JSON",
        "outline.md" => "the outline as markdown",
        "doc.md" => "the whole document as markdown",
        "lines" => "the whole file, with numbers",
        "log.tsv" => "one row per log entry",
        "log.json" => "the log entries as JSON",
        "log.md" => "counts of the log entries",
        "error.txt" => "why a view could not be made",
        "overview.md" => "the schemas, tables, views and macros",
        "schema.tsv" => "column names and types",
        "summary.tsv" => "a summary of each column",
        "profile.json" => "a summary of each column",
        "links.tsv" => "the links of the document",
        "images.tsv" => "the images of the document",
        "metadata.tsv" => "the metadata of the document",
        "imports.tsv" => "the imports, with line numbers",
        "data.tsv" | "data.csv" | "data.json" | "data.md" => "all the rows",
        "bin" if dir.is_empty() => "commands: search, the duckeye CLI, DuckDB",
        "search" if dir == "bin" => "find words: `bin/search WORDS`",
        "duckeye" if dir == "bin" => "the duckeye CLI on this file",
        "duckdb" if dir == "bin" => "DuckDB with this file attached",
        "doc" if dir.is_empty() => "document views: lines, links, sections, code blocks, tables",
        "ast" if dir.is_empty() => "code views: functions, classes and other units, by name",
        "data" if dir.is_empty() => "the data: rows, columns, schema",
        "log" if dir.is_empty() => "log entries by level and source",
        "dynamic" if dir.is_empty() => "search by path: `query/TERM/RESULT` (read its README.md)",
        "edit" if dir.is_empty() => "one writable file for each unit; write it to change the source",
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed.into();
    }
    let parent = dir.rsplit('/').next().unwrap_or("");
    let kind = |k: &str| KIND_MEANS.iter().find(|(a, _)| *a == k).map(|(_, b)| b.to_string());
    if is_dir || dir.is_empty() {
        if let Some(mean) = kind(name) {
            return mean;
        }
        return match name {
            "level" => "the entries of each level".into(),
            "source" => "the entries of each source".into(),
            _ if db && dir == "data" => format!("the schema `{name}`"),
            _ if db => format!("the table or view `{name}`"),
            _ => format!("views of `{name}`"),
        };
    }
    let of = match parent {
        "level" => "the entries with level",
        "source" => "the entries from source",
        "col" => "one value a line of column",
        "sec" => "section",
        "code" => "code block",
        "table" | "sheet" => "table",
        "fn" => "function",
        "type" => "type",
        "var" => "variable",
        "mod" => "module",
        _ => "the view",
    };
    format!("{of} `{name}`")
}

/// The text of a layout-a README in the plain names.
fn translate(text: &str, db: bool) -> String {
    let mut s: String = text.split_inclusive('\n').filter(|l| !l.starts_with("- `bin/select")).collect();
    // The folder README's account of where it sits is true of layout a only.
    if let Some(a) = s.find("\nThis companion is the") {
        let z = s[a + 1..].find("\n## ").map_or(s.len(), |z| a + 1 + z);
        s.replace_range(a..z, "");
    }
    for m in ["doc", "ast", "log", "data"] {
        for (old, new) in KINDS {
            s = s.replace(&format!("{m}/{old}"), &format!("{m}/{new}"));
        }
    }
    s = s.replace("`fn/`, `type/` and `sec/`", "`functions/`, `classes/` and `sections/`");
    if db {
        s = s.replace("OBJECT/col/", "OBJECT/columns/");
    }
    for (old, new) in [("doc.md", "document.md"), ("doc/", "document/"), ("ast/", "syntax/"), ("dynamic/", "query/"), (".@/.duckeye", "../.duckeye")] {
        s = s.replace(old, new);
    }
    s
}

/// Put a README in every folder of `c` that lists its entries, in the plain names.
pub fn readmes(c: &mut Comp, layout: Layout) {
    let db = c.attach.is_some();
    let mut dirs: std::collections::BTreeSet<String> = [String::new()].into();
    for k in c.files.keys() {
        dirs.extend(k.match_indices('/').map(|(i, _)| k[..i].to_string()));
    }
    let file = Path::new(&c.src).file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let mut made = Vec::new();
    for dir in &dirs {
        let mut entries = c.children(dir);
        if dir.is_empty() {
            entries.extend(c.links.keys().map(|k| (k.clone(), true)));
        }
        let shown = if dir.is_empty() { format!("Views of `{file}`") } else { format!("`{}/` of `{file}`", outer_path(dir, db)) };
        let mut s = format!("# {shown}\n\n## Entries\n\n");
        for (name, is_dir) in entries {
            if name == "README.md" || unlisted(dir, &name) {
                continue;
            }
            let slash = if is_dir { "/" } else { "" };
            s += &format!("- `{}{slash}`: {}\n", outer(dir, &name, db), what(dir, &name, is_dir, db));
        }
        if dir.is_empty() && c.model != "folder" {
            s += match layout {
                Layout::C => "\nViews of the whole folder are in `../.views/`. It is hidden: `ls` does not show it.\n",
                _ => "\nViews of the whole folder are in `../folder/`.\n",
            };
        }
        let old = c.files.get(&join(dir, "README.md")).map(|b| String::from_utf8_lossy(b).into_owned());
        // The first line of the old text is its own title.
        if let Some((_, rest)) = old.as_deref().and_then(|o| o.split_once('\n')) {
            s += &translate(rest, db);
        }
        if dir == "dynamic" {
            s += "\n";
            s += EXAMPLES;
        }
        made.push((join(dir, "README.md"), s.into_bytes()));
    }
    c.files.extend(made);
}

impl Core {
    /// Layout b: the README of a `_views/` folder itself, when no source file has that name.
    pub fn dot_readme(&self, dir: &Path) -> String {
        let mut s = String::from("# Views of the files here\n\n## Entries\n\n- `folder/`: tables and queries over every file under this folder\n");
        let mut names: Vec<_> = fs::read_dir(self.abs(dir)).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        for n in names.iter().filter(|n| !n.starts_with('.')) {
            let path = dir.join(n);
            if !self.abs(&path).is_dir() && self.has_comp(&path) {
                s += &format!("- `{n}/`: the views of the file `{n}`\n");
            } else if self.real_dir(&path) && self.dot_here(&path) {
                s += &format!("- `{n}/`: the views of the files in `{n}/`\n");
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

    const PY: &str = "import os\n\nLIMIT = 3\n\n\ndef one():\n    return 1\n\n\nclass Box:\n    def get(self):\n        return 2\n";
    const MD: &str = "# Guide\n\nhello there\n\n## Setup\n\nwords\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```sh\nls\n```\n";

    struct T {
        root: PathBuf,
        core: Core,
    }

    impl Drop for T {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn setup(name: &str, args: &[&str]) -> T {
        let root = std::env::temp_dir().join(format!("dkf-layout-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("docs/sub")).unwrap();
        let root = fs::canonicalize(&root).unwrap();
        for (f, body) in [("docs/guide.md", MD), ("docs/m.py", PY), ("docs/d.csv", "a,n\nx,1\ny,2\n"), ("docs/sub/s.md", "# S\n\ntext\n")] {
            fs::write(root.join(f), body).unwrap();
        }
        let db = Connection::open(root.join("docs/t.duckdb")).unwrap();
        db.execute_batch("CREATE TABLE birds(name VARCHAR); INSERT INTO birds VALUES ('coot');").unwrap();
        drop(db);
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let core = make_core(root.clone(), &parse(&args), false, PathBuf::new());
        T { root, core }
    }

    impl T {
        /// The inode of `path` from the source root, following the companion links as a shell does.
        fn find(&mut self, path: &str) -> Result<u64, i32> {
            let mut at = vec![1];
            let mut todo: Vec<String> = path.split('/').rev().map(String::from).collect();
            while let Some(part) = todo.pop() {
                if part == ".." {
                    at.pop();
                    continue;
                }
                let a = self.core.do_lookup(*at.last().unwrap(), &part)?;
                if a.kind == FileType::Symlink {
                    let t = String::from_utf8(self.core.do_readlink(a.ino)?).unwrap();
                    todo.extend(t.split('/').rev().map(String::from));
                } else {
                    at.push(a.ino);
                }
            }
            Ok(*at.last().unwrap())
        }
        fn list(&mut self, path: &str) -> Vec<(String, FileType)> {
            let i = self.find(path).unwrap_or_else(|e| panic!("{path}: errno {e}"));
            let v = self.core.do_readdir(i).unwrap();
            v.into_iter().filter(|(_, _, n)| n != "." && n != "..").map(|(_, k, n)| (n, k)).collect()
        }
        fn names(&mut self, path: &str) -> Vec<String> {
            self.list(path).into_iter().map(|(n, _)| n).collect()
        }
        fn read(&mut self, path: &str) -> String {
            let i = self.find(path).unwrap_or_else(|e| panic!("{path}: errno {e}"));
            String::from_utf8(self.core.do_read(i, 0, 1 << 20, 0).unwrap_or_else(|e| panic!("{path}: errno {e}"))).unwrap()
        }
        fn put(&mut self, path: &str, body: &str) -> Result<(), i32> {
            let i = self.find(path)?;
            let (fh, _) = self.core.do_open(i, libc::O_WRONLY)?;
            self.core.do_resize(i, Some(fh), 0)?;
            self.core.do_write(fh, 0, body.as_bytes())?;
            let r = self.core.do_flush(fh);
            self.core.do_release(fh);
            r
        }
        /// Every file and folder below `base`, links not entered, `as/` and `bin/` left out.
        fn tree(&mut self, base: &str, rel: &str, out: &mut Vec<(String, FileType)>) {
            let here = if rel.is_empty() { base.to_string() } else { format!("{base}/{rel}") };
            for (n, k) in self.list(&here) {
                let r = if rel.is_empty() { n.clone() } else { format!("{rel}/{n}") };
                out.push((r.clone(), k));
                if k == FileType::Directory && n != "as" && n != "bin" {
                    self.tree(base, &r, out);
                }
            }
        }
    }

    /// A path of layout a, in the plain names.
    fn plain(p: &str) -> String {
        let db = p.starts_with("data/main");
        let parts: Vec<&str> = p.split('/').collect();
        let new = parts.iter().enumerate().map(|(i, s)| {
            let folder = i == 0 || (i == 1 && !db) || (i == 3 && db);
            match (folder, *s) {
                (true, "doc") => "document",
                (true, "doc.md") => "document.md",
                (true, "ast") => "syntax",
                (true, "dynamic") => "query",
                (true, "sec") => "sections",
                (true, "code") => "code-blocks",
                (true, "table") => "tables",
                (true, "fn") => "functions",
                (true, "type") => "classes",
                (true, "var") => "variables",
                (true, "mod") => "modules",
                (true, "col") => "columns",
                _ => s,
            }
        });
        new.collect::<Vec<_>>().join("/")
    }

    const FILES: [&str; 4] = ["guide.md", "m.py", "d.csv", "t.duckdb"];

    fn base(layout: &str, file: &str) -> String {
        match (layout, file) {
            ("a", "") => "docs/.@/.@".into(),
            ("b", "") => "docs/_views/folder".into(),
            ("c", "") => "docs/.views".into(),
            ("a", f) => format!("docs/.@/{f}"),
            ("b", f) => format!("docs/_views/{f}"),
            (_, f) => format!("docs/{f}.views"),
        }
    }

    #[test]
    fn a_source_folder_lists_the_entry_of_its_layout() {
        let mut t = setup("entry-a", &[]);
        assert!(t.names("docs").contains(&".@".to_string()));
        let mut t = setup("entry-b", &["--layout", "b"]);
        let v = t.names("docs");
        assert!(v.contains(&"_views".to_string()) && !v.contains(&".@".to_string()), "{v:?}");
        let v = t.names("docs/_views");
        assert!(["README.md", "folder", "guide.md", "sub"].iter().all(|n| v.contains(&n.to_string())), "{v:?}");
        let mut t = setup("entry-c", &["--layout", "c"]);
        let v = t.names("docs");
        assert!(["guide.md.views", "m.py.views", ".views"].iter().all(|n| v.contains(&n.to_string())), "{v:?}");
        assert!(!v.contains(&".@".to_string()) && !v.contains(&"sub.views".to_string()), "{v:?}");
        assert!(t.names("docs/sub").contains(&"s.md.views".to_string()));
        assert!(t.read("docs/guide.md.views/README.md").contains("../.views/"), "the README does not name the folder views");
        assert_eq!(t.find("docs/nothing.views"), Err(libc::ENOENT));
    }

    #[test]
    fn a_real_entry_of_the_same_name_wins() {
        let mut t = setup("real-c", &["--layout", "c"]);
        fs::write(t.root.join("docs/m.py.views"), "mine\n").unwrap();
        assert_eq!(t.names("docs").iter().filter(|n| *n == "m.py.views").count(), 1);
        assert_eq!(t.read("docs/m.py.views"), "mine\n");
    }

    #[test]
    fn each_renamed_view_holds_the_bytes_of_its_old_path() {
        let mut a = setup("same-a", &[]);
        for layout in ["b", "c"] {
            let mut t = setup(&format!("same-{layout}"), &["--layout", layout]);
            for file in FILES.into_iter().chain([""]) {
                let mut old = Vec::new();
                a.tree(&base("a", file), "", &mut old);
                assert!(!old.is_empty());
                let mut seen = 0;
                for (p, k) in old {
                    if p == "as" || p.starts_with("bin") || p.ends_with("README.md") || k != FileType::RegularFile {
                        continue;
                    }
                    // Folder tables and file tables name the source root, which differs here.
                    let want = a.read(&format!("{}/{p}", base("a", file)));
                    let got = t.read(&format!("{}/{}", base(layout, file), plain(&p)));
                    assert_eq!(got.replace(&format!("same-{layout}"), "same-a"), want, "{layout} {file} {p}");
                    seen += 1;
                }
                assert!(seen > 0, "{file}");
            }
            let q = "query/text:hello/hits";
            assert_eq!(t.read(&format!("{}/{q}", base(layout, "guide.md"))), a.read(&format!("{}/dynamic/text:hello/hits", base("a", "guide.md"))));
        }
    }

    #[test]
    fn the_plain_names_are_listed_and_the_short_ones_are_not() {
        let mut t = setup("plain", &["--layout", "b"]);
        let top = t.names("docs/_views/m.py");
        for n in ["syntax", "functions", "classes", "query"] {
            assert!(top.contains(&n.to_string()), "{n}: {top:?}");
        }
        for n in ["ast", "fn", "type", "dynamic", "as"] {
            assert!(!top.contains(&n.to_string()), "{n}: {top:?}");
        }
        assert_eq!(t.names("docs/_views/m.py/bin"), ["README.md", "duckdb", "duckeye", "search"]);
        assert!(t.names("docs/_views/t.duckdb/data/main/birds").contains(&"columns".to_string()));
        assert!(t.read("docs/_views/m.py/query/README.md").contains("query/sel:"));
    }

    #[test]
    fn as_is_not_listed_and_still_reads() {
        for layout in ["b", "c"] {
            let mut t = setup(&format!("as-{layout}"), &["--layout", layout]);
            let b = base(layout, "m.py");
            assert!(!t.names(&b).contains(&"as".to_string()));
            assert!(t.read(&format!("{b}/as/ast/fmt/py/outline.tsv")).contains("one"));
        }
    }

    #[test]
    fn each_readme_lists_every_entry_of_its_folder() {
        for layout in ["b", "c"] {
            let mut t = setup(&format!("readme-{layout}"), &["--layout", layout]);
            let mut dirs: Vec<String> = Vec::new();
            for file in FILES.into_iter().chain([""]) {
                let mut all = Vec::new();
                t.tree(&base(layout, file), "", &mut all);
                dirs.push(base(layout, file));
                dirs.extend(all.iter().filter(|(_, k)| *k == FileType::Directory).map(|(p, _)| format!("{}/{p}", base(layout, file))));
                dirs.push(format!("{}/bin", base(layout, file)));
                dirs.push(format!("{}/query/text:hello", base(layout, file)));
            }
            if layout == "b" {
                dirs.push("docs/_views".into());
            }
            for d in dirs {
                let names = t.names(&d);
                assert!(names.contains(&"README.md".to_string()), "{d}: {names:?}");
                let readme = t.read(&format!("{d}/README.md"));
                for n in names.iter().filter(|n| *n != "README.md" && !n.starts_with('.')) {
                    assert!(readme.contains(&format!("\n- `{n}`: ")) || readme.contains(&format!("\n- `{n}/`: ")), "{d} does not list {n}:\n{readme}");
                }
            }
        }
    }

    #[test]
    fn a_write_through_the_new_paths_changes_the_source() {
        for layout in ["b", "c"] {
            for (mode, paths) in [("--write=edit", vec!["edit/functions/one.py"]), ("--write=views", vec!["functions/one.py", "syntax/functions/one.py"])] {
                for (i, p) in paths.iter().enumerate() {
                    let mut t = setup(&format!("write-{layout}{}{i}", &mode[8..]), &[mode, "--layout", layout]);
                    let path = format!("{}/{p}", base(layout, "m.py"));
                    t.put(&path, "def one():\n    return 10\n").unwrap_or_else(|e| panic!("{path}: errno {e}"));
                    assert_eq!(fs::read_to_string(t.root.join("docs/m.py")).unwrap(), PY.replace("return 1\n", "return 10\n"));
                    let i = t.find(&path).unwrap();
                    assert_eq!(t.core.do_getattr(i).unwrap().perm, 0o644);
                }
            }
        }
    }

    #[test]
    fn ab_lists_both_entries_and_the_guide_and_a_does_not() {
        for args in [vec![], vec!["--layout", "ab"]] {
            let mut t = setup("ab-entries", &args);
            for d in ["docs", "docs/sub", ""] {
                let v = t.names(d);
                assert!(v.contains(&".@".to_string()) && v.contains(&"@parsed".to_string()), "{d}: {v:?}");
            }
            assert!(t.names("").contains(&"AGENTS.md".to_string()));
            assert!(!t.names("docs").contains(&"AGENTS.md".to_string()), "the guide sits at the root only");
            assert_eq!(t.names("docs/@parsed"), t.names("docs/.@"));
        }
        let mut t = setup("ab-a", &["--layout", "a"]);
        assert!(!t.names("docs").contains(&"@parsed".to_string()));
        assert!(!t.names("").contains(&"AGENTS.md".to_string()));
        assert_eq!(t.find("docs/@parsed"), Err(libc::ENOENT));
        assert_eq!(t.find("AGENTS.md"), Err(libc::ENOENT));
    }

    #[test]
    fn at_parsed_serves_the_bytes_of_dot_at() {
        let mut t = setup("ab-same", &[]);
        for (f, p) in [("guide.md", "outline.tsv"), ("m.py", "outline.tsv"), ("m.py", "fn/one.py"), ("d.csv", "outline.tsv"), ("guide.md", "sec/setup.md")] {
            let want = t.read(&format!("docs/.@/{f}/{p}"));
            assert!(!want.is_empty(), "{f}/{p}");
            assert_eq!(t.read(&format!("docs/@parsed/{f}/{p}")), want, "{f}/{p}");
        }
        // A folder's own views, and the views of a folder inside it.
        assert_eq!(t.names("docs/@parsed/.@"), t.names("docs/.@/.@"));
        assert_eq!(t.read("docs/@parsed/sub/s.md/outline.tsv"), t.read("docs/.@/sub/s.md/outline.tsv"));
        assert_eq!(t.read("docs/sub/@parsed/s.md/outline.tsv"), t.read("docs/sub/.@/s.md/outline.tsv"));
    }

    #[test]
    fn the_guide_is_short_and_names_the_folder() {
        let mut t = setup("ab-guide", &[]);
        let g = t.read("AGENTS.md");
        assert!(g.split_whitespace().count() <= 120, "{} words", g.split_whitespace().count());
        assert!(g.contains("@parsed") && g.contains(".@"), "{g}");
        assert!(!g.to_lowercase().contains("views"), "{g}");
        let i = t.find("AGENTS.md").unwrap();
        assert_eq!(t.core.do_getattr(i).unwrap().size, g.len() as u64);
    }

    #[test]
    fn a_source_agents_md_is_never_replaced() {
        let mut t = setup("ab-agents", &[]);
        fs::write(t.root.join("AGENTS.md"), "mine\n").unwrap();
        assert_eq!(t.names("").iter().filter(|n| *n == "AGENTS.md").count(), 1);
        assert_eq!(t.read("AGENTS.md"), "mine\n");
    }

    #[test]
    fn a_real_at_parsed_wins_and_dot_at_still_works() {
        let mut t = setup("ab-real", &[]);
        fs::create_dir(t.root.join("docs/@parsed")).unwrap();
        fs::write(t.root.join("docs/@parsed/mine.txt"), "mine\n").unwrap();
        assert_eq!(t.names("docs").iter().filter(|n| *n == "@parsed").count(), 1);
        assert_eq!(t.read("docs/@parsed/mine.txt"), "mine\n");
        assert!(t.read("docs/.@/m.py/outline.tsv").contains("one"));
        assert!(t.names("docs/sub").contains(&"@parsed".to_string()), "a folder with no real @parsed keeps the link");
    }

    #[test]
    fn a_write_through_at_parsed_changes_the_source_and_a_broken_one_is_refused() {
        for (mode, p) in [("--write=edit", "edit/fn/one.py"), ("--write=views", "fn/one.py")] {
            let mut t = setup(&format!("ab-write{}", &mode[8..]), &[mode]);
            let path = format!("docs/@parsed/m.py/{p}");
            t.put(&path, "def one():\n    return 10\n").unwrap_or_else(|e| panic!("{path}: errno {e}"));
            assert_eq!(fs::read_to_string(t.root.join("docs/m.py")).unwrap(), PY.replace("return 1\n", "return 10\n"));
            let dot = PY.replace("return 1\n", "return 10\n");
            assert!(t.put(&path, "def one(:\n").is_err(), "a broken write must be refused");
            assert_eq!(fs::read_to_string(t.root.join("docs/m.py")).unwrap(), dot);
        }
    }
}
