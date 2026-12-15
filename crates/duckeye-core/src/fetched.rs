//! The copies a fetch saves, and when they go (#112 F2, #113).
//!
//! A copy stays while it is on screen, while its database is attached (SQLite reopens it by
//! path), or while a history or Recent entry points at it. The next open removes the rest, so
//! at most 50 history and 20 Recent entries hold copies; each fetch is already size-capped.
use std::path::{Path, PathBuf};

/// Removes `dir`'s files that are neither in `keep` nor in `held`.
pub fn remove_other_fetches(dir: &Path, keep: &[&Path], held: &[String]) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if !keep.contains(&p.as_path()) && !held.iter().any(|h| Path::new(h) == p) {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

/// Where a fetch saves its copy: `page-<id>-<tag>.<ext>`. The tag comes from the clock and a
/// counter, so a name is never given out twice, not after a restart, and not after Clear cache
/// removed the file an old history entry still points at (#115).
pub fn fetch_path(dir: &Path, id: u64, ext: &str) -> PathBuf {
    unique_path(dir, &format!("page-{id}"), ext)
}

/// `<stem>-<tag>.<ext>` in `dir`: a name no earlier call returned and no file holds.
pub fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    loop {
        let p = dir.join(format!("{stem}-{nanos:x}{:x}.{ext}", SEQ.fetch_add(1, Ordering::Relaxed)));
        if !p.exists() { return p; }
    }
}

/// The most the copies in one folder may hold in all (#114). Each copy is capped at 256 MiB
/// already; this keeps a long history from holding 70 of them.
pub const MAX_TOTAL_BYTES: u64 = 1 << 30;

/// Removes the oldest files of `dir` until the rest hold at most `max` bytes. A file in `keep`
/// (on screen) or in `pinned` (the attached database) stays, even over the cap.
pub fn cap_total(dir: &Path, keep: &[&Path], pinned: &[String], max: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = entries.flatten()
        .filter_map(|e| { let m = e.metadata().ok()?; m.is_file().then(|| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), e.path())) })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();   // oldest first
    for (_, len, p) in files {
        if total <= max { break; }
        if keep.contains(&p.as_path()) || pinned.iter().any(|h| Path::new(h) == p) { continue; }
        if std::fs::remove_file(&p).is_ok() { total -= len; }
    }
}
