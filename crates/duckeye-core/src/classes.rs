//! Class views (design 9): a code tree and a log as Doc variants, built in the app from sitting_duck's
//! read_ast and duck_hunt's read_duck_hunt_log (engine p9 has no `ast:`/`log:` doc_reader format).
//! Each block is written with its attributes as `data-*` (the 9.7 names), so the view's CSS keys on
//! attributes, not class names, and can move to a dmb sheet when doc_reader gives these blocks.
//! The view frame has no script: folding is `<details>`, and a line chip is a link the app handles.

/// The Data tables a class names (panduck Round 3 placeholders: one constant each, so a rename is one line).
pub const NODES_TABLE: &str = "nodes";
pub const DEFINITIONS_TABLE: &str = "definitions";
pub const EVENTS_TABLE: &str = "events";
pub const GROUPS_TABLE: &str = "groups";

/// sitting_duck grammars in engine p7 and later (the same list the Contents uses).
const GRAMMARS: &[&str] = &["bash", "c", "cpp", "go", "java", "javascript", "python", "rust", "sql", "typescript"];

/// The class views' own CSS, keyed on the blocks' `data-*` attributes (design 9.3 rule 3), so it can move to a dmb sheet.
pub const CLASS_CSS: &str = "\
.ln{display:inline-block;min-width:3ch;margin-right:1ch;text-align:right;text-indent:0;opacity:.75;user-select:none}\
.ast-code{white-space:pre-wrap;overflow-wrap:anywhere;tab-size:4}.cl{display:block;padding-left:calc(6ch + var(--i,0ch));text-indent:calc(-6ch - var(--i,0ch))}\
.line-chip{white-space:nowrap;position:relative;z-index:1;font:.75em/1.4 monospace;padding:0 .4em;border:1px solid currentColor;border-radius:1em;text-decoration:none}\
.line-chip::after{content:'';position:absolute;left:50%;top:50%;width:48px;height:48px;transform:translate(-50%,-50%)}\
p.event{min-height:48px}.ast-outline li,.log-section li{line-height:48px}\
.ast-outline a:not(.line-chip),.log-section li a:not(.line-chip){display:inline-block;min-width:48px}\
.ast-def:not([data-nest=\"0\"])>:is(h2,h3,h4,h5,h6,.ast-sig){margin-left:8px;padding-left:8px;border-left:2px solid rgba(128,128,128,.35)}\
.ast-def:not([data-nest=\"0\"]):not([data-nest=\"1\"])>:is(h2,h3,h4,h5,h6,.ast-sig){margin-left:24px}\
.ast-sig{margin:.1em 0;opacity:.7;font-family:monospace}.event{margin:.3em 0;padding-left:.5em;border-left:3px solid transparent}\
.event-sev{text-transform:uppercase;font-size:.75em}\
[data-severity=error]{border-left-color:#d33;background:rgba(220,50,50,.12)}[data-severity=error] .event-sev{color:#d33}\
[data-severity=warning]{border-left-color:#c80;background:rgba(220,150,0,.12)}[data-severity=warning] .event-sev{color:#c80}\
.log-line{font-family:monospace;white-space:pre-wrap;overflow-wrap:anywhere;border-left:3px solid transparent;padding-left:calc(.5em + 6ch);text-indent:-6ch}\
details.log-quiet>summary,details.event-fold>summary{cursor:pointer;opacity:.7;line-height:48px;text-indent:0}.log-counts{font-size:.8em;margin-left:.5em}\
@supports (color:light-dark(#000,#fff)){\
.line-chip{color:color-mix(in srgb,var(--link) 60%,light-dark(#000,#fff))}\
.ln{opacity:1;color:color-mix(in srgb,var(--muted) 55%,light-dark(#000,#fff))}\
[data-severity=error] .event-sev{color:light-dark(#a81c1c,#ff7b72)}\
[data-severity=warning] .event-sev{color:light-dark(#7a4d00,#e8a840)}}";

/// One class, function or method of a source file, as read_ast gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Definition { pub name: String, pub kind: String, pub signature: String, pub start_line: u32, pub end_line: u32, pub nest: u32 }

/// Code › Variant (Reader is "Definitions") and Log › Variant (Reader is "Sections"); Errors and
/// Timeline are log-only, Full is code-only. Source and a log's Lines are not drawn from blocks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Variant { Reader, Full, Outline, Errors, Timeline }

/// The severity chips of a log: which events show in every variant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown { pub error: bool, pub warning: bool, pub other: bool }

impl Shown {
    pub const ALL: Shown = Shown { error: true, warning: true, other: true };
    fn has(&self, severity: &str) -> bool {
        match severity { "error" => self.error, "warning" => self.warning, _ => self.other }
    }
}

/// How many errors, warnings and other events a log has: the chips' counts.
pub fn severity_counts(events: &[Event]) -> [usize; 3] {
    let n = |sev: &str| events.iter().filter(|e| e.severity == sev).count();
    let (err, warn) = (n("error"), n("warning"));
    [err, warn, events.len() - err - warn]
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The definitions of a file in `language`, in file order. One `?`: the path.
/// Columns: name, kind, signature (the first line of its source), start_line, end_line, nest.
/// None for a language engine p7 has no grammar for.
pub fn definitions_sql(language: &str) -> Option<String> {
    if !GRAMMARS.contains(&language) { return None; }
    Some(format!("{} SELECT name, type AS kind, trim(sig) AS signature, start_line, end_line, nest FROM n ORDER BY start_line, node_id",
        definitions_cte(language)))
}

/// The one rule for what is a definition (the code view and the Contents): `n` is the named constructs
/// of read_ast with their nesting, less (#119)
/// - a variable inside a function: a local stays in its function's block;
/// - a second node for the same thing (C's declarator, JavaScript's `const f = () => ...`), which has
///   its outer definition's name and first line. A class is not such an outer node: a constructor stays.
/// A Python decorated definition starts at its decorator. Every definition starts at the comments and
/// attributes directly above it, as the CLI's -Q shows it (#79): `cm` is those rows, `above` the lines
/// they cover that hold no code, when no code shares their first line before them (so a comment that
/// ends a line of code stays with that line, and one that starts an item's line stays with that item),
/// and `run` gives each such line the top of its unbroken run.
pub(crate) fn definitions_cte(language: &str) -> String {
    format!("WITH a AS (SELECT * FROM read_ast(?, '{language}')), \
     d0 AS (SELECT node_id, parent_id, descendant_count, name, type, start_line, end_line, split_part(peek, chr(10), 1) AS sig, \
            semantic_type_to_string(semantic_type) AS st, type ILIKE '%function%' OR type ILIKE '%method%' AS callable FROM a \
            WHERE is_definition(semantic_type) AND is_construct(flags) AND coalesce(name, '') <> '' AND depth > 0), \
     d1 AS (SELECT * FROM d0 c WHERE NOT EXISTS (SELECT 1 FROM d0 p WHERE p.node_id < c.node_id AND c.node_id <= p.node_id + p.descendant_count \
            AND ((c.st = 'DEFINITION_VARIABLE' AND p.st = 'DEFINITION_FUNCTION') \
              OR (p.name = c.name AND p.start_line = c.start_line AND p.st IN ('DEFINITION_VARIABLE', 'DEFINITION_FUNCTION'))))), \
     cm AS (SELECT node_id, descendant_count, start_line::BIGINT AS first_line, \
            CASE WHEN type = 'line_comment' THEN start_line ELSE end_line END::BIGINT AS last_line \
            FROM a WHERE is_comment(semantic_type) OR type IN ('attribute_item', 'decorator')), \
     code AS (SELECT line, min(node_id) AS node_id FROM (SELECT node_id, unnest([start_line, end_line])::BIGINT AS line FROM a WHERE depth > 0 \
            AND node_id NOT IN (SELECT unnest(range(node_id::BIGINT, node_id::BIGINT + descendant_count::BIGINT + 1)) FROM cm)) GROUP BY line), \
     above AS (SELECT DISTINCT unnest(range(m.first_line, m.last_line + 1)) AS line FROM cm m LEFT JOIN code k ON k.line = m.first_line \
            WHERE k.node_id IS NULL OR k.node_id > m.node_id EXCEPT SELECT line FROM code), \
     run AS (SELECT line, min(line) OVER (PARTITION BY island) AS top FROM (SELECT line, line - row_number() OVER (ORDER BY line) AS island FROM above)), \
     d AS (SELECT c.* REPLACE (coalesce(r.top, w.start_line, c.start_line) AS start_line, \
            (c.callable OR EXISTS (SELECT 1 FROM d0 x WHERE x.node_id > c.node_id AND x.node_id <= c.node_id + c.descendant_count \
                AND x.name = c.name AND x.start_line = c.start_line AND x.callable AND c.st = 'DEFINITION_VARIABLE')) AS callable) \
           FROM d1 c LEFT JOIN a w ON w.node_id = c.parent_id AND w.type = 'decorated_definition' \
           LEFT JOIN run r ON r.line = coalesce(w.start_line, c.start_line)::BIGINT - 1), \
     n AS (SELECT d.*, (SELECT count(*) FROM d p WHERE p.node_id < d.node_id AND d.node_id <= p.node_id + p.descendant_count) AS nest FROM d)")
}

/// The SQL behind a code class's Data table, by its name (NODES_TABLE or DEFINITIONS_TABLE). One `?`: the path.
pub fn code_table_sql(name: &str, language: &str) -> Option<String> {
    match name {
        NODES_TABLE if GRAMMARS.contains(&language) => Some(format!("SELECT * FROM read_ast(?, '{language}')")),
        DEFINITIONS_TABLE => definitions_sql(language),
        _ => None,
    }
}

/// A block's line chip: its first source line, a link the app turns into the numbered Lines view at that line.
pub fn chip(line: u32) -> String {
    format!("<a class=\"line-chip\" href=\"#L{line}\" data-line=\"{line}\">L{line}</a>")
}

fn numbered(lines: &[(u32, &str)]) -> String {
    let mut h = String::from("<pre class=\"ast-code\"><code>");
    for (n, t) in lines { // A wrapped line goes on under its own indent, capped so that deep code keeps some width.
        let indent: usize = t.chars().take_while(|c| *c == ' ' || *c == '\t').map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>().min(16);
        h += &format!("<span class=\"cl\" style=\"--i:{indent}ch\"><span class=\"ln\">{n}</span>{}\n</span>", escape(t)); }
    h + "</code></pre>"
}

/// Sections nest this deep at most: a fetched file chooses its depth, and each level is a stack frame.
pub(crate) const MAX_NEST: u32 = 32;

/// The section of `defs[*i]`, with the definitions nested in it inside it, in file order (#119), so a
/// block's line numbers have no gap. Lines before `from` are already shown. Moves `i` past them all.
fn def_section(i: &mut usize, from: u32, defs: &[Definition], lines: &[(u32, &str)]) -> String {
    let d = &defs[*i];
    *i += 1;
    let code = |a: u32, b: u32| {
        let (a, b) = (a.max(1) as usize - 1, (b as usize).min(lines.len()));
        if a < b { numbered(&lines[a..b]) } else { String::new() }
    };
    let (mut at, mut body) = (d.start_line.max(from), String::new());
    while *i < defs.len() && defs[*i].nest > d.nest && defs[*i].end_line <= d.end_line {
        // Past MAX_NEST a definition gets no section of its own; its lines stay in this one.
        if d.nest >= MAX_NEST { *i += 1; continue; }
        let (start, end) = (defs[*i].start_line, defs[*i].end_line);
        body += &code(at, start.saturating_sub(1));
        at = at.max(start);
        body += &def_section(i, at, defs, lines);
        at = at.max(end + 1);
    }
    body += &code(at, d.end_line);
    let level = (d.nest + 2).min(6);
    format!(
        "<section class=\"ast-def\" id=\"L{s}\" data-start_line=\"{s}\" data-end_line=\"{e}\" data-kind=\"{k}\" data-nest=\"{nest}\">\
         <h{level}>{name} {chip}</h{level}><p class=\"ast-sig\">{sig}</p>{body}</section>",
        s = d.start_line, e = d.end_line, k = escape(&d.kind), nest = d.nest, name = escape(&d.name), chip = chip(d.start_line),
        sig = escape(&d.signature))
}

/// A code file as Doc blocks: Reader (a section per definition), Full (plus the code between), Outline (the tree).
pub fn ast_html(text: &str, defs: &[Definition], variant: Variant) -> String {
    if variant == Variant::Outline { return outline_html(defs); }
    let lines: Vec<(u32, &str)> = text.lines().enumerate().map(|(i, l)| (i as u32 + 1, l)).collect();
    if defs.is_empty() { return format!("<section class=\"ast-file\" data-start_line=\"1\">{}</section>", numbered(&lines)); }
    let covered = |n: u32| defs.iter().any(|d| n >= d.start_line && n <= d.end_line);
    // Blocks in file order: (first line, html).
    let mut blocks: Vec<(u32, String)> = vec![];
    let mut i = 0;
    while i < defs.len() { blocks.push((defs[i].start_line, def_section(&mut i, 1, defs, &lines))); }
    if variant == Variant::Full {
        let mut run: Vec<(u32, &str)> = vec![];
        let flush = |run: &mut Vec<(u32, &str)>, blocks: &mut Vec<(u32, String)>| {
            if run.iter().any(|(_, t)| !t.trim().is_empty()) {
                let (s, e) = (run[0].0, run[run.len() - 1].0);
                blocks.push((s, format!("<section class=\"ast-between\" id=\"L{s}\" data-start_line=\"{s}\" data-end_line=\"{e}\">{} {}</section>", chip(s), numbered(run))));
            }
            run.clear();
        };
        for l in &lines {
            if covered(l.0) { flush(&mut run, &mut blocks); } else { run.push(*l); }
        }
        flush(&mut run, &mut blocks);
    }
    blocks.sort_by_key(|(s, _)| *s);
    blocks.into_iter().map(|(_, h)| h).collect()
}

/// The definition tree: a list inside a list for a method inside its class.
fn outline_html(defs: &[Definition]) -> String {
    if defs.is_empty() { return "<p class=\"ast-empty\">No classes or functions found.</p>".into(); }
    let mut h = String::from("<ul class=\"ast-outline\">");
    let mut prev = 0u32;
    for (i, d) in defs.iter().enumerate() {
        let n = if i == 0 { 0 } else { d.nest.min(prev + 1) };
        if i > 0 {
            if n > prev { h += "<ul>"; } else { h += "</li>"; for _ in n..prev { h += "</ul></li>"; } }
        }
        h += &format!("<li data-start_line=\"{s}\" data-end_line=\"{e}\" data-kind=\"{k}\"><a href=\"#L{s}\" data-line=\"{s}\">{name}</a> {chip}",
            s = d.start_line, e = d.end_line, k = escape(&d.kind), name = escape(&d.name), chip = chip(d.start_line));
        prev = n;
    }
    h += "</li>";
    for _ in 0..prev { h += "</ul></li>"; }
    h + "</ul>"
}

/// One event of a log, as duck_hunt read it. `section` is its group, else its ref_file, else "".
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Event { pub section: String, pub severity: String, pub status: String, pub message: String, pub ref_file: String, pub ref_line: u32,
    pub error_code: String, pub test_name: String, pub log_line_start: u32, pub log_line_end: u32 }

/// A log's events in log order. One `?`: the path. Columns: section, severity, status, message, ref_file,
/// ref_line, error_code, test_name, log_line_start, log_line_end.
pub fn events_sql() -> String {
    "SELECT coalesce(nullif(\"group\", ''), nullif(ref_file, ''), '') AS section, coalesce(severity, '') AS severity, coalesce(status, '') AS status, \
     coalesce(message, '') AS message, coalesce(ref_file, '') AS ref_file, coalesce(ref_line, 0) AS ref_line, coalesce(error_code, '') AS error_code, \
     coalesce(test_name, '') AS test_name, coalesce(log_line_start, 0) AS log_line_start, coalesce(log_line_end, 0) AS log_line_end \
     FROM read_duck_hunt_log(?) ORDER BY log_line_start NULLS LAST, event_id".into()
}

/// A log's sections: section, events, errors, warnings. One `?`: the path.
pub fn groups_sql() -> String {
    format!("SELECT section, count(*) AS events, count(*) FILTER (WHERE severity = 'error') AS errors, count(*) FILTER (WHERE severity = 'warning') AS warnings \
     FROM ({}) GROUP BY section ORDER BY min(log_line_start)", events_sql())
}

/// The SQL behind a log class's Data table, by its name (EVENTS_TABLE or GROUPS_TABLE). One `?`: the path.
pub fn log_table_sql(name: &str) -> Option<String> {
    match name { EVENTS_TABLE => Some(events_sql()), GROUPS_TABLE => Some(groups_sql()), _ => None }
}

fn section_name(e: &Event) -> &str { if e.section.is_empty() { "log" } else { &e.section } }

/// The events grouped into sections, in the order each section first appears: (name, [(event number, event)]).
fn sections(events: &[Event]) -> Vec<(&str, Vec<(usize, &Event)>)> {
    let mut out: Vec<(&str, Vec<(usize, &Event)>)> = vec![];
    for (i, e) in events.iter().enumerate() {
        let name = section_name(e);
        match out.iter_mut().find(|(n, _)| *n == name) { Some((_, v)) => v.push((i + 1, e)), None => out.push((name, vec![(i + 1, e)])) }
    }
    out
}

fn event_attrs(e: &Event) -> String {
    format!("data-severity=\"{}\" data-status=\"{}\" data-ref_file=\"{}\" data-ref_line=\"{}\" data-error_code=\"{}\" data-log_line_start=\"{}\" data-log_line_end=\"{}\"",
        escape(&e.severity), escape(&e.status), escape(&e.ref_file), e.ref_line, escape(&e.error_code), e.log_line_start, e.log_line_end)
}

fn event_html(n: usize, e: &Event) -> String {
    let at = if e.ref_file.is_empty() { String::new() } else if e.ref_line > 0 { format!(" <code class=\"event-at\">{}:{}</code>", escape(&e.ref_file), e.ref_line) } else { format!(" <code class=\"event-at\">{}</code>", escape(&e.ref_file)) };
    let code = if e.error_code.is_empty() { String::new() } else { format!(" <code class=\"event-code\">{}</code>", escape(&e.error_code)) };
    format!("<p class=\"event\" id=\"e{n}\" {attrs}><b class=\"event-sev\">{sev}</b> {msg}{at}{code} {chip}</p>",
        attrs = event_attrs(e), sev = escape(&e.severity), msg = escape(&e.message), chip = chip(e.log_line_start))
}

/// A log as blocks: sections (by group, else ref_file, else one), one paragraph per event with a line chip.
/// Sections folds all but the errors; Errors lists errors and warnings only; Timeline is log order.
pub fn log_html(events: &[Event], variant: Variant) -> String { log_html_shown(events, variant, Shown::ALL) }

/// log_html with only the severities the chips show. Event numbers stay those of the whole log.
pub fn log_html_shown(events: &[Event], variant: Variant, shown: Shown) -> String {
    if events.is_empty() { return "<p class=\"log-empty\">No events found in this log.</p>".into(); }
    let wanted = |e: &Event| shown.has(&e.severity) && (variant != Variant::Errors || e.severity == "error" || e.severity == "warning");
    let none = "<p class=\"log-empty\">No events match the chips.</p>";
    let mut h = String::new();
    if variant == Variant::Timeline {
        for (i, e) in events.iter().enumerate().filter(|(_, e)| wanted(e)) { h += &event_html(i + 1, e); }
        return if h.is_empty() { none.into() } else { format!("<section class=\"log-timeline\">{h}</section>") };
    }
    for (name, all) in sections(events) {
        let evs: Vec<_> = all.into_iter().filter(|(_, e)| wanted(e)).collect();
        if evs.is_empty() { continue; }
        let count = |sev: &str| evs.iter().filter(|(_, e)| e.severity == sev).count();
        match variant {
            Variant::Outline => {
                h += &format!("<section class=\"log-section\"><h2>{}{}</h2><ul>", escape(name), counts_html(count("error"), count("warning")));
                for (n, e) in evs { h += &format!("<li><a href=\"#e{n}\">{}</a> {}</li>", escape(if e.test_name.is_empty() { &e.severity } else { &e.test_name }), chip(e.log_line_start)); }
                h += "</ul></section>";
            }
            Variant::Errors => {
                h += &format!("<section class=\"log-section\"><h2>{}{}</h2>", escape(name), counts_html(count("error"), count("warning")));
                for sev in ["error", "warning"] { for (n, e) in evs.iter().filter(|(_, e)| e.severity == sev) { h += &event_html(*n, e); } }
                h += "</section>";
            }
            // Problems first: errors open, then the warnings and everything else, each behind a <details>.
            _ => {
                h += &format!("<section class=\"log-section\"><h2>{}</h2>", escape(name));
                for (n, e) in evs.iter().filter(|(_, e)| e.severity == "error") { h += &event_html(*n, e); }
                let fold = |h: &mut String, label: String, keep: &dyn Fn(&Event) -> bool| {
                    let rest: Vec<_> = evs.iter().filter(|(_, e)| keep(e)).collect();
                    if rest.is_empty() { return; }
                    *h += &format!("<details class=\"event-fold\"><summary>{label}</summary>");
                    for (n, e) in rest { *h += &event_html(*n, e); }
                    *h += "</details>";
                };
                fold(&mut h, format!("⚠ {}", count("warning")), &|e| e.severity == "warning");
                fold(&mut h, format!("{} more", evs.iter().filter(|(_, e)| e.severity != "error" && e.severity != "warning").count()), &|e| e.severity != "error" && e.severity != "warning");
                h += "</section>";
            }
        }
    }
    if h.is_empty() { none.into() } else { h }
}

/// "✗ 3 ⚠ 1" for a section's header; a zero count is left out.
fn counts_html(errors: usize, warnings: usize) -> String {
    let mut parts = vec![];
    if errors > 0 { parts.push(format!("✗ {errors}")); }
    if warnings > 0 { parts.push(format!("⚠ {warnings}")); }
    if parts.is_empty() { String::new() } else { format!(" <span class=\"log-counts\">{}</span>", parts.join(" ")) }
}

/// A quiet run of more than this many lines folds into one "… N lines" line.
const QUIET_FOLD: usize = 2;

/// A log in full: every line in order, event lines marked with their attributes, quiet runs folded as "… N lines".
pub fn log_full_html(text: &str, events: &[Event]) -> String { log_full_html_shown(text, events, Shown::ALL) }

/// log_full_html without the lines of the events the chips hide.
pub fn log_full_html_shown(text: &str, events: &[Event], shown: Shown) -> String {
    // Line -> the first event that covers it, built once: a scan per line is lines x events (N1 of #149).
    let mut index = vec![usize::MAX; text.lines().count() + 1];
    for (k, e) in events.iter().enumerate().filter(|(_, e)| e.log_line_start > 0) {
        let end = (e.log_line_end.max(e.log_line_start) as usize).min(index.len() - 1);
        for slot in index.iter_mut().take(end + 1).skip(e.log_line_start as usize) { if *slot == usize::MAX { *slot = k; } }
    }
    let event_at = |n: u32| events.get(index[n as usize]).map(|e| (index[n as usize], e));
    let mut h = String::from("<section class=\"log-full\">");
    let mut quiet: Vec<String> = vec![];
    let flush = |h: &mut String, quiet: &mut Vec<String>| {
        if quiet.len() > QUIET_FOLD { *h += &format!("<details class=\"log-quiet\"><summary>… {} lines</summary>{}</details>", quiet.len(), quiet.concat()); } else { *h += &quiet.concat(); }
        quiet.clear();
    };
    for (i, line) in text.lines().enumerate() {
        let n = i as u32 + 1;
        // Every line is an anchor: Find ":N" goes to any of them.
        let body = format!("<span class=\"ln\" id=\"L{n}\">{n}</span>{}", escape(line));
        match event_at(n) {
            None => quiet.push(format!("<div class=\"log-line\">{body}</div>")),
            Some((_, e)) if !shown.has(&e.severity) => {}
            Some((k, e)) => {
                flush(&mut h, &mut quiet);
                let id = if n == e.log_line_start { format!(" id=\"e{}\"", k + 1) } else { String::new() };
                h += &format!("<div class=\"log-line event\"{id} {}>{body}</div>", event_attrs(e));
            }
        }
    }
    flush(&mut h, &mut quiet);
    h + "</section>"
}

/// The anchors of a log's errors, in order ("e1", "e3"): what the app bar's "next error" steps through.
/// Reader and Full write each one as an element id (`event_html`, `log_full_html`).
pub fn error_anchors(events: &[Event]) -> Vec<String> { error_anchors_shown(events, Shown::ALL) }

/// error_anchors: none when the chips hide the errors.
pub fn error_anchors_shown(events: &[Event], shown: Shown) -> Vec<String> {
    if !shown.error { return vec![]; }
    events.iter().enumerate().filter(|(_, e)| e.severity == "error").map(|(i, _)| format!("e{}", i + 1)).collect()
}

#[cfg(test)]
mod modes_tests {
    use super::*;
    fn ev(sev: &str, msg: &str, line: u32) -> Event {
        Event { section: "a.py".into(), severity: sev.into(), message: msg.into(), log_line_start: line, log_line_end: line, ..Default::default() }
    }
    fn events() -> Vec<Event> { vec![ev("info", "PASSED-one", 1), ev("warning", "WARN-two", 2), ev("error", "ERR-three", 3)] }

    #[test] fn errors_and_warnings_shows_only_errors_and_warnings() {
        let h = log_html(&events(), Variant::Errors);
        assert!(h.contains("ERR-three") && h.contains("WARN-two") && !h.contains("PASSED-one"), "{h}");
        assert!(!h.contains("<details"), "nothing is folded away: {h}");
    }
    #[test] fn timeline_is_every_event_in_log_order() {
        let h = log_html(&events(), Variant::Timeline);
        let at = |m: &str| h.find(m).unwrap_or_else(|| panic!("no {m}: {h}"));
        assert!(at("PASSED-one") < at("WARN-two") && at("WARN-two") < at("ERR-three"), "{h}");
    }
    #[test] fn a_hidden_severity_leaves_every_variant_and_keeps_the_event_numbers() {
        let shown = Shown { error: true, warning: false, other: false };
        for v in [Variant::Reader, Variant::Errors, Variant::Timeline] {
            let h = log_html_shown(&events(), v, shown);
            assert!(h.contains("id=\"e3\"") && !h.contains("WARN-two") && !h.contains("PASSED-one"), "{v:?}: {h}");
        }
        let full = log_full_html_shown("pass\nwarn\nboom\n", &events(), shown);
        assert!(full.contains("boom") && !full.contains(">warn<") && !full.contains("</span>warn"), "{full}");
        assert_eq!(error_anchors_shown(&events(), Shown { error: false, ..shown }), Vec::<String>::new());
    }
    #[test] fn raw_log_lines_have_a_line_anchor() {
        assert!(log_full_html("pass\nwarn\nboom\n", &events()).contains("id=\"L3\""));
    }
    /// Find ":N" needs line N's anchor whether or not the line is an event (review F1 of #149).
    #[test] fn every_log_line_has_a_line_anchor() {
        let h = log_full_html("head\nnoise\nnoise\nnoise\nwarn\nboom\n", &[ev("warning", "w", 5), ev("error", "e", 6)]);
        for n in 1..=6 { assert!(h.contains(&format!("id=\"L{n}\"")), "no L{n}: {h}"); }
    }
    /// The whole Lines page, so that a faster line lookup cannot change what is drawn (N1 of #149):
    /// overlapping events (the first wins), no line, an end before the start, an end past the log,
    /// a hidden severity and a folded quiet run.
    #[test] fn the_lines_page_is_the_same_whatever_finds_each_line_its_event() {
        let span = |sev: &str, start: u32, end: u32| Event { log_line_end: end, ..ev(sev, "m", start) };
        let events = [span("info", 4, 5), span("error", 5, 6), span("info", 0, 9), span("warning", 7, 0), span("error", 9, 99)];
        let h = log_full_html_shown("a\nb\nc\nd\ne\nf\ng\nh<\ni\n", &events, Shown { error: true, warning: false, other: true });
        let body = |n: u32, t: &str| format!("<span class=\"ln\" id=\"L{n}\">{n}</span>{t}");
        let quiet = |n, t| format!("<div class=\"log-line\">{}</div>", body(n, t));
        let row = |k: usize, id: &str, n, t| format!("<div class=\"log-line event\"{id} {}>{}</div>", event_attrs(&events[k]), body(n, t));
        let want = format!("<section class=\"log-full\"><details class=\"log-quiet\"><summary>… 3 lines</summary>{}{}{}</details>{}{}{}{}{}</section>",
            quiet(1, "a"), quiet(2, "b"), quiet(3, "c"), row(0, " id=\"e1\"", 4, "d"), row(0, "", 5, "e"), row(1, "", 6, "f"),
            quiet(8, "h&lt;"), row(4, " id=\"e5\"", 9, "i"));
        assert_eq!(h, want);
    }
}
