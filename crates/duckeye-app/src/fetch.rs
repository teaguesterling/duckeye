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

/// The one agent for every fetch: `link` is https only and never this phone itself; the resolver
/// checks every connection, redirects included.
fn agent(link: bool, granted: bool) -> ureq::Agent {
    // No proxy from the environment: through a proxy, the resolver would check the proxy's address.
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(UA)
        .proxy(None)
        .https_only(link)
        .build();
    ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::new(), LocalNetwork { granted, link })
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
struct LocalNetwork { granted: bool, link: bool }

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
        let addrs = duckeye_core::share::local_network_addrs(&netloc, self.granted, self.link, |n| std::net::ToSocketAddrs::to_socket_addrs(n).map(|a| a.collect()))
            .map_err(ureq::Error::Io)?;
        let mut out = self.empty();
        // ResolvedSocketAddrs holds 16 addresses; push past that would panic.
        for a in addrs.into_iter().take(16) {
            out.push(a);
        }
        Ok(out)
    }
}
