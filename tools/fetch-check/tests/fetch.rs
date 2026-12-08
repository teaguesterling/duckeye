//! fetch() against local servers that send raw HTTP/1.1 responses.
//! #77: a chunked body that ends with a trailer field must fetch in full. The other tests pin what
//! fetch already does, so a change of HTTP client cannot change it silently.
use duckeye_core::source::DbKind;
use fetch_check::fetch::{fetch, Fetched};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicU64, Ordering};

/// Serves each response in turn, one per connection, and returns the server's base URL.
fn serve(responses: Vec<Vec<u8>>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for r in responses {
            let Ok((mut s, _)) = l.accept() else { return };
            let mut buf = [0u8; 4096];
            let mut req = Vec::new();
            while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut buf) { Ok(0) | Err(_) => break, Ok(n) => req.extend_from_slice(&buf[..n]) }
            }
            let _ = s.write_all(&r);
        }
    });
    base
}

fn dir() -> std::path::PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let d = std::env::temp_dir().join(format!("fetch-check-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&d).unwrap();
    d
}

const PAGE: &str = "<html><body><h1>Pot pie</h1></body></html>";

#[test]
fn a_chunked_body_with_a_trailer_fetches_in_full() {
    // As delish.com sends it over HTTP/1.1 (#77): "trailer: server-timing", then the field after the last chunk.
    let body = format!("{:x}\r\n{PAGE}\r\n0\r\nserver-timing: rtt; dur=4.256\r\n\r\n", PAGE.len());
    let r = format!("HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ntransfer-encoding: chunked\r\ntrailer: server-timing\r\nconnection: close\r\n\r\n{body}");
    let base = serve(vec![r.into_bytes()]);
    let (path, _, _) = fetch(&format!("{base}/recipe"), &dir(), 1, false, false).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), PAGE);
}

#[test]
fn a_chunked_body_without_a_trailer_fetches() {
    let r = format!("HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n{:x}\r\n{PAGE}\r\n0\r\n\r\n", PAGE.len());
    let base = serve(vec![r.into_bytes()]);
    let (path, _, url) = fetch(&format!("{base}/a"), &dir(), 1, false, false).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), PAGE);
    assert_eq!(url, format!("{base}/a"));
}

#[test]
fn a_refusing_site_gives_the_blocked_prefix_app_js_looks_for() {
    let r = "HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
    let base = serve(vec![r.into()]);
    let e = fetch(&format!("{base}/"), &dir(), 1, false, false).unwrap_err();
    assert!(e.starts_with("blocked 403:"), "{e}");
}

#[test]
fn a_redirect_is_followed_and_the_final_url_returned() {
    let base = serve(vec![
        b"HTTP/1.1 302 Found\r\nlocation: /b\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_vec(),
        format!("HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{PAGE}", PAGE.len()).into_bytes(),
    ]);
    let (path, _, url) = fetch(&format!("{base}/a"), &dir(), 1, false, false).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(url, format!("{base}/b"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), PAGE);
}

#[test]
fn a_link_to_a_database_is_saved_as_one() {
    // As koowee.org serves pond-sightings.duckdb (2026-12-04): its own type, not a page's.
    let mut db = vec![0u8; 64]; db[8..12].copy_from_slice(b"DUCK");
    let mut r = format!("HTTP/1.1 200 OK\r\ncontent-type: application/vnd.duckdb\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", db.len()).into_bytes();
    r.extend_from_slice(&db);
    let base = serve(vec![r]);
    let (path, what, _) = fetch(&format!("{base}/pond-sightings.duckdb"), &dir(), 1, false, false).unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(what, Fetched::Database(DbKind::DuckDb)));
    assert_eq!(path.extension().unwrap(), "duckdb");
    assert_eq!(std::fs::read(path).unwrap(), db, "the bytes as sent");
    // octet-stream says nothing: the final path decides.
    let mut r = b"HTTP/1.1 200 OK\r\ncontent-type: application/octet-stream\r\ncontent-length: 32\r\nconnection: close\r\n\r\n".to_vec();
    r.extend_from_slice(b"SQLite format 3\0............... ");   // 16 bytes of magic, then filler
    let base = serve(vec![r]);
    let (path, what, _) = fetch(&format!("{base}/data/birds.sqlite"), &dir(), 2, false, false).unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(what, Fetched::Database(DbKind::Sqlite)));
    assert_eq!(path.extension().unwrap(), "sqlite");
}

#[test]
fn a_database_over_the_cap_is_refused() {
    let r = format!("HTTP/1.1 200 OK\r\ncontent-type: application/vnd.sqlite3\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", 300u64 * 1024 * 1024);
    let base = serve(vec![r.into_bytes()]);
    let e = fetch(&format!("{base}/big.sqlite"), &dir(), 1, false, false).unwrap_err();
    assert!(e.contains("duckeye opens at most 256 MiB"), "{e}");
}

#[test]
fn a_declared_size_over_the_cap_is_refused() {
    let r = format!("HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", 300u64 * 1024 * 1024);
    let base = serve(vec![r.into_bytes()]);
    let e = fetch(&format!("{base}/"), &dir(), 1, false, false).unwrap_err();
    assert!(e.contains("duckeye opens at most 256 MiB"), "{e}");
}

#[test]
fn a_link_refuses_http_and_does_not_connect() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let e = fetch(&format!("http://{}/", l.local_addr().unwrap()), &dir(), 1, true, false).unwrap_err();
    assert!(e.starts_with("fetch failed"), "{e}");
    assert!(l.accept().is_err(), "a link over http must not reach the server");
}

/// #78 (Teague, 2026-11-23): a local-network host is not refused any more; without Android's
/// permission it is the page's cue to ask, at once and before any connection (a blocked TCP connect
/// on Android 17 would only time out). A shared page and a link are treated the same.
#[test]
fn a_local_network_host_asks_before_it_connects() {
    for link in [false, true] {
        let t = std::time::Instant::now();
        let e = fetch("https://10.255.255.1:9/", &dir(), 1, link, false).unwrap_err();
        assert!(e.starts_with("local-network 10.255.255.1 10.255.255.1"), "link {link}: {e}");
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "link {link}: it connected first ({:?})", t.elapsed());
    }
}

/// #78, loopback (Teague, 2026-11-23): a link may not reach this phone itself, and it does not
/// connect. A shared address on loopback still opens: the server here speaks no TLS, so that fetch
/// fails, but only after it connected.
#[test]
fn a_link_refuses_loopback_and_a_share_reaches_it() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    l.set_nonblocking(true).unwrap();
    let e = fetch(&format!("https://127.0.0.1:{port}/"), &dir(), 1, true, true).unwrap_err();
    assert!(e.contains("127.0.0.1") && !e.starts_with("fetch failed") && !e.starts_with("local-network"), "{e}");
    assert!(l.accept().is_err(), "a link must not reach loopback");
    l.set_nonblocking(false).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { if let Ok((mut s, _)) = l.accept() { tx.send(()).unwrap(); let _ = s.write_all(b"not tls\r\n\r\n"); } });
    let e = fetch(&format!("https://127.0.0.1:{port}/"), &dir(), 1, false, false).unwrap_err();
    assert!(rx.recv_timeout(std::time::Duration::from_secs(5)).is_ok(), "a share never reached 127.0.0.1: {e}");
}

/// CISO ruling (MEDIUM, 2026-12-07): the type or the path only names a database; the bytes decide.
/// Without this, any response with a database's name reaches ATTACH, which parses it as one.
#[test]
fn a_response_named_as_a_database_must_hold_a_databases_bytes() {
    let page = "<html><body>not a database</body></html>";
    for (ctype, path) in [("application/vnd.duckdb", "/a.duckdb"), ("application/octet-stream", "/b.sqlite"), ("application/vnd.sqlite3", "/c.db3")] {
        let r = format!("HTTP/1.1 200 OK\r\ncontent-type: {ctype}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}", page.len());
        let base = serve(vec![r.into_bytes()]);
        let e = fetch(&format!("{base}{path}"), &dir(), 3, false, false).unwrap_err();
        assert!(e.contains("is not a database"), "{ctype} {path}: {e}");
    }
    // A workbook is a zip: PK\x03\x04.
    let r = format!("HTTP/1.1 200 OK\r\ncontent-type: application/octet-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}", page.len());
    let e = fetch(&format!("{}/d.xlsx", serve(vec![r.into_bytes()])), &dir(), 4, false, false).unwrap_err();
    assert!(e.contains("is not a database"), "{e}");
}
