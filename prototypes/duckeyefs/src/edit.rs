//! `--write`: a unit's file takes writes, and on close they replace that unit in its source.

use super::*;
use std::hash::{Hash, Hasher};
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt;

/// The source bytes behind one writable view.
#[derive(Clone, Copy)]
pub struct Span {
    unit: usize,
    a: usize,
    z: usize,
}

/// One file open for writing.
pub struct Handle {
    pub ino: u64,
    rel: PathBuf,
    pub buf: Vec<u8>,
    dirty: bool,
    /// The source at open, or as this handle last wrote it.
    hash: u64,
    a: usize,
    z: usize,
    lang: &'static str,
    okind: String,
    level: i64,
    parent: Option<String>,
}

/// The language whose units take writes.
pub fn lang_of(m: Model) -> Option<&'static str> {
    match m {
        Model::Ast(l @ ("python" | "rust" | "go")) => Some(l),
        Model::Doc("read_markdown_blocks") => Some("md"),
        _ => None,
    }
}

fn hash_of(b: &[u8]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    b.hash(&mut h);
    h.finish()
}

/// The first line (from 1) of the unit at line `a` with its doc comment and attributes, which
/// Rust and Go keep above the parsed range.
fn doc_start(lines: &[&str], mut a: usize, lang: &str) -> usize {
    if lang != "rust" && lang != "go" {
        return a;
    }
    while a > 1 {
        let t = lines[a - 2].trim();
        if (t.starts_with("//") && !t.starts_with("//!")) || (lang == "rust" && t.starts_with("#[")) {
            a -= 1;
            continue;
        }
        // The last line of a block comment or of a long attribute: find its first line.
        let open = if t.ends_with("*/") {
            "/*"
        } else if lang == "rust" && t.ends_with(']') {
            "#["
        } else {
            break;
        };
        let head = (0..a - 1)
            .rev()
            .take_while(|&j| !lines[j].trim().is_empty() && !lines[j].trim_end().ends_with([';', '{', '}']))
            .find(|&j| lines[j].trim_start().starts_with(open));
        match head {
            Some(j) => a = j + 1,
            None => break,
        }
    }
    a
}

/// Add the writable views of `c`: under `edit/`, or in place of the unit views.
pub fn editable(c: &mut Comp, lang: &'static str, mode: Write) {
    // The parser reads a name with these characters as a pattern, so its ranges may be another file's.
    if c.src.contains(['*', '?', '[']) {
        return;
    }
    let Ok(text) = fs::read_to_string(&c.src) else { return };
    let all: Vec<&str> = text.split_inclusive('\n').collect();
    let mut at = vec![0];
    for l in &all {
        at.push(at.last().unwrap() + l.len());
    }
    let ext = match lang {
        "md" => ".md".into(),
        _ => Path::new(&c.src).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default(),
    };
    let mut found = Vec::new();
    for (i, u) in c.units.iter().enumerate() {
        let wanted = match lang {
            "md" => u.kind == "sec",
            _ => matches!(u.okind.as_str(), "function" | "method" | "class" | "struct") || (lang == "go" && u.kind == "type"),
        };
        let (Some(start), Some(end), true) = (u.start, u.end, wanted) else { continue };
        let (start, end) = (start.max(1) as usize, (end.max(1) as usize).min(all.len()));
        // Two units on one line (`struct A; struct B;`): a write of one would drop the other.
        let shared = lang != "md"
            && c.units.iter().enumerate().any(|(j, o)| {
                o.kind != "var"
                    && o.start.is_some_and(|s| s as usize <= end)
                    && o.end.is_some_and(|e| e as usize >= start)
                    && !c.ancestors(i).contains(&j)
                    && !c.ancestors(j).contains(&i)
            });
        if shared || start > end {
            continue;
        }
        let first = doc_start(&all, start, lang);
        found.push(Span { unit: i, a: at[first - 1], z: at[end] });
    }
    for s in found {
        let bytes = text.as_bytes()[s.a..s.z].to_vec();
        let paths = match mode {
            Write::Edit => {
                let u = &c.units[s.unit];
                vec![format!("edit/{}/{}{ext}", u.kind, u.key)]
            }
            _ => vec![c.unit_path(s.unit), c.unit_path(s.unit) + &ext],
        };
        for p in paths {
            if c.hidden.contains_key(&p) {
                c.hidden.insert(p.clone(), bytes.clone());
            } else {
                c.files.insert(p.clone(), bytes.clone());
            }
            c.writable.insert(p, s);
        }
    }
    if !c.writable.is_empty() {
        let what = match mode {
            Write::Edit => "`edit/` holds one file for each unit",
            _ => "`fn/`, `type/` and `sec/` hold the exact source text of each unit",
        };
        let note = format!("**Writable:** {what}. Write that file in place to change the source.\n\n");
        if let Some(r) = c.files.get_mut("README.md") {
            r.splice(0..0, note.into_bytes());
        }
    }
}

/// Whether the source file, or a folder between the root and it, is a symbolic link.
fn linked(root: &Path, rel: &Path) -> bool {
    let mut p = root.to_path_buf();
    rel.components().any(|part| {
        p.push(part);
        fs::symlink_metadata(&p).map_or(true, |m| m.file_type().is_symlink())
    })
}

fn errno(e: std::io::Error) -> i32 {
    e.raw_os_error().unwrap_or(libc::EIO)
}

impl Core {
    pub fn writable(&self, n: &Node) -> Option<Span> {
        match n {
            Node::View(rel, p) => self.comps.get(rel)?.writable.get(p).copied(),
            _ => None,
        }
    }

    /// The handle number (0: a plain read) and whether reads go around the page cache.
    pub fn do_open(&mut self, ino: u64, flags: i32) -> Result<(u64, bool), i32> {
        let n = self.node(ino).ok_or(libc::ENOENT)?;
        if flags & libc::O_ACCMODE == libc::O_RDONLY {
            return Ok((0, self.writable(&n).is_some()));
        }
        if self.cfg.write == Write::Off {
            return Err(libc::EROFS);
        }
        let Node::View(rel, p) = n else { return Err(libc::EROFS) };
        let abs = self.abs(&rel);
        if linked(&self.src, &rel) {
            return Err(libc::ELOOP);
        }
        // Ranges from a fresh build of exactly these bytes: the cache goes by size and time.
        let before = fs::read(&abs).map_err(errno)?;
        self.comps.remove(&rel);
        if !self.ensure(&rel) {
            return Err(libc::ENOENT);
        }
        if fs::read(&abs).map_err(errno)? != before {
            return Err(libc::ESTALE);
        }
        let c = &self.comps[&rel];
        let s = *c.writable.get(&p).ok_or(libc::EACCES)?;
        let u = &c.units[s.unit];
        let lang = if u.kind == "sec" { "md" } else { model_for(&self.src, &rel).and_then(Result::ok).and_then(lang_of).ok_or(libc::EACCES)? };
        let trunc = flags & libc::O_TRUNC != 0;
        let h = Handle {
            ino,
            buf: if trunc { Vec::new() } else { before[s.a..s.z].to_vec() },
            dirty: trunc,
            hash: hash_of(&before),
            a: s.a,
            z: s.z,
            lang,
            okind: u.okind.clone(),
            level: u.level,
            parent: u.parent.map(|i| c.units[i].name.clone()),
            rel,
        };
        self.next_fh += 1;
        self.handles.insert(self.next_fh, h);
        Ok((self.next_fh, true))
    }

    pub fn do_write(&mut self, fh: u64, offset: i64, data: &[u8]) -> Result<u32, i32> {
        let max = self.cfg.max_file as usize;
        let h = self.handles.get_mut(&fh).ok_or(libc::EBADF)?;
        let a = usize::try_from(offset).map_err(|_| libc::EINVAL)?;
        let z = a.checked_add(data.len()).filter(|z| *z <= max).ok_or(libc::EFBIG)?;
        if h.buf.len() < z {
            h.buf.resize(z, 0);
        }
        h.buf[a..z].copy_from_slice(data);
        h.dirty = true;
        Ok(data.len() as u32)
    }

    pub fn do_resize(&mut self, ino: u64, fh: Option<u64>, size: u64) -> Result<(), i32> {
        if size > self.cfg.max_file {
            return Err(libc::EFBIG);
        }
        let mut done = false;
        for (n, h) in self.handles.iter_mut() {
            if fh.map_or(h.ino == ino, |f| f == *n) {
                h.buf.resize(size as usize, 0);
                h.dirty = true;
                done = true;
            }
        }
        if done {
            return Ok(());
        }
        // `truncate` by path: a whole write of its own.
        let (fh, _) = self.do_open(ino, libc::O_WRONLY)?;
        let r = self.do_resize(ino, Some(fh), size).and_then(|()| self.do_flush(fh));
        self.do_release(fh);
        r
    }

    /// Commit what the handle holds. A refused write leaves the source as it was.
    pub fn do_flush(&mut self, fh: u64) -> Result<(), i32> {
        let Some(mut h) = self.handles.remove(&fh) else { return Ok(()) };
        let r = if h.dirty { self.commit(fh, &mut h) } else { Ok(()) };
        self.handles.insert(fh, h);
        r
    }

    pub fn do_release(&mut self, fh: u64) {
        self.handles.remove(&fh);
    }

    fn commit(&mut self, fh: u64, h: &mut Handle) -> Result<(), i32> {
        let abs = self.abs(&h.rel);
        let refuse = |cfg: &Cfg, e: i32, why: &str| {
            log_line(cfg, &format!("write refused: {}: {why}", h.rel.display()));
            e
        };
        if linked(&self.src, &h.rel) {
            return Err(refuse(&self.cfg, libc::ELOOP, "a symbolic link"));
        }
        let old = fs::read(&abs).map_err(errno)?;
        if hash_of(&old) != h.hash {
            return Err(refuse(&self.cfg, libc::ESTALE, "the source changed since the open"));
        }
        let mut unit = h.buf.clone();
        // Without its last newline the unit would run into the next line.
        if !unit.is_empty() && !unit.ends_with(b"\n") && old[h.a..h.z].ends_with(b"\n") {
            unit.push(b'\n');
        }
        let new = [&old[..h.a], &unit, &old[h.z..]].concat();
        self.check(h, &old, &new, unit.len()).map_err(|why| refuse(&self.cfg, libc::EINVAL, &why))?;
        let cache = cache_base_in(&std::env::temp_dir()).map_err(|_| libc::EIO)?;
        let name = abs.file_name().ok_or(libc::EINVAL)?.to_string_lossy().to_string();
        fs::write(cache.join(format!("undo-{:016x}-{name}", hash_of(abs.as_os_str().as_encoded_bytes()))), &old).map_err(errno)?;
        let mode = fs::metadata(&abs).map_err(errno)?.permissions().mode();
        let tmp = abs.with_file_name(format!(".duckeyefs-{}-{fh}.tmp", std::process::id()));
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(errno)?;
        let put = f
            .write_all(&new)
            .and_then(|()| f.set_permissions(fs::Permissions::from_mode(mode)))
            .and_then(|()| f.sync_all())
            .map_err(errno)
            // Once more, as near the rename as it gets.
            .and_then(|()| if fs::read(&abs).map_err(errno)? == old { fs::rename(&tmp, &abs).map_err(errno) } else { Err(libc::ESTALE) });
        if let Err(e) = put {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        (h.hash, h.z, h.dirty) = (hash_of(&new), h.a + unit.len(), false);
        // Every view of the file, and of the folders over it, is built again on the next read.
        self.comps.retain(|k, _| !h.rel.starts_with(k));
        self.as_comps.retain(|(k, _), _| *k != h.rel);
        Ok(())
    }

    /// Why the new source must not replace the old one.
    fn check(&mut self, h: &Handle, old: &[u8], new: &[u8], len: usize) -> Result<(), String> {
        let text = std::str::from_utf8(new).map_err(|_| "not UTF-8 text")?;
        let lines: Vec<&str> = text.lines().collect();
        // The unit's first line, and its last in the new text.
        let first = old[..h.a].iter().filter(|b| **b == b'\n').count() + 1;
        let last = first + new[h.a..h.a + len].split_inclusive(|b| *b == b'\n').count().max(1) - 1;
        if h.lang == "md" {
            let odd = |b: &[u8]| String::from_utf8_lossy(b).lines().filter(|l| l.trim_start().starts_with("```") || l.trim_start().starts_with("~~~")).count() % 2 == 1;
            if odd(new) && !odd(old) {
                return Err("an open code fence".into());
            }
            let head = len > 0 && scan_md(&lines).0.iter().any(|x| x.0 == first && x.1 == h.level);
            return if head { Ok(()) } else { Err("the section heading is gone or changed its level".into()) };
        }
        let dir = cache_base_in(&std::env::temp_dir())?;
        let p_key = self.abs(&h.rel).to_string_lossy().to_string();
        let ext = h.rel.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
        let probe = dir.join(format!("check-{}-{:x}.{ext}", std::process::id(), hash_of(p_key.as_bytes())));
        let p = probe.to_string_lossy().to_string();
        load_exts(&self.db, &self.cfg);
        // A token the parser had to add (a missing `)`) has no text and no ERROR node.
        let errors = |db: &Connection, b: &[u8]| -> Result<i64, String> {
            fs::write(&probe, b).map_err(es)?;
            db.query_row(&format!("SELECT count(*) FROM read_ast({}, '{}') WHERE type = 'ERROR' OR (peek IS NULL AND descendant_count = 0)", lit(&p), h.lang), [], |r| r.get(0)).map_err(es)
        };
        let before = errors(&self.db, old)?;
        let after = errors(&self.db, new)?;
        let parsed = build_ast(&self.db, &p, h.lang);
        let _ = fs::remove_file(&probe);
        if after > before {
            return Err(format!("{after} syntax errors, {before} before"));
        }
        let c = parsed?;
        let kept = len > 0
            && c.units.iter().any(|u| {
                u.okind == h.okind
                    && u.level == h.level
                    && u.parent.map(|i| c.units[i].name.clone()) == h.parent
                    && u.start.is_some_and(|s| (first..=last).contains(&doc_start(&lines, s as usize, h.lang)))
            });
        if kept {
            Ok(())
        } else {
            Err(format!("the {} is gone or changed its kind", h.okind))
        }
    }
}
