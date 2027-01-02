//! Fetch a shared page. No cookies; the bytes are written unchanged, so DuckDB's
//! HTML reader sees the page's own charset declaration.
use duckeye_core::{reader::{check_size, reader_for_page, Reader, MAX_BYTES}, share::offers_browser_view, source::{by_response, magic_matches, suffix, DbKind}};
use std::{io::Read, path::{Path, PathBuf}, time::Duration};

const UA: &str = "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Mobile Safari/537.36 duckeye";

/// What a fetch saved: a page for a reader, or a database (source::by_response) to attach READ_ONLY.
#[derive(Debug)]
pub enum Fetched { Page(Reader), Database(DbKind) }

/// Returns the saved file, what it is, and the final URL after redirects (the view's `<base>`).
/// `id` makes the file name unique, so two fetches in flight never share a file.
/// `link`: the address came from a link or selected text (Teague, 2026-11-12): https only, redirects
/// included. `granted`: Android's ACCESS_LOCAL_NETWORK is held (#78). Without it, a connection to a
/// local-network address fails at once with "local-network <host> <address>" (share::local_network_addrs
/// as the resolver, on every connection and redirect), the page's cue to ask for the permission.
/// `alone`: the address was typed alone (no other words): http and the local network stay, but never this phone itself (#160).
pub fn fetch(url: &str, dir: &Path, id: u64, link: bool, granted: bool) -> Result<(PathBuf, Fetched, String), String> {
    fetch_as(url, dir, id, link, false, granted)
}

/// `fetch`, for an address that may have been typed alone (`alone`, above).
pub fn fetch_as(url: &str, dir: &Path, id: u64, link: bool, alone: bool, granted: bool) -> Result<(PathBuf, Fetched, String), String> {
    let resp = match agent(url, link, alone, granted).get(url).call() {
        Ok(r) => r,
        // "blocked <code>:" is the page's cue to offer the browser view (app.js).
        Err(ureq::Error::StatusCode(code)) if offers_browser_view(code) => {
            return Err(format!("blocked {code}: the site refused duckeye's fetch (status {code}). Sites like this screen out apps or need a login."))
        }
        // "local-network <host> <address>" is the page's cue to ask Android (app.js), never "fetch failed".
        Err(ureq::Error::Io(e)) if e.kind() == std::io::ErrorKind::PermissionDenied && e.to_string().starts_with("local-network ") => {
            return Err(format!("{e}: duckeye needs Android's permission to reach your local network"))
        }
        // A link to this phone itself (#78, Teague 2026-11-23): a plain refusal, not a fetch fault.
        Err(ureq::Error::Io(e)) if e.kind() == std::io::ErrorKind::PermissionDenied => return Err(e.to_string()),
        Err(e) => return Err(format!("fetch failed: {e}")),
    };
    let final_url = ureq::ResponseExt::get_uri(&resp).to_string();
    let header = |name: &str| resp.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
    let content_type = header("Content-Type");
    let what = match by_response(content_type.as_deref(), &final_url) {
        Some(kind) => Fetched::Database(kind),
        None => Fetched::Page(reader_for_page(content_type.as_deref(), &final_url)?),
    };
    if let Some(len) = header("Content-Length").and_then(|v| v.parse::<u64>().ok()) {
        check_size(len)?;
    }
    let mut bytes = Vec::new();
    // into_with_config() has no limit of its own (into_reader() stops at 10 MB); take() is the cap.
    resp.into_body()
        .into_with_config()
        .reader()
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("fetch failed while reading: {e}"))?;
    check_size(bytes.len() as u64)?;
    // The type or the path only names a database; ATTACH must not parse bytes that are not one.
    if let Fetched::Database(kind) = what {
        if !magic_matches(kind, &bytes) { return Err(format!("{final_url} is not a database: its first bytes are not a {} file's.", suffix(kind))); }
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let ext = match what { Fetched::Page(reader) => duckeye_core::reader::cache_ext(reader, &final_url), Fetched::Database(kind) => suffix(kind).to_string() };
    let path = duckeye_core::fetched::fetch_path(dir, id, &ext);
    std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    Ok((path, what, final_url))
}

/// Whether a typed query may offer `url` (#134): checked before the user is asked.
pub fn check_typed(url: &str) -> Result<(), String> {
    let uri: ureq::http::Uri = url.parse().map_err(|_| format!("{url} is not a web address duckeye can read"))?;
    let (Some(host), Some(authority)) = (uri.host(), uri.authority()) else { return Err(format!("{url} has no host")) };
    // A name before @ reads as the host and is not (share::url_host drops it).
    if authority.as_str().contains('@') { return Err(format!("{url}: an address with a user name is not read")); }
    // No DNS before the yes: a literal address is checked as itself, a name by its spelling
    // (192.0.2.1 stands for "not looked up yet"). The fetch looks it up and checks the result.
    let unresolved = |netloc: &str| Ok(vec![netloc.parse().unwrap_or_else(|_| std::net::SocketAddr::from(([192, 0, 2, 1], 443)))]);
    public(host, uri.port_u16().unwrap_or(443), unresolved).map(|_| ()).map_err(|e| e.to_string())
}

fn lookup(netloc: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
    std::net::ToSocketAddrs::to_socket_addrs(netloc).map(|a| a.collect())
}

/// An address is this device's own when a socket can bind to it (#134, #129).
fn held(ip: std::net::IpAddr) -> bool { std::net::UdpSocket::bind((ip, 0)).is_ok() }

/// share::public_addrs, with `held` as the device's own addresses.
fn public(host: &str, port: u16, lookup: impl Fn(&str) -> std::io::Result<Vec<std::net::SocketAddr>>) -> std::io::Result<Vec<std::net::SocketAddr>> {
    duckeye_core::share::public_addrs(&format!("{host}:{port}"), lookup, held)
}

/// A confirmed URL's bytes, as a copy in `dir` (#134): DuckDB reads the copy, never the web.
/// The resolver checks every connection, redirects included; https only, redirects included.
pub fn fetch_typed(url: &str, dir: &Path, name: &str) -> Result<PathBuf, String> {
    let host = url.parse::<ureq::http::Uri>().ok().and_then(|u| u.host().map(str::to_string)).ok_or_else(|| format!("{url} has no host"))?;
    let resp = match build(true, LocalNetwork { granted: false, link: true, typed: Some(host), home: None }).get(url).call() {
        Ok(r) => r,
        Err(ureq::Error::StatusCode(code)) => return Err(format!("{url}: HTTP {code}")),
        Err(ureq::Error::Io(e)) if e.kind() == std::io::ErrorKind::PermissionDenied => return Err(e.to_string()),
        Err(e) => return Err(format!("fetch failed: {e}")),
    };
    let mut bytes = Vec::new();
    resp.into_body().into_with_config().reader().take(MAX_BYTES + 1).read_to_end(&mut bytes)
        .map_err(|e| format!("fetch failed while reading: {e}"))?;
    check_size(bytes.len() as u64)?;
    // DuckDB picks a reader by the file's suffixes (.csv, .csv.gz, .parquet): keep the address's.
    let file = duckeye_core::reader::url_path(url).rsplit('/').next().unwrap_or("");
    let ext: String = file.split_once('.').map(|(_, e)| e).unwrap_or("").chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.').collect();
    let path = dir.join(if ext.is_empty() || ext.len() > 40 { name.to_string() } else { format!("{name}.{ext}") });
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    Ok(path)
}

/// The one agent for every fetch: `link` is https only and never this phone itself; the resolver
/// checks every connection, redirects included. The grant is for `url`'s host: a redirect to
/// another host must be a public one.
fn agent(url: &str, link: bool, alone: bool, granted: bool) -> ureq::Agent {
    // `alone` takes the link's refusal of this phone itself, not its https rule.
    build(link, LocalNetwork { granted, link: link || alone, typed: None, home: Some(home_of(url)) })
}

/// The host a grant covers. An address that does not parse has none, and no host equals "": every
/// host then has to be public (fail closed).
fn home_of(url: &str) -> String {
    url.parse::<ureq::http::Uri>().ok().and_then(|u| u.host().map(str::to_string)).unwrap_or_default()
}

fn build(https_only: bool, resolver: LocalNetwork) -> ureq::Agent {
    // No proxy from the environment: through a proxy, the resolver would check the proxy's address.
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(UA)
        .proxy(None)
        .https_only(https_only)
        .build();
    ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::new(), resolver)
}

/// The gallery's Download (#75; #93 review F1, CISO S3): an image, with the guard kind of the
/// page it came from (`link` as a tap on that page's links gets it) and the same resolver as a
/// page fetch. Only `image/*`, at most 25 MB. Returns the bytes and their MIME type.
pub const IMAGE_MAX: u64 = 25 * 1024 * 1024;
pub fn fetch_image(url: &str, link: bool, granted: bool) -> Result<(Vec<u8>, String), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) { return Err("not a web address".into()); }
    let resp = match agent(url, link, false, granted).get(url).call() {
        Ok(r) => r,
        Err(ureq::Error::StatusCode(code)) => return Err(format!("HTTP {code}")),
        Err(ureq::Error::Io(e)) if e.kind() == std::io::ErrorKind::PermissionDenied => return Err(e.to_string()),
        Err(e) => return Err(format!("fetch failed: {e}")),
    };
    let mime = resp.headers().get("Content-Type").and_then(|v| v.to_str().ok()).unwrap_or("")
        .split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if !mime.starts_with("image/") { return Err(format!("not an image ({mime})")); }
    let mut bytes = Vec::new();
    resp.into_body().into_with_config().reader().take(IMAGE_MAX + 1).read_to_end(&mut bytes)
        .map_err(|e| format!("fetch failed while reading: {e}"))?;
    if bytes.len() as u64 > IMAGE_MAX { return Err("larger than 25 MB".into()); }
    Ok((bytes, mime))
}

/// The resolver: every connection, redirects included, goes to a local-network address only with
/// the permission (share::local_network_addrs), and only to the addresses it checked.
#[derive(Debug)]
struct LocalNetwork { granted: bool, link: bool, typed: Option<String>, home: Option<String> }

impl ureq::unversioned::resolver::Resolver for LocalNetwork {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        _config: &ureq::config::Config,
        _timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let host = uri.host().ok_or(ureq::Error::HostNotFound)?;
        let port = uri.port_u16().unwrap_or(if uri.scheme_str() == Some("http") { 80 } else { 443 });
        let netloc = format!("{host}:{port}");
        // The yes named one host (#134): a redirect may not leave it.
        if let Some(asked) = self.typed.as_deref().filter(|asked| !asked.eq_ignore_ascii_case(host)) {
            return Err(ureq::Error::Io(std::io::Error::new(std::io::ErrorKind::PermissionDenied,
                format!("{asked} sent a redirect to {host}: duckeye reads only from the host you said yes to"))));
        }
        // The grant and the reader's own reach cover the host that was opened, not where it redirects to:
        // another host must resolve to public addresses only.
        if let Some(home) = self.home.as_deref().filter(|home| !home.eq_ignore_ascii_case(host)) {
            let addrs = public(host, port, lookup).map_err(|e| ureq::Error::Io(match e.kind() {
                std::io::ErrorKind::PermissionDenied => std::io::Error::new(e.kind(), format!("{home} sent a redirect to {host}, which is this phone itself or on your local network: duckeye does not follow it")),
                _ => e,
            }))?;
            let mut out = self.empty();
            for a in addrs.into_iter().take(16) { out.push(a); }
            return Ok(out);
        }
        let addrs = if self.typed.is_some() { public(host, port, lookup) } else { duckeye_core::share::local_network_addrs_own(&netloc, self.granted, self.link, lookup, held) }
            .map_err(ureq::Error::Io)?;
        let mut out = self.empty();
        // ResolvedSocketAddrs holds 16 addresses; push past that would panic.
        for a in addrs.into_iter().take(16) {
            out.push(a);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ureq::unversioned::{resolver::Resolver, transport::{time, NextTimeout}};

    /// ureq asks the resolver for every hop of a redirect (#134): the yes named one host.
    #[test]
    fn a_confirmed_fetch_stays_on_its_host() {
        let resolve = |url: &str| LocalNetwork { granted: false, link: true, typed: Some("a.invalid".into()), home: None }
            .resolve(&url.parse().unwrap(), &Default::default(), NextTimeout { after: time::Duration::NotHappening, reason: ureq::Timeout::Global, per_read: None, per_write: None })
            .err().map(|e| e.to_string()).unwrap_or_default();
        let e = resolve("https://b.invalid/x");
        assert!(e.contains("a.invalid") && e.contains("b.invalid") && e.contains("redirect"), "{e}");
        for same in ["https://a.invalid/other", "https://A.INVALID:8443/x"] { assert!(!resolve(same).contains("redirect"), "{same}"); }
    }

    /// An address that does not parse covers no host (fail closed): every host must be public.
    #[test]
    fn an_unparsable_address_grants_no_host() {
        let home = home_of("http://[not an address");
        assert_eq!(home, "");
        let resolve = |url: &str| LocalNetwork { granted: true, link: false, typed: None, home: Some(home.clone()) }
            .resolve(&url.parse().unwrap(), &Default::default(), NextTimeout { after: time::Duration::NotHappening, reason: ureq::Timeout::Global, per_read: None, per_write: None })
            .err().map(|e| e.to_string());
        for private in ["http://127.0.0.1:9/x", "http://10.0.0.1/x", "http://192.168.1.1/x"] {
            assert!(resolve(private).is_some_and(|e| e.contains("redirect")), "{private}");
        }
        assert_eq!(home_of("http://example.test/a"), "example.test");
    }

    // fetch_image's guard (#95, from the #93 review F5). Every refusal is shown by a listener on
    // 127.0.0.1 that gets no connection; nothing here leaves the machine.
    use std::net::TcpListener;
    fn listener() -> (TcpListener, u16) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let port = l.local_addr().unwrap().port();
        (l, port)
    }
    /// A connection is waiting in the listener's queue (the kernel completes it before the client's connect returns).
    fn touched(l: &TcpListener) -> bool { l.accept().is_ok() }

    #[test]
    fn a_link_image_never_reaches_this_phone() {
        for granted in [false, true] {
            let (l, port) = listener();
            for host in ["127.0.0.1", "localhost", "[::ffff:127.0.0.1]", "0.0.0.0"] {
                let e = fetch_image(&format!("https://{host}:{port}/a.png"), true, granted).unwrap_err();
                assert!(e.contains("this phone itself"), "{host} granted={granted}: {e}");
            }
            assert!(!touched(&l), "the link guard let a connection through (granted={granted})");
        }
    }

    /// #142 review F1: the real `held` wiring of #129. An address this phone holds that is not loopback
    /// (here one added to `lo`) is refused for a link, and no connection is made. Swap the resolver's
    /// `local_network_addrs_own(.., held)` for `local_network_addrs(..)` and this test fails.
    /// It needs an address on the device, so it is ignored in a plain run. Run it with:
    ///   unshare -rn bash -c 'ip link set lo up; ip addr add 203.0.113.7/32 dev lo;
    ///     DUCKEYE_TEST_HELD_ADDR=203.0.113.7 cargo test -p duckeye --lib a_link_never_reaches_an_address_this_phone_holds -- --ignored'
    #[test]
    #[ignore = "needs an address added to lo: see the doc comment"]
    fn a_link_never_reaches_an_address_this_phone_holds() {
        let addr = std::env::var("DUCKEYE_TEST_HELD_ADDR").expect("DUCKEYE_TEST_HELD_ADDR: an address added to lo (see the doc comment)");
        let l = TcpListener::bind((addr.as_str(), 0)).expect("the address is held by this machine");
        l.set_nonblocking(true).unwrap();
        let port = l.local_addr().unwrap().port();
        for granted in [false, true] {
            let e = fetch_image(&format!("https://{addr}:{port}/a.png"), true, granted).unwrap_err();
            assert!(e.contains("this phone itself"), "granted={granted}: {e}");
        }
        assert!(!touched(&l), "a link reached an address this phone holds");
    }

    /// The other guard kind: a page the reader opened themselves may reach loopback (Teague, 2026-11-23,
    /// reversing #8). This pins the difference, so "both guard kinds" in #95 is read as: the kinds differ here.
    #[test]
    fn a_page_the_reader_opened_may_reach_loopback() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || { if let Ok((s, _)) = l.accept() { drop(s); let _ = tx.send(()); } });
        let r = fetch_image(&format!("https://127.0.0.1:{port}/a.png"), false, false);
        assert!(r.is_err(), "a listener that is no TLS server cannot give an image");
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok(), "the guard refused a loopback address for a page the reader opened");
    }

    #[test]
    fn an_image_on_the_local_network_asks_for_the_permission_for_both_kinds() {
        for link in [false, true] {
            // 10.0.0.1 is a literal: the resolver refuses it before any connection.
            let e = fetch_image("https://10.0.0.1/a.png", link, false).unwrap_err();
            assert!(e.starts_with("local-network 10.0.0.1 "), "link={link}: {e}");
        }
    }

    #[test]
    fn a_link_image_over_http_is_refused() {
        let (l, port) = listener();
        for url in [format!("http://127.0.0.1:{port}/a.png"), "http://203.0.113.9/a.png".to_string()] {
            let e = fetch_image(&url, true, true).unwrap_err();
            assert!(e.starts_with("fetch failed") && e.to_ascii_lowercase().contains("https"), "{url}: {e}");
        }
        assert!(!touched(&l), "plain http reached the listener");
    }

    /// A redirect is a new connection: the resolver checks the hop (ureq asks it for each). The first hop
    /// is a loopback http server of a page the reader opened; it sends the client to a local-network address.
    #[test]
    fn a_redirect_to_the_local_network_is_refused() {
        use std::io::{Read, Write};
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        // #142 review F3: a client that cannot connect (loopback down) fails this test; it does not hang it.
        l.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut s = loop {
                match l.accept() {
                    Ok((s, _)) => break s,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(20)),
                    Err(e) => panic!("the client never connected: {e}"),
                }
            };
            s.set_nonblocking(false).unwrap();
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            s.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://10.0.0.1/b.png\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let e = fetch_image(&format!("http://127.0.0.1:{port}/a.png"), false, false).unwrap_err();
        server.join().expect("the server saw the client connect");
        // Refused, not asked about: the grant is for the host that was opened, and the permission would not change this.
        assert!(e.contains("redirect to 10.0.0.1") && !e.starts_with("local-network "), "{e}");
    }

    /// A server that answers the next connection with `reply`, for a fetch test; it never outlasts 10 s.
    fn serve_once(l: TcpListener, reply: String) -> std::thread::JoinHandle<()> {
        use std::io::{Read, Write};
        l.set_nonblocking(true).unwrap();
        std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let mut s = loop {
                match l.accept() {
                    Ok((s, _)) => break s,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                    Err(e) => panic!("the client never connected: {e}"),
                }
            };
            s.set_nonblocking(false).unwrap();
            let _ = s.read(&mut [0u8; 2048]);
            s.write_all(reply.as_bytes()).unwrap();
        })
    }

    /// The local-network grant covers the address that was typed, not where it redirects to. The typed
    /// host is one loopback name; it redirects to another (`localhost`), which a granted fetch reached
    /// on every hop before. Nothing here leaves the machine.
    #[test]
    fn a_redirect_leaves_the_typed_host_only_for_a_public_address() {
        let dir = std::env::temp_dir().join(format!("duckeye-grant-{}", std::process::id()));
        let (far, far_port) = listener();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let server = serve_once(l, format!("HTTP/1.1 302 Found\r\nLocation: http://localhost:{far_port}/b\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"));
        let e = fetch(&format!("http://127.0.0.1:{port}/a"), &dir, 1, false, true).unwrap_err();
        server.join().unwrap();
        assert!(!touched(&far), "the redirect reached a host the grant was not given for: {e}");
        assert!(e.contains("redirect") && e.contains("localhost"), "{e}");
    }

    /// The gallery's Download follows the same rule: a granted image fetch does not follow a redirect to another host that is this phone or the local network.
    #[test]
    fn an_image_redirect_leaves_its_host_only_for_a_public_address() {
        let (far, far_port) = listener();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let server = serve_once(l, format!("HTTP/1.1 302 Found\r\nLocation: http://localhost:{far_port}/b.png\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"));
        let e = fetch_image(&format!("http://127.0.0.1:{port}/a.png"), false, true).unwrap_err();
        server.join().unwrap();
        assert!(!touched(&far), "the redirect reached a host the grant was not given for: {e}");
        assert!(e.contains("redirect") && e.contains("localhost"), "{e}");
    }

    /// The same guard must not stop a redirect that stays on the typed host (http to a path, a trailing slash).
    #[test]
    fn a_redirect_on_the_typed_host_is_followed() {
        let dir = std::env::temp_dir().join(format!("duckeye-grant-same-{}", std::process::id()));
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        // One listener, two connections: the redirect, then the page.
        l.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            for reply in [format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/b\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
                          "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 9\r\nConnection: close\r\n\r\n<p>ok</p>".to_string()] {
                let mut s = loop {
                    match l.accept() {
                        Ok((s, _)) => break s,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                        Err(e) => panic!("the client never connected: {e}"),
                    }
                };
                s.set_nonblocking(false).unwrap();
                let _ = s.read(&mut [0u8; 2048]);
                s.write_all(reply.as_bytes()).unwrap();
            }
        });
        let r = fetch(&format!("http://127.0.0.1:{port}/a"), &dir, 2, false, true);
        server.join().unwrap();
        let (path, _, final_url) = r.unwrap();
        assert!(final_url.ends_with("/b"), "{final_url}");
        assert!(path.starts_with(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// No DNS before the yes (#134): a name is looked up only by the fetch.
    #[test]
    fn the_check_before_the_ask_looks_nothing_up() {
        check_typed("https://no-such-name.invalid/a.csv").unwrap();
        for url in ["https://10.0.0.1/a", "https://[::1]/a", "https://localhost/a", "https://nas.local/a"] { assert!(check_typed(url).is_err(), "{url}"); }
    }
}
