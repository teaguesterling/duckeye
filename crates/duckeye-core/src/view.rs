//! The document the view shows: duckeye's HTML fragment inside a page that runs no script.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Theme {
    Auto,
    Light,
    Dark,
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The Lines view (Teague, 2026-11-12: "numbered, ruled, unwrapped lines"): one row per line,
/// its number in its own cell, an anchor L<n> for go-to-line. A trailing newline ends the last
/// line; it does not start an empty one. The stylesheet rules and keeps the lines unwrapped.
pub fn lines_html(text: &str) -> String {
    let mut h = String::from("<div class=\"lines-wrap\"><table class=\"lines\"><tbody>");
    let body = text.strip_suffix('\n').unwrap_or(text);
    if !text.is_empty() {
        for (i, line) in body.split('\n').enumerate() {
            let line = line.strip_suffix('\r').unwrap_or(line);
            h += &format!("<tr id=\"L{n}\"><td class=\"ln\">{n}</td><td class=\"code\">{}</td></tr>", escape(line).replace("&quot;", "\""), n = i + 1);
        }
    }
    h + "</tbody></table></div>"
}

/// Source as markdown: a fenced block naming its language, fenced longer than any backtick run inside.
pub fn lines_markdown(text: &str, language: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    let body = text.strip_suffix('\n').unwrap_or(text);
    format!("{fence}{language}\n{body}\n{fence}\n")
}

/// Plain text, or text and markdown output, as a preformatted block.
pub fn text_fragment(text: &str) -> String {
    format!("<pre class=\"plain\">{}</pre>", escape(text).replace("&quot;", "\""))
}

/// The iframe's `srcdoc`. The stylesheet is inlined, because `<base>` would send a
/// relative stylesheet link to the shared site. The CSP stops every script in the page.
pub fn page(fragment: &str, base_url: Option<&str>, css: &str, theme: Theme) -> String {
    let scheme = match theme {
        Theme::Auto => "light dark",
        Theme::Light => "light",
        Theme::Dark => "dark",
    };
    let base = base_url
        .map(|u| format!("<base href=\"{}\">", escape(u)))
        .unwrap_or_default();
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'none'; object-src 'none'; img-src * data:; style-src 'self' 'unsafe-inline'\">\
         <meta name=\"color-scheme\" content=\"{scheme}\">{base}<style>{css}</style></head>\
         <body><article>{fragment}</article></body></html>"
    )
}

/// 🦆 off (Teague, 2026-11-11): the page's own HTML, as fetched, with its header, nav and
/// styles. Scripts still never run: the iframe has no allow-scripts, and the same CSP as the
/// duckeye view goes first in <head>, with a <base> so relative links and styles resolve.
pub fn original_page(html: &str, base_url: Option<&str>) -> String {
    let base = base_url.map(|u| format!("<base href=\"{}\">", escape(u))).unwrap_or_default();
    let inject = format!(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'none'; object-src 'none'\">{base}"
    );
    let lower = html.to_ascii_lowercase();
    // <head> or <head …>, never <header>.
    let head = lower.match_indices("<head").map(|(at, _)| at)
        .find(|&at| matches!(lower.as_bytes().get(at + 5), Some(b'>' | b' ' | b'\t' | b'\n' | b'\r')));
    match head.and_then(|at| lower[at..].find('>').map(|end| at + end + 1)) {
        Some(after) => format!("{}{inject}{}", &html[..after], &html[after..]),
        None => format!("{inject}{html}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] fn page_sets_base_for_relative_links() {
        let p = page("<a href=\"./x\">x</a>", Some("https://en.m.wikipedia.org/wiki/Python"), "", Theme::Auto);
        assert!(p.contains("<base href=\"https://en.m.wikipedia.org/wiki/Python\">"));
    }
    #[test] fn page_escapes_base_url() {
        assert!(page("", Some("https://e.com/?a=\"><script>"), "", Theme::Auto).contains("&quot;&gt;&lt;script&gt;"));
    }
    #[test] fn page_blocks_scripts() {
        let p = page("<p>x</p>", None, "", Theme::Auto);
        assert!(p.contains("<meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'none'"));
    }
    #[test] fn page_inlines_the_stylesheet() { assert!(page("", None, "body{x:1}", Theme::Auto).contains("<style>body{x:1}</style>")); }
    #[test] fn theme_sets_color_scheme() {
        assert!(page("", None, "", Theme::Dark).contains("<meta name=\"color-scheme\" content=\"dark\">"));
        assert!(page("", None, "", Theme::Auto).contains("<meta name=\"color-scheme\" content=\"light dark\">"));
    }
    #[test] fn the_original_keeps_its_markup_and_gets_base_and_csp() { // 🦆 off (Teague, 2026-11-11)
        let p = original_page("<!DOCTYPE html><html><HEAD><title>t</title></head><body><nav>n</nav></body></html>", Some("https://e.com/a"));
        assert!(p.starts_with("<!DOCTYPE html><html><HEAD><meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'none'"), "{p}");
        assert!(p.contains("<base href=\"https://e.com/a\"><title>t</title>") && p.contains("<nav>n</nav>"), "{p}");
    }
    #[test] fn a_header_is_not_the_head() {
        assert!(original_page("<body><header>h</header></body>", None).starts_with("<meta http-equiv"));
    }
    #[test] fn the_original_without_a_head_gets_one_first() {
        let p = original_page("<p>bare</p>", None);
        assert!(p.starts_with("<meta http-equiv=\"Content-Security-Policy\"") && p.ends_with("<p>bare</p>"), "{p}");
    }
    #[test] fn text_is_escaped() { assert_eq!(text_fragment("a<b&c"), "<pre class=\"plain\">a&lt;b&amp;c</pre>"); }

    // The Lines view: numbered, ruled, unwrapped (Teague, 2026-11-12).
    #[test] fn lines_are_numbered_with_an_anchor_each() {
        let h = lines_html("def f():\r\n\treturn 1 < 2\n");
        assert_eq!(h.matches("<tr ").count(), 2, "a trailing newline makes no empty last line: {h}");
        assert!(h.contains("<tr id=\"L1\"><td class=\"ln\">1</td><td class=\"code\">def f():</td></tr>"), "no \\r: {h}");
        assert!(h.contains("<tr id=\"L2\"><td class=\"ln\">2</td><td class=\"code\">\treturn 1 &lt; 2</td></tr>"), "escaped, tabs kept: {h}");
        assert_eq!(lines_html("").matches("<tr ").count(), 0);
    }
    #[test] fn lines_as_markdown_are_a_fenced_block() {
        assert_eq!(lines_markdown("print(1)\n", "python"), "```python\nprint(1)\n```\n");
        assert_eq!(lines_markdown("x = '```'", ""), "````\nx = '```'\n````\n", "a longer fence than any in the text");
    }
}
