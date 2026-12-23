//! A markdown file's front matter shows in the Doc view, as the CLI's plain view shows it.
//! duckeye's HTML carries it in a `<script>`, which a page does not show.
//!
//! Run: DUCKDB_LIB_DIR=<x86 engine>/src LD_LIBRARY_PATH=<same> cargo test -p duckeye-app
use duckeye_app::{dispatch, AppState};
use serde_json::{json, Value};

/// Opens `text` as the markdown file `name`, in Doc, with the given Doc format.
fn open(state: &AppState, dir: &std::path::Path, name: &str, text: &str, output: &str) -> Value {
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    let a = json!({ "share": { "kind": "file", "path": path.display().to_string(), "mime": "text/markdown", "name": name },
        "output": output, "reading": true, "codeFormat": "view", "logFormat": "view", "codeVariant": "definitions", "logVariant": "sections", "logHide": "", "mode": "doc",
        "dataOutput": "view", "dataVariant": "table", "vizOutput": "view", "vizChart": "auto",
        "vizX": "", "vizY": "", "vizS": "", "vizBy": "", "rowLimit": 1000, "more": 0, "style": "deepfield", "theme": "auto",
        "assetOrigin": "http://tauri.localhost", "query": "", "parseAs": "", "original": false, "held": [], "localNetwork": true });
    dispatch(state, "open_share", a).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// The text of the view's front matter block.
fn shown_front_matter(view: &Value) -> &str {
    let d = view["document"].as_str().unwrap();
    let open = "<pre class=\"frontmatter\">";
    let from = d.find(open).unwrap_or_else(|| panic!("no visible front matter: {}", &d[d.find("<article").unwrap_or(0)..])) + open.len();
    &d[from..from + d[from..].find("</pre>").unwrap()]
}

#[test]
fn front_matter_shows_in_the_doc_view() {
    let dir = std::env::temp_dir().join(format!("duckeye-app-frontmatter-{}", std::process::id()));
    // Files go in the cache's shared/ folder: SQL reads only the copy folders (#137).
    let cache = dir.clone();
    let dir = cache.join("shared");
    std::fs::create_dir_all(&dir).unwrap();
    let state = AppState::new(Ok(cache.clone()), None);

    // YAML, with text that must be escaped and must not end the block early.
    let view = open(&state, &dir, "y.md", "---\ntitle: \"Ducks & <b>geese</b> </script>\"\ntags: [pond]\n---\n\n# Head\n\ntext\n", "view");
    let fm = shown_front_matter(&view);
    assert!(fm.contains("title: &quot;Ducks &amp; &lt;b&gt;geese&lt;/b&gt; &lt;/script&gt;&quot;") && fm.contains("tags: [pond]"), "{fm}");
    assert!(!view["document"].as_str().unwrap().contains("vnd.frontmatter"), "shown once, as the pre");
    assert!(view["document"].as_str().unwrap().contains(">Head</h1>"), "the body follows");

    // The writer also escapes a comment opener; the page shows what the file says.
    let view = open(&state, &dir, "c.md", "---\nnote: \"<!--x\"\n---\n\n# Head\n", "view");
    let fm = shown_front_matter(&view);
    assert!(fm.contains("note: &quot;&lt;!--x&quot;"), "{fm}");

    let view = open(&state, &dir, "t.md","+++\ntitle = \"Teal\"\n+++\n\n# Head\n", "view");
    assert!(shown_front_matter(&view).contains("title = &quot;Teal&quot;"), "{}", view["document"]);

    // The HTML format is duckeye's HTML as code: it keeps the script.
    let view = open(&state, &dir, "h.md", "---\ntitle: Teal\n---\n\n# Head\n", "html");
    assert!(view["shown"].as_str().unwrap().starts_with("<script type=\"application/vnd.frontmatter+yaml\">"), "{}", view["shown"]);
    assert!(!view["document"].as_str().unwrap().contains("<pre class=\"frontmatter\">"), "{}", view["document"]);

    // No front matter: duckeye's HTML is in the page byte for byte, with nothing before it.
    let view = open(&state, &dir, "n.md", "# Head\n\ntext\n\n---\n\nmore\n", "view");
    let (d, body) = (view["document"].as_str().unwrap(), view["shown"].as_str().unwrap());
    assert!(body.starts_with("<h1") && d.contains(body), "unchanged: {body}");
    assert!(!d.contains("<pre class=\"frontmatter\">"));
    std::fs::remove_dir_all(&cache).ok();
}
