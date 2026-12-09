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

/// Where a fetch saves its copy: page-<id>.<ext>, or the next id whose name is free. Ids restart
/// with the app, and a kept copy outlives it.
pub fn fetch_path(dir: &Path, id: u64, ext: &str) -> PathBuf {
    (id..).map(|i| dir.join(format!("page-{i}.{ext}"))).find(|p| !p.exists()).expect("a free name")
}
