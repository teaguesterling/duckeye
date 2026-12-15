//! What a share is: the text or file that Android hands to duckeye.
use crate::reader::{reader_for, Reader};

#[derive(Debug, Clone, PartialEq)]
pub enum Share {
    Text { text: String },
    File { path: String, mime: Option<String>, name: Option<String> },
    /// A page the in-app browser view loaded and saved: HTML, read as if fetched from `url`.
    Page { path: String, url: String },
    /// A link from another app (duckeye://open?url=…, Teague 2026-11-12): only ever a web page.
    Link { url: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Url(String),
    File { path: String, reader: Reader, name: Option<String> },
    PlainText(String),
    Page { path: String, url: String },
    /// A DuckDB or SQLite file (design 2026-11-12): attached READ_ONLY, with a table box.
    Database { path: String, kind: crate::source::DbKind, name: Option<String> },
}

/// The most a link may carry: a URL longer than this is refused, not cut.
pub const LINK_MAX: usize = 8 * 1024;

/// A link's target, checked (Teague, 2026-11-12: "a way to open any link in duckeye"). Any web
/// page can send duckeye a link, so it is parsed, not prefix-matched: the scheme must be http or
/// https, followed by // and a host; no whitespace or control character anywhere, so neither SQL
/// nor a second address rides along; at most LINK_MAX bytes. It always opens as a page fetch.
pub fn link_target(raw: &str) -> Result<String, String> {
    let url = raw.trim();
    if url.len() > LINK_MAX { return Err(format!("the link is too long ({} bytes; duckeye opens at most 8 KiB)", url.len())); }
    if url.is_empty() { return Err("the link has no address".into()); }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) { return Err("a link is one web address, with no spaces".into()); }
    let (scheme, rest) = url.split_once(':').ok_or("a link must be a web address (http or https)")?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return Err(format!("duckeye opens only web addresses (http, https) from a link, not {}:", scheme.to_ascii_lowercase()));
    }
    rest.strip_prefix("//").ok_or("a web address needs // after its scheme")?;
    let host = url_host(url);
    if host.split(':').next().unwrap_or("").is_empty() { return Err("the link's address has no host".into()); }
    // HTTPS first (Teague, 2026-11-12): a link's http:// becomes https://, with no fallback to http.
    // Shared and typed addresses keep http.
    if scheme.eq_ignore_ascii_case("http") { return Ok(format!("https:{rest}")); }
    Ok(url.to_string())
}

/// The host a URL's bytes come from, for a label and for link_target's check: the authority after
/// its last `@` (userinfo is not a host), in lower case, port kept, ended by `/`, `?` or `#`.
/// Text with no `://` comes back as it was.
pub fn url_host(url: &str) -> String {
    let Some((_, rest)) = url.split_once("://") else { return url.to_string() };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    authority.rsplit('@').next().unwrap_or("").to_ascii_lowercase()
}

/// An address Android 17 keeps behind ACCESS_LOCAL_NETWORK (#78; developer.android.com/
/// privacy-and-security/local-network-definition): RFC 1918, link-local, carrier-grade NAT,
/// multicast and broadcast; IPv6 link-local and multicast; an IPv6 address that carries an IPv4
/// (embedded_v4) by its IPv4.
/// IPv6 unique-local (fc00::/7) too, though Android's list does not name it (inferred: it is
/// usually a directly connected route). Loopback is not in the list. This decides when duckeye
/// asks for the permission; it refuses nothing (Teague, 2026-11-23, reversing #8's guard).
pub fn needs_local_network(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            a.is_private() || a.is_link_local() || a.is_multicast() || a.is_broadcast()
                || (o[0] == 100 && (64..128).contains(&o[1]))   // 100.64.0.0/10, carrier-grade NAT
        }
        IpAddr::V6(a) => {
            if let Some(v4) = embedded_v4(a) { return needs_local_network(IpAddr::V4(v4)); }
            let s0 = a.segments()[0];
            a.is_multicast()
                || (s0 & 0xffc0) == 0xfe80   // fe80::/10, link local
                || (s0 & 0xfe00) == 0xfc00   // fc00::/7, unique local
        }
    }
}

/// A name looked up by mDNS (*.local), which Android also keeps behind ACCESS_LOCAL_NETWORK.
pub fn mdns_name(host: &str) -> bool {
    host.trim_end_matches('.').to_ascii_lowercase().ends_with(".local")
}

/// The IPv4 an IPv6 address carries: IPv4-mapped, 6to4 (2002::/16, RFC 3056) or NAT64's
/// well-known prefix (64:ff9b::/96, RFC 6052).
fn embedded_v4(a: std::net::Ipv6Addr) -> Option<std::net::Ipv4Addr> {
    let v4 = |hi: u16, lo: u16| std::net::Ipv4Addr::from(u32::from(hi) << 16 | u32::from(lo));
    match a.segments() {
        [0x2002, hi, lo, ..] => Some(v4(hi, lo)),
        [0x64, 0xff9b, 0, 0, 0, 0, hi, lo] => Some(v4(hi, lo)),
        _ => a.to_ipv4_mapped(),
    }
}

/// This phone itself: loopback, or the unspecified address (a connect to it reaches this phone),
/// an IPv6 address that carries either (embedded_v4) included.
fn loopback_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(a) => a.is_loopback() || a.is_unspecified(),
        IpAddr::V6(a) => a.is_loopback() || a.is_unspecified() || embedded_v4(a).is_some_and(|v| loopback_ip(IpAddr::V4(v))),
    }
}

/// A name for this phone itself: localhost, *.localhost, or a literal loopback_ip knows.
fn loopback_name(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    let h = h.trim_start_matches('[').trim_end_matches(']');
    h == "localhost" || h.ends_with(".localhost") || h.parse::<std::net::IpAddr>().is_ok_and(loopback_ip)
}

/// A fetch's connection: the addresses `netloc` ("host:port") resolves to, by `lookup`. Without
/// the permission (`granted` false), a local-network host is an error of kind PermissionDenied
/// whose text starts "local-network <host> <address>": the page's cue to ask Android, then retry.
/// A .local name asks before it is looked up. A `link` (duckeye://open or selected text) may not
/// reach this phone itself, by its name or by what it resolves to (Teague, 2026-11-23): Android
/// does not gate loopback, so its prompt is no gate there. The fetch uses this as ureq's resolver,
/// so it runs for every connection, redirects included.
pub fn local_network_addrs(netloc: &str, granted: bool, link: bool, lookup: impl Fn(&str) -> std::io::Result<Vec<std::net::SocketAddr>>) -> std::io::Result<Vec<std::net::SocketAddr>> {
    local_network_addrs_own(netloc, granted, link, lookup, |_| false)
}

/// `local_network_addrs`, with `held`: whether an address is one this phone holds (#129). A link may not
/// reach it, as it may not reach loopback: a listener bound to all addresses answers there. The caller
/// asks the interfaces, so the guard stays testable on the host.
pub fn local_network_addrs_own(netloc: &str, granted: bool, link: bool, lookup: impl Fn(&str) -> std::io::Result<Vec<std::net::SocketAddr>>, held: impl Fn(std::net::IpAddr) -> bool) -> std::io::Result<Vec<std::net::SocketAddr>> {
    use std::net::IpAddr;
    let ask = |m: String| std::io::Error::new(std::io::ErrorKind::PermissionDenied, m);
    let host = netloc.rsplit_once(':').map(|(h, _)| h).unwrap_or(netloc);
    let own = |m: String| std::io::Error::new(std::io::ErrorKind::PermissionDenied, m);
    if link && loopback_name(host) { return Err(own(format!("{host} is this phone itself: a link from another app may not open it"))); }
    if !granted && mdns_name(host) { return Err(ask(format!("local-network {host} (a .local name)"))); }
    let addrs = lookup(netloc)?;
    if addrs.is_empty() { return Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{host} has no address"))); }
    if link {
        // An address this phone holds, in its IPv4-mapped form too.
        let mine = |ip: IpAddr| held(ip) || matches!(ip, IpAddr::V6(v6) if v6.to_ipv4_mapped().is_some_and(|v4| held(IpAddr::V4(v4))));
        if let Some(a) = addrs.iter().find(|a| loopback_ip(a.ip()) || mine(a.ip())) {
            return Err(own(format!("{host} resolves to this phone itself ({}): a link from another app may not open it", a.ip())));
        }
    }
    if !granted {
        if let Some(a) = addrs.iter().find(|a| needs_local_network(a.ip())) { return Err(ask(format!("local-network {host} {}", a.ip()))); }
    }
    Ok(addrs)
}

/// A typed query's address (#134): public hosts only. A local-network address, this phone itself
/// (`own`: an address this device holds) and a .local name are refused, never asked about.
pub fn public_addrs(netloc: &str, lookup: impl Fn(&str) -> std::io::Result<Vec<std::net::SocketAddr>>, own: impl Fn(std::net::IpAddr) -> bool) -> std::io::Result<Vec<std::net::SocketAddr>> {
    use std::io::{Error, ErrorKind::PermissionDenied};
    let host = netloc.rsplit_once(':').map(|(h, _)| h).unwrap_or(netloc);
    let no = |why: &str| Error::new(PermissionDenied, format!("{host} is {why}: a query may not read from it"));
    // As a link without the permission: it already refuses all of these. Its messages would
    // make the page ask Android, so they are replaced.
    let addrs = local_network_addrs(netloc, false, true, lookup).map_err(|e| match e.kind() {
        PermissionDenied if loopback_name(host) || e.to_string().contains("this phone") => no("this phone itself"),
        PermissionDenied => no("on your local network"),
        _ => e,
    })?;
    if addrs.iter().any(|a| own(a.ip())) { return Err(no("this phone itself")); }
    Ok(addrs)
}

/// A database by its first bytes where they are strictly one's (#112 F1: a database named .csv);
/// else by its name or MIME type; else, for a name no reader knows (`.db`, none), by its first
/// bytes. A file that cannot be read is not a database here; its open says why later.
fn database_kind(path: &str, mime: Option<&str>, name: Option<&str>) -> Option<crate::source::DbKind> {
    let mut head = [0u8; 16];
    let n = std::fs::File::open(path).and_then(|mut f| std::io::Read::read(&mut f, &mut head)).unwrap_or(0);
    let sniffed = crate::source::sniff(&head[..n]);
    // Strict: NUL bytes that no text holds (SQLite's magic ends in one; DuckDB's version, a u64, follows
    // "DUCK", and is below 65536: v1 storage writes 64 and up, 2.0 writes 999).
    let strict = sniffed == Some(crate::source::DbKind::Sqlite) || head[14..16] == [0, 0] && n == 16;
    if sniffed.is_some() && strict { return sniffed; }
    if let Some(k) = crate::source::by_name(mime, name) { return Some(k); }
    if reader_for(mime, name).is_some() { return None; }
    sniffed
}

/// HTTP statuses that a site uses to screen out apps or to ask for a login. For these the
/// app offers the visible browser view, where the reader passes the screen themselves.
pub fn offers_browser_view(status: u16) -> bool {
    matches!(status, 401 | 403 | 429 | 503)
}

/// A text share holding a web address opens that page: the first token that starts with
/// `http://` or `https://`. Chrome sends the address alone, or after the page title.
pub fn classify(share: Share) -> Result<Source, String> {
    match share {
        Share::Text { text } => Ok(text
            .split_whitespace()
            .find(|t| t.starts_with("https://") || t.starts_with("http://"))
            .map(|u| Source::Url(u.to_string()))
            .unwrap_or(Source::PlainText(text))),
        Share::File { path, mime, name } if database_kind(&path, mime.as_deref(), name.as_deref()).is_some() => {
            let kind = database_kind(&path, mime.as_deref(), name.as_deref()).unwrap();
            Ok(Source::Database { path, kind, name })
        }
        Share::File { path, mime, name } => match reader_for(mime.as_deref(), name.as_deref()) {
            Some(reader) => Ok(Source::File { path, reader, name }),
            None => Err(format!(
                "duckeye can't read {} ({}) yet",
                name.as_deref().unwrap_or("this file"),
                mime.as_deref().unwrap_or("unknown type")
            )),
        },
        // Only a web page, by link_target's parse: never a file, never SQL.
        Share::Link { url } => link_target(&url).map(Source::Url),
        Share::Page { path, url } if url.starts_with("https://") || url.starts_with("http://") => Ok(Source::Page { path, url }),
        Share::Page { url, .. } => Err(format!("the browser view sent a page with a bad address: {url}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] fn bare_url_is_url() {
        assert_eq!(classify(Share::Text { text: "https://example.com/".into() }), Ok(Source::Url("https://example.com/".into())));
    }
    #[test] fn chrome_title_then_url() { // Chrome can send "<title> <url>" or "<title>\n<url>"
        let t = "Python (programming language) - Wikipedia\nhttps://en.m.wikipedia.org/wiki/Python_(programming_language)";
        assert_eq!(classify(Share::Text { text: t.into() }), Ok(Source::Url("https://en.m.wikipedia.org/wiki/Python_(programming_language)".into())));
    }
    #[test] fn text_without_url_is_plain_text() {
        assert_eq!(classify(Share::Text { text: "just words".into() }), Ok(Source::PlainText("just words".into())));
    }
    #[test] fn file_with_known_type_gets_its_reader() {
        let s = Share::File { path: "/c/notes".into(), mime: None, name: Some("notes.md".into()) };
        assert_eq!(classify(s), Ok(Source::File { path: "/c/notes".into(), reader: Reader::Markdown, name: Some("notes.md".into()) }));
    }
    #[test] fn file_keeps_its_display_name() {
        let s = Share::File { path: "/c/1794-notes.md".into(), mime: Some("text/markdown".into()), name: Some("notes.md".into()) };
        match classify(s) { Ok(Source::File { name, .. }) => assert_eq!(name.as_deref(), Some("notes.md")), o => panic!("{o:?}") }
    }
    #[test] fn browser_page_is_html_at_its_url() { // the browser view saved what it loaded
        let s = Share::Page { path: "/c/browser/1.html".into(), url: "https://medium.com/x".into() };
        assert_eq!(classify(s), Ok(Source::Page { path: "/c/browser/1.html".into(), url: "https://medium.com/x".into() }));
    }
    #[test] fn browser_page_needs_a_web_url() { // its <base> is that URL; anything else is a bad share
        assert!(classify(Share::Page { path: "/c/browser/1.html".into(), url: "file:///etc/passwd".into() }).is_err());
    }
    #[test] fn screened_statuses_offer_the_browser_view() {
        for code in [401, 403, 429, 503] { assert!(offers_browser_view(code), "{code}"); }
        for code in [404, 410, 500, 502] { assert!(!offers_browser_view(code), "{code}"); }
    }
    #[test] fn unknown_file_is_an_error_naming_it() {
        let e = classify(Share::File { path: "/c/x.zip".into(), mime: Some("application/zip".into()), name: Some("x.zip".into()) }).unwrap_err();
        assert!(e.contains("x.zip") && e.contains("application/zip"), "{e}");
    }
    // Sources (Teague, 2026-11-12): a DuckDB or SQLite file opens as a database, by its
    // name, its MIME type, or its bytes (a .db file).
    #[test] fn a_duckdb_file_is_a_database() {
        let s = Share::File { path: "/c/1-taxi.duckdb".into(), mime: Some("application/octet-stream".into()), name: Some("taxi.duckdb".into()) };
        assert_eq!(classify(s), Ok(Source::Database { path: "/c/1-taxi.duckdb".into(), kind: crate::source::DbKind::DuckDb, name: Some("taxi.duckdb".into()) }));
    }
    #[test] fn a_db_file_is_sniffed() {
        let dir = std::env::temp_dir().join(format!("duckeye-sniff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("app.db");
        let mut head = vec![0u8; 64]; head[8..12].copy_from_slice(b"DUCK");
        std::fs::write(&p, &head).unwrap();
        let s = Share::File { path: p.display().to_string(), mime: None, name: Some("app.db".into()) };
        assert!(matches!(classify(s), Ok(Source::Database { kind: crate::source::DbKind::DuckDb, .. })));
        std::fs::write(&p, b"SQLite format 3\0").unwrap();
        let s = Share::File { path: p.display().to_string(), mime: None, name: Some("app.db".into()) };
        assert!(matches!(classify(s), Ok(Source::Database { kind: crate::source::DbKind::Sqlite, .. })));
    }
    // Open any link in duckeye (Teague, 2026-11-12): duckeye://open?url=… and a selected URL. Any
    // web page can fire such a link at the app, so the target is parsed, and only http(s) passes.
    #[test] fn a_link_opens_only_a_web_page() {
        assert_eq!(link_target("https://example.com/a?b=c#d"), Ok("https://example.com/a?b=c#d".into()));
        assert_eq!(link_target("  HTTPS://Example.com/  "), Ok("HTTPS://Example.com/".into()), "trimmed; the scheme in any case");
        for bad in ["file:///data/data/org.koowee.duckeye/x", "content://x/y", "javascript:alert(1)", "data:text/html,hi",
                    "intent://x#Intent;end", "duckeye://open?url=https://e.com", "ftp://e.com/", "https:e.com", "https:///path",
                    "https://", "//e.com/x", "e.com", ""] {
            assert!(link_target(bad).is_err(), "{bad} must be refused");
        }
    }
    #[test] fn a_link_is_never_sql() {
        for sql in ["SELECT * FROM read_csv('x')", "FROM t", "read_parquet('x')", "https://e.com/ SELECT 1"] {
            assert!(link_target(sql).is_err(), "{sql}");
        }
        let s = Share::Link { url: "SELECT 1".into() };
        assert!(classify(s).is_err(), "a link classifies only to a page");
        let s = Share::Link { url: "https://e.com/x".into() };
        assert_eq!(classify(s), Ok(Source::Url("https://e.com/x".into())));
    }
    #[test] fn a_link_has_a_length_cap() {
        let long = format!("https://e.com/{}", "a".repeat(8 * 1024));
        assert!(link_target(&long).unwrap_err().contains("long"));
    }
    // Teague, 2026-11-12 (soft freeze): a link fetches only over https. (Its "public hosts only"
    // half was reversed by #78, below.)
    #[test] fn a_link_upgrades_http_to_https() {
        assert_eq!(link_target("http://example.com/a"), Ok("https://example.com/a".into()), "https first; no fallback to http");
        assert_eq!(link_target("HTTP://example.com/"), Ok("https://example.com/".into()));
    }
    // B1 (QA finding duckeye-android-103-1f9f00c): the label names the host the bytes came from.
    // Userinfo ("koowee.org@") is not a host and must never reach a label. The port stays (it names
    // the server the bytes came from); the host is lower case; path, query and fragment are not part of it.
    #[test] fn a_hosts_label_never_carries_userinfo() {
        assert_eq!(url_host("https://koowee.org@evil.example/x.duckdb"), "evil.example");
        assert_eq!(url_host("http://koowee.org@127.0.0.1:37775/a.duckdb"), "127.0.0.1:37775", "the port stays");
        assert_eq!(url_host("https://user:pa@ss@evil.example/x"), "evil.example", "the host follows the LAST @");
        assert!(!url_host("https://a@b@c.example/").contains('@'));
    }
    #[test] fn a_hosts_label_is_lower_case_and_ends_before_path_query_fragment() {
        assert_eq!(url_host("HTTPS://Example.COM/A/B"), "example.com");
        assert_eq!(url_host("https://example.com?x=1"), "example.com");
        assert_eq!(url_host("https://example.com#f"), "example.com");
        assert_eq!(url_host("https://example.com:8443"), "example.com:8443");
        assert_eq!(url_host("https://x.example/a@evil.example/b"), "x.example", "an @ in the path adds no host");
    }
    #[test] fn a_hosts_label_comes_from_the_final_address_and_agrees_with_link_target() {
        // The caller passes the final URL after redirects; the first link's host is not in play.
        assert_eq!(url_host("https://cdn.example.net/d.duckdb"), "cdn.example.net");
        // Validation and label read the same host: link_target accepts what url_host names.
        for u in ["https://koowee.org@evil.example/x", "https://u:p@h.example:81/x", "https://H.example/x"] {
            assert!(link_target(u).is_ok());
            assert!(!url_host(u).is_empty());
        }
        assert_eq!(url_host("not a url"), "not a url", "no scheme: the text as it was, as host_of did");
    }
    // #78 (Teague, 2026-11-23): duckeye opens pages on the local network, on every path, links
    // included. This reverses the private-address part of #8: Android's ACCESS_LOCAL_NETWORK prompt
    // is the gate now. These are the addresses Android 17 gates (developer.android.com/
    // privacy-and-security/local-network-definition). duckeye asks for the permission before it
    // connects to one, because a blocked TCP connect only times out.
    #[test] fn android_local_network_addresses_are_known() {
        use std::net::IpAddr;
        // fc00::/7 (unique local) is not in Android's list by name; it is usually a directly connected
        // route, so it asks too (inferred: an extra prompt costs less than a 20-second hang).
        for a in ["10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.0.10","169.254.1.1", "100.64.0.1", "100.127.255.255",
                  "224.0.0.251", "239.255.255.250", "255.255.255.255", "fe80::1", "ff02::fb", "fd12:3456::1", "::ffff:192.168.0.9"] {
            assert!(needs_local_network(a.parse::<IpAddr>().unwrap()), "{a} is on the local network");
        }
        // Loopback is not in Android's list: it needs no permission.
        for a in ["8.8.8.8", "172.32.0.1", "100.128.0.1", "1.1.1.1", "127.0.0.1", "::1", "2606:4700:4700::1111", "::ffff:8.8.8.8"] {
            assert!(!needs_local_network(a.parse::<IpAddr>().unwrap()), "{a} is not on the local network");
        }
    }
    // A .local name is looked up by mDNS, which Android also gates, so it asks before the lookup.
    #[test] fn mdns_names_are_known() {
        for h in ["printer.local", "router.local.", "PRINTER.LOCAL"] { assert!(mdns_name(h), "{h}"); }
        for h in ["example.com", "local.example.com", "localhost", "api.localhost", ""] { assert!(!mdns_name(h), "{h}"); }
    }
    #[test] fn a_local_address_opens_after_the_permission() {
        use std::net::SocketAddr;
        let lan = |_: &str| Ok(vec!["192.168.0.10:443".parse::<SocketAddr>().unwrap()]);
        let public = |_: &str| Ok(vec!["93.184.216.34:443".parse::<SocketAddr>().unwrap()]);
        // The UAT repro: a name that resolves to a LAN address. With the permission, it resolves.
        assert_eq!(local_network_addrs("nas.example:443", true, false, lan).unwrap(), vec!["192.168.0.10:443".parse::<SocketAddr>().unwrap()]);
        // Without it, the error is the page's cue to ask, and it names the host and its address.
        let e = local_network_addrs("nas.example:443", false, false, lan).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
        let m = e.to_string();
        assert!(m.starts_with("local-network ") && m.contains("nas.example") && m.contains("192.168.0.10"), "{m}");
        // Any local address in the answer asks: the connection may go to any of them.
        let mixed = |_: &str| Ok(vec!["93.184.216.34:443".parse::<SocketAddr>().unwrap(), "10.0.0.5:443".parse::<SocketAddr>().unwrap()]);
        assert!(local_network_addrs("mixed.example:443", false, false, mixed).unwrap_err().to_string().contains("10.0.0.5"));
        // A public host never asks.
        assert!(local_network_addrs("example.com:443", false, false, public).is_ok());
        // A shared or typed loopback address opens: #78 removed the #8 refusal there.
        let lo = |_: &str| Ok(vec!["127.0.0.1:8080".parse::<SocketAddr>().unwrap()]);
        assert!(local_network_addrs("localhost:8080", false, false, lo).is_ok());
        // A .local name asks before it is looked up; with the permission, it is looked up.
        let e = local_network_addrs("printer.local:443", false, false, |_: &str| panic!("looked up before the permission")).unwrap_err();
        assert!(e.to_string().starts_with("local-network ") && e.to_string().contains("printer.local"), "{e}");
        assert!(local_network_addrs("printer.local:443", true, false, lan).is_ok());
        // No address at all is still an error, not an empty connection.
        assert!(local_network_addrs("nothing.example:443", true, false, |_: &str| Ok(vec![])).is_err());
    }
    // Teague, 2026-11-23 (#78 loopback): a link from another app (duckeye://open, or selected
    // text) may not reach this phone itself: localhost, *.localhost, 127.0.0.0/8, ::1 and
    // IPv4-mapped loopback, judged on the resolved address too. Its message names the host.
    // A home-network address still opens from a link.
    #[test] fn a_link_refuses_loopback() {
        use std::net::SocketAddr;
        let never = |_: &str| -> std::io::Result<Vec<SocketAddr>> { panic!("looked up a loopback name") };
        for netloc in ["localhost:8080", "LOCALHOST:443", "api.localhost:443", "localhost.:443", "[::1]:443", "127.0.0.1:443"] {
            let e = local_network_addrs(netloc, true, true, never).unwrap_err();
            let host = netloc.rsplit_once(':').unwrap().0;
            assert!(e.kind() == std::io::ErrorKind::PermissionDenied && e.to_string().contains(host) && !e.to_string().starts_with("local-network"), "{netloc}: {e}");
        }
        // A name that resolves to loopback is refused by the address.
        for a in ["127.9.9.9:443", "[::1]:443", "[::ffff:127.0.0.1]:443"] {
            let to = move |_: &str| Ok(vec![a.parse::<SocketAddr>().unwrap()]);
            let e = local_network_addrs("rebind.example:443", true, true, to).unwrap_err();
            assert!(e.to_string().contains("rebind.example"), "{a}: {e}");
        }
        // A home-network page opens from a link, with the permission.
        let lan = |_: &str| Ok(vec!["192.168.0.10:443".parse::<SocketAddr>().unwrap()]);
        assert!(local_network_addrs("nas.example:443", true, true, lan).is_ok());
        // Not a link: loopback opens.
        let lo = |_: &str| Ok(vec!["127.0.0.1:8080".parse::<SocketAddr>().unwrap()]);
        assert!(local_network_addrs("localhost:8080", false, false, lo).is_ok());
    }
    // 2026-12-07 (cosmic-duckeye#5 review): a connect to the unspecified address reaches this
    // phone, so a link refuses it as it refuses loopback. Lookups here answer as the system's does.
    #[test] fn a_link_refuses_unspecified() {
        let real = |n: &str| std::net::ToSocketAddrs::to_socket_addrs(n).map(|a| a.collect::<Vec<_>>());
        for url in ["https://0.0.0.0", "https://0", "https://[::]", "https://[::ffff:0.0.0.0]", "https://0.0.0.0:8080",
                    "http://0.0.0.0", "http://0", "http://[::]", "http://[::ffff:0.0.0.0]", "http://0.0.0.0:8080"] {
            // The link's own address (http is upgraded), and an http redirect's, which is not.
            for (target, default) in [(link_target(url).unwrap(), 443), (url.to_string(), if url.starts_with("https") { 443 } else { 80 })] {
                let host = url_host(&target);
                let netloc = if host.ends_with(']') || !host.contains(':') { format!("{host}:{default}") } else { host };
                let r = local_network_addrs(&netloc, true, true, real);
                assert!(r.as_ref().is_err_and(|e| e.to_string().contains("this phone itself")), "{url} as {netloc}: {r:?}");
            }
        }
        // Not a link: it opens, as loopback does.
        assert!(local_network_addrs("0.0.0.0:8080", false, false, real).is_ok());
    }
    // 6to4 (RFC 3056) and NAT64 (RFC 6052) addresses carry an IPv4 and count by it.
    #[test] fn embedded_ipv4_counts() {
        use std::net::{IpAddr, SocketAddr};
        // 192.168.1.1, 169.254.1.1 and 100.64.0.1 in each form.
        for a in ["2002:c0a8:101::1", "64:ff9b::c0a8:101", "2002:a9fe:101::1", "64:ff9b::a9fe:101", "2002:6440:1::1", "64:ff9b::6440:1"] {
            assert!(needs_local_network(a.parse::<IpAddr>().unwrap()), "{a} is on the local network");
        }
        // 8.8.8.8 in each form: a public IPv4 stays public.
        for a in ["2002:808:808::1", "64:ff9b::808:808"] {
            assert!(!needs_local_network(a.parse::<IpAddr>().unwrap()), "{a} is not on the local network");
            let to = move |_: &str| Ok(vec![SocketAddr::new(a.parse().unwrap(), 443)]);
            assert!(local_network_addrs("dns64.example:443", false, true, to).is_ok(), "{a}");
        }
        // 127.0.0.1 and 0.0.0.0 in each form: a link refuses them.
        for a in ["2002:7f00:1::1", "64:ff9b::7f00:1", "2002::1", "64:ff9b::"] {
            let to = move |_: &str| Ok(vec![SocketAddr::new(a.parse().unwrap(), 443)]);
            assert!(local_network_addrs("embedded.example:443", true, true, to).is_err(), "{a}");
        }
    }

    /// #129: a link to an address this phone holds (its own global IPv6, or a public IPv4 it has) is this
    /// phone itself, as loopback is. `own` is the interface list as a question, so the test stays on the host.
    #[test] fn a_link_refuses_an_address_this_phone_holds() {
        use std::net::{IpAddr, SocketAddr};
        let own = |ip: IpAddr| ip == "2001:db8::5".parse::<IpAddr>().unwrap() || ip == "203.0.113.7".parse::<IpAddr>().unwrap();
        let at = |ip: &'static str| move |_: &str| Ok(vec![SocketAddr::new(ip.parse().unwrap(), 443)]);
        for ip in ["2001:db8::5", "203.0.113.7", "::ffff:203.0.113.7"] {
            // A literal, and a name that resolves to it (a rebind to the phone's own address).
            for netloc in [format!("[{ip}]:443"), "rebind.example:443".to_string()] {
                let e = local_network_addrs_own(&netloc, true, true, at(ip), own).expect_err(&netloc).to_string();
                assert!(e.contains("this phone itself"), "{netloc} -> {ip}: {e}");
            }
        }
        // Another address stays open, and so does this one for a page the reader opened (not a link).
        assert!(local_network_addrs_own("h.example:443", true, true, at("2001:db8::6"), own).is_ok());
        assert!(local_network_addrs_own("h.example:443", true, false, at("2001:db8::5"), own).is_ok());
    }

    #[test] fn a_typed_address_reaches_public_hosts_only() { // #134
        let at = |ip: &'static str| move |_: &str| Ok(vec![std::net::SocketAddr::new(ip.parse().unwrap(), 443)]);
        for ip in ["127.0.0.1", "::1", "0.0.0.0", "::", "10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.1.1", "100.64.0.1", "fe80::1", "fd00::1", "::ffff:127.0.0.1", "2002:7f00:1::", "64:ff9b::a00:1"] {
            let e = public_addrs("h.test:443", at(ip), |_| false).expect_err(ip).to_string();
            assert!(!e.starts_with("local-network"), "{ip}: that cue makes the page ask: {e}");
        }
        for name in ["localhost:443", "printer.local:443", "[::1]:443"] { public_addrs(name, at("93.184.216.34"), |_| false).expect_err(name); }
        public_addrs("h.test:443", at("93.184.216.34"), |_| true).expect_err("this device's own public address");
        assert_eq!(public_addrs("h.test:443", at("93.184.216.34"), |_| false).unwrap().len(), 1);
    }
}
