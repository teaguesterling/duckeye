//! `dispatch` takes what `invoke` sends in dist/app.js: the command's name and its argument
//! object, with Tauri's camelCase keys. cosmic-duckeye calls only `dispatch`, so a key that does
//! not match here breaks the desktop app while Android still works.
//!
//! Each object below is copied from an `invoke(...)` call in dist/app.js; `args()` is app.js:91-94
//! with the DEFAULTS of app.js:57
//! (line numbers as at 4c1cab0; main added codeFormat, logFormat, codeVariant, logVariant and logHide to args() (#149), and held and localNetwork to open_share). Each call must reach its command: an argument error fails.
//!
//! Run: DUCKDB_LIB_DIR=<x86 engine>/src LD_LIBRARY_PATH=<same> cargo test -p duckeye-app
use duckeye_app::{dispatch, AppState};
use serde_json::{json, Value};

/// app.js's `args()` with its defaults, and `mode` as given.
fn args(mode: &str) -> Value {
    json!({ "output": "view", "reading": true, "codeFormat": "view", "logFormat": "view", "codeVariant": "definitions", "logVariant": "sections", "logHide": "", "mode": mode,
        "dataOutput": "view", "dataVariant": "table", "vizOutput": "view", "vizChart": "auto",
        "vizX": "", "vizY": "", "vizS": "", "vizBy": "", "rowLimit": 1000, "more": 0, "style": "deepfield", "theme": "auto", "assetOrigin": "http://tauri.localhost",
        "query": "", "parseAs": "", "original": false })
}

fn with(mut a: Value, k: &str, v: Value) -> Value { a[k] = v; a }

fn ok(state: &AppState, cmd: &str, a: Value) -> Value {
    match dispatch(state, cmd, a.clone()) {
        Ok(v) => v,
        Err(e) => panic!("{cmd} {a}: {e}"),
    }
}

#[test]
fn each_command_takes_the_object_app_js_sends() {
    let dir = std::env::temp_dir().join(format!("duckeye-app-dispatch-{}", std::process::id()));
    // Shares are saved in the cache's shared/ folder: SQL reads only the copy folders (#137).
    std::fs::create_dir_all(dir.join("shared")).unwrap();
    let csv = dir.join("shared").join("trips.csv");
    std::fs::write(&csv, "city,fare\nOslo,12\nBergen,30\nOslo,7\n").unwrap();
    let html = dir.join("shared").join("page.html");
    std::fs::write(&html, "<html><body><table><tr><th>city</th><th>fare</th></tr><tr><td>Oslo</td><td>12</td></tr></table></body></html>").unwrap();
    let state = AppState::new(Ok(dir.clone()), None);
    let csv_path = csv.display().to_string();
    let html_path = html.display().to_string();

    // app.js:1148 invoke('open_share', { share, ...args() }); share is Bridge.kt's JSON.
    let share = json!({ "kind": "file", "path": csv_path, "mime": "text/csv", "name": "trips.csv" });
    let mut open = args("data");
    open["share"] = share;
    open["held"] = json!([]);
    open["localNetwork"] = json!(true);
    let view = ok(&state, "open_share", open);
    assert_eq!(view["title"], "trips.csv", "{view}");
    assert!(view["document"].as_str().is_some_and(|d| d.contains("Bergen")), "the table is in the view document");
    assert_eq!(view["about"]["rows"], 3);

    // app.js:528 and :1187 invoke('render', args())
    let view = ok(&state, "render", with(args("data"), "query", json!("FROM data WHERE city = 'Oslo'")));
    assert_eq!(view["about"]["matching"], 2, "{}", view["about"]);

    // app.js:356 and :953 invoke('columns', { query, parseAs, reading })
    let cols = ok(&state, "columns", json!({ "query": "", "parseAs": "", "reading": true }));
    assert_eq!(cols.as_array().map(Vec::len), Some(2), "{cols}");

    // app.js:376 invoke('complete', { sql: before, parseAs, reading })
    let done = ok(&state, "complete", json!({ "sql": "SELECT ci", "parseAs": "", "reading": true }));
    assert!(done.is_array(), "{done}");

    // app.js:1550 invoke('ai_prompt', { goal, parseAs, reading })
    let prompt = ok(&state, "ai_prompt", json!({ "goal": "fare by city", "parseAs": "", "reading": true }));
    assert!(prompt.as_str().is_some_and(|p| p.contains("fare by city")), "{prompt}");

    // app.js:729 invoke('apply_edit', { text })
    assert_eq!(ok(&state, "apply_edit", json!({ "text": "city,fare\nOslo,1\n" })), Value::Null);

    // app.js:830 invoke('page_tables', { path })
    let tables = ok(&state, "page_tables", json!({ "path": html_path }));
    let index = tables[0]["index"].clone();
    assert_eq!(tables.as_array().map(Vec::len), Some(1), "{tables}");

    // app.js:822 invoke('extract_query', { path, kind, table }); app.js:828 leaves out table.
    let sql = ok(&state, "extract_query", json!({ "path": html_path, "kind": "table", "table": index }));
    assert!(sql.as_str().is_some_and(|s| s.contains("city")), "{sql}");
    let links = ok(&state, "extract_query", json!({ "path": html_path, "kind": "links" }));
    assert!(links.is_string(), "{links}");

    // app.js:1473 invoke('close_source') and app.js:1273 invoke('self_test'): no object.
    assert_eq!(ok(&state, "close_source", Value::Null), Value::Null);
    let st = ok(&state, "self_test", Value::Null);
    let sha = st["sha256"].as_str().unwrap_or_default();
    assert_eq!(sha.len(), 64, "{st}");
    println!("self_test sha256 {sha} matches {} expected {}", st["matches"], st["expected"]);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_wrong_call_says_which_command_and_why() {
    let state = AppState::new(Err("no cache".into()), None);
    let e = dispatch(&state, "open_file", json!({})).unwrap_err();
    assert!(e.contains("open_file"), "{e}");
    // A missing key is an argument error that names the command and the key.
    let e = dispatch(&state, "page_tables", json!({ "file": "x" })).unwrap_err();
    assert!(e.starts_with("page_tables: ") && e.contains("path"), "{e}");
    // snake_case keys are not what Tauri takes either.
    let e = dispatch(&state, "columns", json!({ "query": "", "parse_as": "", "reading": true })).unwrap_err();
    assert!(e.contains("parseAs"), "{e}");
    // The app's cache error is given when a command needs the cache.
    assert_eq!(dispatch(&state, "self_test", Value::Null).unwrap_err(), "no cache");
}

/// The desktop app serves dist/ at a custom scheme (WebKitGTK cannot take http as one), so
/// location.origin is e.g. duckeye://localhost. Any <scheme>://<host> opens; the character set
/// still keeps the origin from breaking out of fonts.css's url(...).
#[test]
fn a_custom_scheme_origin_opens_and_a_bad_one_does_not() {
    let dir = std::env::temp_dir().join(format!("duckeye-app-origin-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let state = AppState::new(Ok(dir.clone()), None);
    let open = |origin: &str| {
        let mut a = with(args("doc"), "assetOrigin", json!(origin));
        a["share"] = json!({ "kind": "text", "text": "# Hello\n\nworld" });
        a["held"] = json!([]);
        a["localNetwork"] = json!(true);
        dispatch(&state, "open_share", a)
    };
    for good in ["duckeye://localhost", "tauri://localhost", "http://tauri.localhost", "https://tauri.localhost:8443"] {
        let v = open(good).unwrap_or_else(|e| panic!("{good}: {e}"));
        assert!(v["document"].as_str().is_some_and(|d| d.contains(good)), "{good}: the fonts' URLs use the origin");
    }
    for bad in ["localhost", "://localhost", "duckeye://", "1x://localhost", "duckeye://local'host", "duckeye://a) ;b", "duckeye://a\"b"] {
        let e = open(bad).expect_err(bad);
        assert!(e.contains("bad asset origin"), "{bad}: {e}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// The gallery's Download (#93): app.js's invoke('fetch_image', { url, link, localNetwork }).
#[test]
fn fetch_image_takes_the_object_app_js_sends() {
    use std::io::{Read, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/duck.png", server.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut s, _) = server.accept().unwrap();
        let _ = s.read(&mut [0u8; 2048]);
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 4\r\nConnection: close\r\n\r\nduck").unwrap();
    });
    let state = AppState::new(Err("no cache".into()), None);
    let got = ok(&state, "fetch_image", json!({ "url": url, "link": false, "localNetwork": true }));
    assert_eq!(got, json!({ "mime": "image/png", "base64": "ZHVjaw==" }));
    let e = dispatch(&state, "fetch_image", json!({ "url": "file:///etc/hosts", "link": false, "localNetwork": true })).unwrap_err();
    assert_eq!(e, "not a web address");
}

/// "Parsed as" DuckDB or SQLite (#110): app.js's invoke('as_database', { parseAs }).
#[test]
fn as_database_takes_the_object_app_js_sends() {
    let dir = std::env::temp_dir().join(format!("duckeye-app-asdb-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let state = AppState::new(Ok(dir.clone()), None);
    let ask = |kind: &str| dispatch(&state, "as_database", json!({ "parseAs": kind }));
    assert_eq!(ask("duckdb").unwrap_err(), "no file is open");
    std::fs::create_dir_all(dir.join("shared")).unwrap();   // SQL reads only the copy folders (#137)
    let file = dir.join("shared").join("trips.csv");
    std::fs::write(&file, "city,fare\nOslo,12\n").unwrap();
    let path = file.display().to_string();
    let mut open = args("data");
    open["share"] = json!({ "kind": "file", "path": path, "mime": "text/csv", "name": "trips.csv" });
    open["held"] = json!([]);
    open["localNetwork"] = json!(true);
    ok(&state, "open_share", open);
    // The file on screen is not a database (#106), then it is one.
    assert!(ask("duckdb").unwrap_err() != "unknown command: as_database");
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../duckeye-core/tests/fixtures/storage-v1.duckdb"), &file).unwrap();
    let got = ask("duckdb").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(got["path"], path, "{got}");
    assert!(got["mime"].is_string() && got["name"].is_string(), "{got}");
    std::fs::remove_dir_all(&dir).ok();
}
