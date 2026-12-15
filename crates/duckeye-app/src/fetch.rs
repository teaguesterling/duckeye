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
pub fn fetch(url: &str, dir: &Path, id: u64, link: bool, granted: bool) -> Result<(PathBuf, Fetched, String), String> {
    let resp = match agent(link, granted).get(url).call() {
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

/// share::public_addrs; an address is this device's own when a socket can bind to it.
fn public(host: &str, port: u16, lookup: impl Fn(&str) -> std::io::Result<Vec<std::net::SocketAddr>>) -> std::io::Result<Vec<std::net::SocketAddr>> {
    duckeye_core::share::public_addrs(&format!("{host}:{port}"), lookup, |ip| std::net::UdpSocket::bind((ip, 0)).is_ok())
}

/// A confirmed URL's bytes, as a copy in `dir` (#134): DuckDB reads the copy, never the web.
/// The resolver checks every connection, redirects included; https only, redirects included.
pub fn fetch_typed(url: &str, dir: &Path, name: &str) -> Result<PathBuf, String> {
    let host = url.parse::<ureq::http::Uri>().ok().and_then(|u| u.host().map(str::to_string)).ok_or_else(|| format!("{url} has no host"))?;
    let resp = match build(true, LocalNetwork { granted: false, link: true, typed: Some(host) }).get(url).call() {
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
/// checks every connection, redirects included.
fn agent(link: bool, granted: bool) -> ureq::Agent {
    build(link, LocalNetwork { granted, link, typed: None })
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
    let resp = match agent(link, granted).get(url).call() {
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
struct LocalNetwork { granted: bool, link: bool, typed: Option<String> }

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
        let addrs = if self.typed.is_some() { public(host, port, lookup) } else { duckeye_core::share::local_network_addrs(&netloc, self.granted, self.link, lookup) }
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
        let resolve = |url: &str| LocalNetwork { granted: false, link: true, typed: Some("a.invalid".into()) }
            .resolve(&url.parse().unwrap(), &Default::default(), NextTimeout { after: time::Duration::NotHappening, reason: ureq::Timeout::Global, per_read: None, per_write: None })
            .err().map(|e| e.to_string()).unwrap_or_default();
        let e = resolve("https://b.invalid/x");
        assert!(e.contains("a.invalid") && e.contains("b.invalid") && e.contains("redirect"), "{e}");
        for same in ["https://a.invalid/other", "https://A.INVALID:8443/x"] { assert!(!resolve(same).contains("redirect"), "{same}"); }
    }

    /// No DNS before the yes (#134): a name is looked up only by the fetch.
    #[test]
    fn the_check_before_the_ask_looks_nothing_up() {
        check_typed("https://no-such-name.invalid/a.csv").unwrap();
        for url in ["https://10.0.0.1/a", "https://[::1]/a", "https://localhost/a", "https://nas.local/a"] { assert!(check_typed(url).is_err(), "{url}"); }
    }
}
