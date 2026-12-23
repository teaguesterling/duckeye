//! Log summary (#24, free): duck_hunt names a log's format and counts its errors, warnings and
//! test results; the lined view shows the counts above the lines, each failure linked to its line.

/// The log's format, by its text ("pytest_text", "gcc_text", or "unknown"). One `?`: the path.
pub const DETECT_SQL: &str = "SELECT duck_hunt_detect_format(content) FROM read_text(?)";
/// Events by status (PASS, FAIL, SKIP, ERROR, WARNING...), most first. One `?`: the path.
pub const COUNTS_SQL: &str = "SELECT status, count(*) AS n FROM read_duck_hunt_log(?) WHERE status IS NOT NULL GROUP BY status ORDER BY n DESC, status";
/// The first 20 failures and errors, with the log line each starts on. One `?`: the path.
pub const ISSUES_SQL: &str = "SELECT coalesce(log_line_start, 0) AS line, status, coalesce(message, '') AS message FROM read_duck_hunt_log(?) \
    WHERE status IN ('FAIL', 'ERROR') ORDER BY log_line_start NULLS LAST LIMIT 20";

/// A log, as duck_hunt read it: its format, the count of each status, and its failures and errors
/// as (line, status, message).
pub struct Summary { pub format: String, pub counts: Vec<(String, u64)>, pub issues: Vec<(i64, String, String)> }

/// A detected format is a log; "unknown" (prose, code) is not.
pub fn is_log(format: &str) -> bool { !format.is_empty() && format != "unknown" }

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// "1 failed", "2 passed", "3 warnings": a status count in words.
fn words(status: &str, n: u64) -> String {
    let (one, many) = match status { "FAIL" => ("failed", "failed"), "PASS" => ("passed", "passed"), "SKIP" => ("skipped", "skipped"),
        "ERROR" => ("error", "errors"), "WARNING" => ("warning", "warnings"), "INFO" => ("info", "info"), _ => ("", "") };
    if one.is_empty() { format!("{n} {}", escape(&status.to_lowercase())) } else { format!("{n} {}", if n == 1 { one } else { many }) }
}

/// The summary bar above a log's lines: the format, the counts (failures and errors first), and each
/// failure linked to its line (#L<n>, the lined view's row ids).
pub fn summary_html(s: &Summary) -> String {
    let rank = |st: &str| match st { "FAIL" => 0, "ERROR" => 1, "WARNING" => 2, "SKIP" => 3, "PASS" => 4, _ => 5 };
    let mut counts: Vec<&(String, u64)> = s.counts.iter().collect();
    counts.sort_by_key(|(st, _)| rank(st));
    let bad = |st: &str| matches!(st, "FAIL" | "ERROR");
    let mut h = format!("<section class=\"log-summary\"><p><b>{}</b>", escape(s.format.trim_end_matches("_text")));
    for (st, n) in counts {
        h += &format!(" · <span class=\"{}\">{}</span>", if bad(st) { "bad" } else { "" }, words(st, *n));
    }
    h += "</p>";
    if !s.issues.is_empty() {
        h += "<ol>";
        for (line, st, msg) in &s.issues {
            let at = if *line > 0 { format!("<a href=\"#L{line}\">line {line}</a>") } else { String::new() };
            h += &format!("<li>{at} <span class=\"bad\">{}</span> {}</li>", escape(&st.to_lowercase()), escape(msg));
        }
        h += "</ol>";
    }
    h + "</section>"
}

/// The summary without links to lines that `page` does not draw (a severity chip hid them):
/// "line n" stays as text, so the failure is still listed and the chip still means hide.
pub fn unlink_hidden(summary: &str, page: &str) -> String {
    let mut h = summary.to_string();
    for part in summary.split("<a href=\"#L").skip(1) {
        let Some((n, _)) = part.split_once('"') else { continue };
        if !page.contains(&format!("id=\"L{n}\"")) { h = h.replace(&format!("<a href=\"#L{n}\">line {n}</a>"), &format!("line {n}")); }
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn the_summary_names_the_format_and_counts() {
        let s = Summary { format: "pytest_text".into(), counts: vec![("PASS".into(), 2), ("FAIL".into(), 1), ("SKIP".into(), 1)],
            issues: vec![(11, "FAIL".into(), "assert 1 == 2 <x>".into())] };
        let h = summary_html(&s);
        assert!(h.contains("pytest") && !h.contains("pytest_text"), "the format, without _text: {h}");
        assert!(h.contains("1 failed") && h.contains("2 passed") && h.contains("1 skipped"), "{h}");
        assert!(h.find("1 failed").unwrap() < h.find("2 passed").unwrap(), "failures first: {h}");
        assert!(h.contains("<a href=\"#L11\">") && h.contains("assert 1 == 2 &lt;x&gt;"), "a failure links to its line, escaped: {h}");
        let g = summary_html(&Summary { format: "gcc_text".into(), counts: vec![("ERROR".into(), 1), ("WARNING".into(), 3)], issues: vec![] });
        assert!(g.contains("1 error") && g.contains("3 warnings"), "{g}");
    }
    // Security review of 2606257: a status duck_hunt does not name went into the HTML unescaped.
    #[test] fn an_unknown_status_is_escaped() {
        let h = summary_html(&Summary { format: "x<i>".into(), counts: vec![("<img src=x>".into(), 1)], issues: vec![] });
        assert!(!h.contains("<img") && !h.contains("<i>") && h.contains("&lt;img src=x&gt;"), "{h}");
    }
    #[test] fn only_a_known_format_is_a_log() {
        assert!(is_log("pytest_text") && is_log("gcc_text"));
        assert!(!is_log("unknown") && !is_log(""));
    }
}
