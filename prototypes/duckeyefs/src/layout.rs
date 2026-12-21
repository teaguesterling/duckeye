//! `--layout a|b|c`: where the companions sit and what their folders are called.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Layout {
    A,
    B,
    C,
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
            assert!(t.read(&format!("{b}/as/ast/outline.tsv")).contains("one"));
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
}
