//! Class views (design 9, phases 1-4). Host tests; the SQL ones run an x86 build of engine p9
//! (`DUCKEYE_TEST_P7_DUCKDB`, as the other read_ast / duck_hunt tests do).
use duckeye_core::classes::*;
use std::process::Command;

fn fixture(name: &str) -> String { format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR")) }

fn run_sql(sql: &str, path: &str) -> String {
    let bin = std::env::var("DUCKEYE_TEST_P7_DUCKDB").expect("set DUCKEYE_TEST_P7_DUCKDB to an x86 build of engine p7 or later");
    let q = sql.replacen('?', &format!("'{path}'"), 1);
    let out = Command::new(&bin).args(["-no-agent", "-csv", "-noheader", "-c", &q]).output().unwrap();
    assert!(out.status.success(), "{q}\n{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

const SRC: &str = "import os\n\nclass Pond:\n    def count(self):\n        return 1 < 2\n\ndef visit(d):\n    return d\n";
fn defs() -> Vec<Definition> {
    let d = |name: &str, kind: &str, s, e, nest| Definition { name: name.into(), kind: kind.into(), signature: format!("{name}()"), start_line: s, end_line: e, nest };
    vec![d("Pond", "class_definition", 3, 5, 0), d("count", "function_definition", 4, 5, 1), d("visit", "function_definition", 7, 8, 0)]
}

// ---- Phase 1: a code tree

#[test]
fn the_chip_names_its_line_and_carries_it() {
    let c = chip(12);
    assert!(c.contains(">L12<") && c.contains("data-line=\"12\""), "a chip says L12 and carries the number for the app: {c}");
}

#[test]
fn reader_is_one_section_per_definition_numbered_from_its_real_line() {
    let h = ast_html(SRC, &defs(), Variant::Reader);
    for id in ["L3", "L4", "L7"] { assert!(h.contains(&format!("id=\"{id}\"")), "a section for the definition starting at {id}: {h}"); }
    assert!(h.contains("data-start_line=\"4\"") && h.contains("data-end_line=\"5\""), "block attributes are data-*: {h}");
    assert!(h.contains(">L4<"), "a line chip per block: {h}");
    assert!(h.contains("<span class=\"ln\">8</span>"), "visit's body keeps its real line number 8: {h}");
    assert!(!h.contains("import os"), "Reader leaves the code between definitions out: {h}");
}

#[test]
fn a_nested_definition_is_not_printed_twice() {
    let h = ast_html(SRC, &defs(), Variant::Reader);
    assert_eq!(h.matches("return 1 &lt; 2").count(), 1, "the method's body sits in the method's section only: {h}");
}

#[test]
fn full_adds_the_code_between_definitions() {
    let h = ast_html(SRC, &defs(), Variant::Full);
    assert!(h.contains("import os") && h.contains("<span class=\"ln\">1</span>"), "the import, numbered from line 1: {h}");
    assert!(h.find("import os").unwrap() < h.find("class Pond").unwrap(), "in file order: {h}");
}

#[test]
fn outline_is_the_definition_tree_with_links() {
    let h = ast_html(SRC, &defs(), Variant::Outline);
    assert!(h.contains("href=\"#L3\"") && h.contains("href=\"#L4\"") && h.contains("href=\"#L7\""), "{h}");
    assert!(!h.contains("return d"), "an outline holds no code: {h}");
    assert!(h.find("Pond").unwrap() < h.find("count").unwrap() && h.find("count").unwrap() < h.find("visit").unwrap(), "{h}");
    assert!(h.matches("<ul").count() >= 2, "a method sits in a list inside its class: {h}");
}

#[test]
fn code_is_escaped_and_the_view_has_no_script() {
    for v in [Variant::Reader, Variant::Full, Variant::Outline] {
        let h = ast_html("class A:\n    x = '<script>alert(1)</script>'\n", &[Definition { name: "A<b>".into(), kind: "class_definition".into(), signature: "A".into(), start_line: 1, end_line: 2, nest: 0 }], v);
        assert!(!h.contains("<script") && !h.contains("<b>"), "{v:?}: {h}");
    }
}

#[test]
fn a_file_without_definitions_still_reads() {
    let h = ast_html("x = 1\n", &[], Variant::Reader);
    assert!(h.contains("x = 1"), "the whole file, numbered, when there is nothing to section: {h}");
}

#[test]
fn the_definitions_come_from_read_ast_with_their_lines() {
    let sql = definitions_sql("python").expect("python has a grammar");
    let out = run_sql(&sql, &fixture("outline.py"));
    let rows: Vec<Vec<&str>> = out.lines().map(|l| l.split(',').collect()).collect();
    assert_eq!(rows.iter().map(|r| r[0]).collect::<Vec<_>>(), ["Pond", "count", "visit"], "{out}");
    assert_eq!(rows.iter().map(|r| r[3]).collect::<Vec<_>>(), ["1", "4", "8"], "start lines: {out}");
    assert_eq!(rows.iter().map(|r| r[5]).collect::<Vec<_>>(), ["0", "1", "0"], "nesting: {out}");
    assert!(definitions_sql("cobol").is_none(), "no grammar, no view");
}

#[test]
fn the_data_tables_are_named_by_one_constant_each() {
    assert_eq!((NODES_TABLE, DEFINITIONS_TABLE), ("nodes", "definitions"));
    assert!(code_table_sql(NODES_TABLE, "python").unwrap().contains("read_ast"));
    assert_eq!(code_table_sql(DEFINITIONS_TABLE, "python"), definitions_sql("python"));
    assert!(code_table_sql("nope", "python").is_none());
}

// ---- Phase 2: a log, plain

fn ev(section: &str, sev: &str, msg: &str, file: &str, line: u32, start: u32) -> Event {
    Event { section: section.into(), severity: sev.into(), status: sev.to_uppercase(), message: msg.into(), ref_file: file.into(), ref_line: line,
        error_code: if sev == "warning" { "-Wunused".into() } else { String::new() }, test_name: String::new(), log_line_start: start, log_line_end: start }
}
fn events() -> Vec<Event> {
    vec![ev("src/pond.c", "error", "expected ; before }", "src/pond.c", 12, 1), ev("src/pond.c", "warning", "unused <x>", "src/pond.c", 20, 2), ev("src/lake.c", "error", "bad", "src/lake.c", 3, 5)]
}

#[test]
fn the_events_come_from_duck_hunt_with_their_log_lines() {
    let out = run_sql(&events_sql(), &fixture("gcc.log"));
    let rows: Vec<Vec<&str>> = out.lines().map(|l| l.split(',').collect()).collect();
    assert_eq!(rows.len(), 2, "{out}");
    assert_eq!(rows[0][..2], ["src/pond.c", "error"], "the section is the ref_file when duck_hunt gives no group: {out}");
    assert_eq!((rows[0][8], rows[1][8]), ("1", "2"), "log_line_start, in log order: {out}");
    assert_eq!(rows[1][6], "-Wunused-variable", "the error code: {out}");
}

#[test]
fn the_groups_count_their_events() {
    let out = run_sql(&groups_sql(), &fixture("gcc.log"));
    assert_eq!(out.trim(), "src/pond.c,2,1,1", "section, events, errors, warnings: {out}");
}

#[test]
fn the_log_tables_are_named_by_one_constant_each() {
    assert_eq!((EVENTS_TABLE, GROUPS_TABLE), ("events", "groups"));
    assert_eq!(log_table_sql(EVENTS_TABLE), Some(events_sql()));
    assert_eq!(log_table_sql(GROUPS_TABLE), Some(groups_sql()));
    assert!(log_table_sql("nope").is_none());
}

#[test]
fn a_log_reads_as_sections_with_one_paragraph_per_event() {
    for v in [Variant::Reader, Variant::Full] {
        let h = log_html(&events(), v);
        assert_eq!(h.matches("class=\"event\"").count(), 3, "{v:?}: {h}");
        assert!(h.find("src/pond.c").unwrap() < h.find("src/lake.c").unwrap(), "sections in order of first event: {h}");
        assert!(h.contains("data-severity=\"error\"") && h.contains("data-ref_file=\"src/pond.c\"") && h.contains("data-ref_line=\"12\"")
            && h.contains("data-error_code=\"-Wunused\"") && h.contains("data-log_line_start=\"1\"") && h.contains("data-log_line_end=\"1\""), "attributes as data-*: {h}");
        assert!(h.contains("id=\"e1\"") && h.contains("id=\"e3\""), "each event has an anchor: {h}");
        assert!(h.contains(">L5<") && h.contains("src/lake.c:3"), "a line chip and file:line: {h}");
    }
}

#[test]
fn an_event_message_is_escaped_and_the_view_has_no_script() {
    for v in [Variant::Reader, Variant::Full, Variant::Outline] {
        let h = log_html(&events(), v);
        assert!(!h.contains("<x>") && !h.contains("<script"), "{v:?}: {h}");
    }
    assert!(log_html(&events(), Variant::Reader).contains("unused &lt;x&gt;"));
}

#[test]
fn events_without_a_group_or_file_make_one_section() {
    let h = log_html(&[ev("", "error", "boom", "", 0, 4)], Variant::Reader);
    assert!(h.matches("<section").count() == 1 && h.contains(">log<"), "one section named log: {h}");
    assert!(!h.contains(":0"), "no file:line when there is no file: {h}");
}

#[test]
fn outline_lists_each_section_with_its_events() {
    let h = log_html(&events(), Variant::Outline);
    assert!(h.contains("src/pond.c") && h.contains("src/lake.c") && h.contains("href=\"#e1\"") && h.contains("href=\"#e3\""), "{h}");
    assert!(!h.contains("expected ;"), "an outline holds no messages: {h}");
}

#[test]
fn a_log_with_no_events_says_so() {
    assert!(log_html(&[], Variant::Reader).contains("No events"));
}

// ---- Phase 3: log styling (own)

/// How many <details> are open (not yet closed) just before `at`.
fn depth_at(h: &str, at: usize) -> i32 { h[..at].matches("<details").count() as i32 - h[..at].matches("</details>").count() as i32 }

#[test]
fn reader_shows_errors_open_and_folds_warnings() {
    let h = log_html(&events(), Variant::Reader);
    assert_eq!(depth_at(&h, h.find("expected ;").unwrap()), 0, "an error is open: {h}");
    assert_eq!(depth_at(&h, h.find("unused").unwrap()), 1, "a warning sits inside a <details>: {h}");
    assert!(h.contains("⚠ 1"), "the fold says what it holds: {h}");
    assert!(h.find("expected ;").unwrap() < h.find("unused").unwrap(), "problems first: {h}");
    assert!(h.contains("id=\"e2\""), "a folded event keeps its anchor: {h}");
}

#[test]
fn outline_counts_errors_and_warnings_per_section() {
    let h = log_html(&events(), Variant::Outline);
    let pond = &h[h.find("src/pond.c").unwrap()..h.find("src/lake.c").unwrap()];
    assert!(pond.contains("✗ 1") && pond.contains("⚠ 1"), "{pond}");
    let lake = &h[h.find("src/lake.c").unwrap()..];
    assert!(lake.contains("✗ 1") && !lake.contains("⚠"), "a section with no warnings shows none: {lake}");
}

#[test]
fn the_view_css_keys_on_block_attributes() {
    assert!(CLASS_CSS.contains("[data-severity=error]") && CLASS_CSS.contains("[data-severity=warning]"), "{CLASS_CSS}");
    assert!(!CLASS_CSS.contains(".error") && !CLASS_CSS.contains(".warning"), "no class-name selectors: {CLASS_CSS}");
}

fn log_text() -> String {
    let mut l: Vec<String> = vec!["src/a.c:1: error: <bad>".into(), "src/a.c:2: warning: odd".into()];
    for i in 3..9 { l.push(format!("quiet line {i}")); }
    l.push("src/a.c:9: error: worse".into());
    l.push("tail".into());
    l.join("\n") + "\n"
}
fn full_events() -> Vec<Event> { vec![ev("", "error", "<bad>", "src/a.c", 1, 1), ev("", "warning", "odd", "src/a.c", 2, 2), ev("", "error", "worse", "src/a.c", 9, 9)] }

#[test]
fn full_marks_event_lines_and_folds_quiet_runs() {
    let h = log_full_html(&log_text(), &full_events());
    assert!(h.contains("data-severity=\"error\"") && h.contains("data-severity=\"warning\"") && h.contains("id=\"e1\"") && h.contains("id=\"e3\""), "{h}");
    assert!(h.contains("… 6 lines"), "the six quiet lines fold: {h}");
    let at = h.find("quiet line 5").unwrap();
    assert_eq!(depth_at(&h, at), 1, "folded lines sit in a <details>: {h}");
    assert!(h.contains("<span class=\"ln\" id=\"L5\">5</span>quiet line 5"), "folded lines keep their numbers: {h}");
    assert_eq!(depth_at(&h, h.find("src/a.c:9").unwrap()), 0, "an event line is never folded: {h}");
    assert!(h.contains("&lt;bad&gt;") && !h.contains("<bad>") && !h.contains("<script"), "escaped, no script: {h}");
}

#[test]
fn a_short_quiet_run_stays_open() {
    let h = log_full_html("e\nq1\nq2\ne2\n", &[ev("", "error", "a", "", 0, 1), ev("", "error", "b", "", 0, 4)]);
    assert!(!h.contains("<details") && h.contains("q1") && h.contains("q2"), "two lines are not worth a fold: {h}");
}

#[test]
fn a_multi_line_event_marks_all_its_lines() {
    let e = Event { log_line_start: 2, log_line_end: 4, ..ev("", "error", "boom", "", 0, 2) };
    let h = log_full_html("a\nb\nc\nd\ne\n", &[e]);
    assert_eq!(h.matches("data-severity=\"error\"").count(), 3, "lines 2 to 4: {h}");
    assert_eq!(h.matches("id=\"e1\"").count(), 1, "the anchor is on the first line only: {h}");
}

// ---- Phase 4: next error

#[test]
fn the_error_anchors_are_the_errors_in_log_order() {
    assert_eq!(error_anchors(&events()), ["e1", "e3"], "the warning (e2) is not a stop");
    assert!(error_anchors(&[ev("", "warning", "w", "", 0, 1)]).is_empty(), "no errors: no button");
    assert!(error_anchors(&[]).is_empty());
}

#[test]
fn every_anchor_exists_in_every_variant_the_button_can_act_on() {
    let (evs, text) = (full_events(), log_text());
    let anchors = error_anchors(&evs);
    assert_eq!(anchors, ["e1", "e3"]);
    for (name, h) in [("reader", log_html(&evs, Variant::Reader)), ("full", log_full_html(&text, &evs))] {
        for a in &anchors { assert!(h.contains(&format!("id=\"{a}\"")), "{name} has no #{a}: {h}"); }
    }
}

// ---- #119: blocks nest, and a local stays in its function

#[test]
fn a_local_is_not_a_definition_and_a_decorator_stays_with_its_def() {
    let out = run_sql(&definitions_sql("python").unwrap(), &fixture("nested.py"));
    let rows: Vec<Vec<&str>> = out.lines().map(|l| l.split(',').collect()).collect();
    let col = |i: usize| rows.iter().map(|r| r[i]).collect::<Vec<_>>();
    assert_eq!(col(0), ["Sighting", "day", "from_row", "Survey", "add"], "count and seen are locals: {out}");
    assert_eq!(rows.iter().map(|r| r[r.len() - 3]).collect::<Vec<_>>(), ["1", "3", "5", "11", "12"], "a decorated definition starts at its decorator: {out}");
}

#[test]
fn the_contents_leave_locals_out() {
    let out = run_sql(&duckeye_core::reader::code_toc_sql("python").unwrap(), &fixture("nested.py"));
    assert!(out.contains("add()") && !out.contains("seen") && !out.contains("count"), "{out}");
}

/// The line numbers shown inside the section that opens at `id`, in the order they appear.
fn lines_in_section(h: &str, id: &str) -> Vec<u32> {
    let from = &h[h.find(&format!("id=\"{id}\"")).unwrap()..];
    let (mut depth, mut at) = (1, 0);
    while depth > 0 {
        let close = at + from[at..].find("</section>").expect("the section closes");
        match from[at..close].find("<section") {
            Some(open) => { depth += 1; at += open + "<section".len(); }
            None => { depth -= 1; at = close + "</section>".len(); }
        }
    }
    from[..at].split("<span class=\"ln\">").skip(1).map(|s| s.split('<').next().unwrap().parse().unwrap()).collect()
}

#[test]
fn a_class_block_holds_its_methods_with_no_gap_in_its_lines() {
    let text = std::fs::read_to_string(fixture("nested.py")).unwrap();
    let d = |name: &str, s, e, nest| Definition { name: name.into(), kind: "x".into(), signature: name.into(), start_line: s, end_line: e, nest };
    let defs = [d("Sighting", 1, 8, 0), d("day", 3, 3, 1), d("from_row", 5, 8, 1), d("Survey", 11, 17, 0), d("add", 12, 17, 1)];
    for v in [Variant::Reader, Variant::Full] {
        let h = ast_html(&text, &defs, v);
        assert_eq!(lines_in_section(&h, "L1"), (1..=8).collect::<Vec<_>>(), "{v:?}: Sighting holds from_row: {h}");
        assert_eq!(lines_in_section(&h, "L11"), (11..=17).collect::<Vec<_>>(), "{v:?}: Survey holds add: {h}");
        assert_eq!(lines_in_section(&h, "L12"), (12..=17).collect::<Vec<_>>(), "{v:?}: {h}");
    }
}

/// The names read_ast and the rule give for `source` in `language`, in file order.
fn names(language: &str, file: &str, source: &str) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!("duckeye-119-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(file);
    std::fs::write(&path, source).unwrap();
    let out = run_sql(&definitions_sql(language).unwrap(), path.to_str().unwrap());
    out.lines().map(|l| l.split(',').next().unwrap().to_string()).collect()
}

#[test]
fn no_language_makes_a_local_a_definition() {
    let cases = [
        ("bash", "a.sh", "f() {\n  local inner=2\n}\n"),
        ("c", "a.c", "int f(int arg) {\n  int inner = 2;\n  return inner;\n}\n"),
        ("cpp", "a.cpp", "class K {\n  int f(int arg) {\n    int inner = 2;\n    return inner;\n  }\n};\n"),
        ("go", "a.go", "package p\nfunc f(arg int) int {\n\tinner := 2\n\treturn inner\n}\n"),
        ("java", "K.java", "class K {\n  int f(int arg) {\n    int inner = 2;\n    return inner;\n  }\n}\n"),
        ("javascript", "a.js", "function f(arg) {\n  const inner = 2;\n  return inner;\n}\n"),
        ("python", "a.py", "def f(arg):\n    inner = 2\n    return inner\n"),
        ("rust", "a.rs", "fn f(arg: i32) -> i32 {\n    let inner = 2;\n    inner\n}\n"),
        ("sql", "a.sql", "CREATE FUNCTION f(arg INT) RETURNS INT AS $$ DECLARE inner INT := 2; BEGIN RETURN inner; END $$ LANGUAGE plpgsql;\n"),
        ("typescript", "a.ts", "function f(arg: number) {\n  const inner = 2;\n  return inner;\n}\n"),
    ];
    for (language, file, source) in cases {
        let got = names(language, file, source);
        assert!(got.iter().any(|n| n == "f"), "{language}: the function is listed: {got:?}");
        assert!(!got.iter().any(|n| n == "inner" || n == "arg"), "{language}: {got:?}");
    }
}

#[test]
fn one_thing_is_listed_once_and_a_constructor_stays() {
    let js = names("javascript", "once.js", "const h = (q) => {\n  return q;\n};\n");
    assert_eq!(js.iter().filter(|n| *n == "h").count(), 1, "{js:?}");
    let java = names("java", "Once.java", "class Once { Once() {} }\n");
    assert_eq!(java.iter().filter(|n| *n == "Once").count(), 2, "the class and its constructor: {java:?}");
}

#[test]
fn very_deep_nesting_does_not_overflow_the_stack() {
    // A fetched source file chooses its own depth.
    let defs: Vec<Definition> = (0..50_000).map(|n| Definition { name: "f".into(), kind: "x".into(), signature: "f".into(), start_line: 1, end_line: 1, nest: n }).collect();
    let h = ast_html("deep()\n", &defs, Variant::Reader);
    assert_eq!(h.matches("deep()").count(), 1, "the line is still shown, once");
}

// ---- Long lines (#121): a phone shows every character, and a wrapped line stays apart from the next.

#[test]
fn each_source_line_is_its_own_wrapping_box() {
    let h = ast_html(SRC, &defs(), Variant::Reader);
    assert!(h.contains("<span class=\"cl\" style=\"--i:4ch\"><span class=\"ln\">8</span>    return d\n</span>"), "one box per line, newline inside it, its indent named: {h}");
    assert!(CLASS_CSS.contains(".ast-code{white-space:pre-wrap"), "code wraps: {CLASS_CSS}");
    assert!(CLASS_CSS.contains("text-indent:-"), "with a hanging indent: {CLASS_CSS}");
}

// Teague, 2026-12-07: line numbers and their left border keep one column at every depth.
#[test]
fn nesting_indents_the_headings_and_never_the_code_box() {
    assert!(!CLASS_CSS.contains(".ast-def .ast-def{"), "a nested section must not move its code box: {CLASS_CSS}");
    assert!(CLASS_CSS.contains(".ast-def:not([data-nest=\"0\"])>:is("), "its heading and signature still nest: {CLASS_CSS}");
}

// #124 review: a chip never splits, and a WebView without light-dark() keeps a red ERROR.
#[test]
fn a_chip_stays_whole_and_old_webviews_keep_the_severity_colour() {
    assert!(CLASS_CSS.contains("white-space:nowrap"), "a chip is one box: {CLASS_CSS}");
    let new = CLASS_CSS.find("@supports (color:light-dark(").expect("newer colours sit behind @supports");
    assert!(CLASS_CSS[..new].contains(".event-sev{color:#d33}") && !CLASS_CSS[..new].contains("light-dark("), "plain red first: {CLASS_CSS}");
}

// ---- A definition starts at the doc comments and attributes directly above it (the CLI's -Q, #79)

/// (name, start_line) of each definition of `source`, in file order.
fn starts(language: &str, file: &str, source: &str) -> Vec<(String, u32)> {
    let dir = std::env::temp_dir().join(format!("duckeye-starts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(file);
    std::fs::write(&path, source).unwrap();
    let sql = format!("SELECT name, start_line FROM ({}) ORDER BY start_line", definitions_sql(language).unwrap());
    run_sql(&sql, path.to_str().unwrap()).lines().map(|l| { let (n, s) = l.split_once(',').unwrap(); (n.to_string(), s.parse().unwrap()) }).collect()
}

fn at(rows: &[(&str, u32)]) -> Vec<(String, u32)> { rows.iter().map(|(n, s)| (n.to_string(), *s)).collect() }

#[test]
fn a_rust_definition_starts_at_its_doc_comment_and_attributes() {
    let src = "use std::fmt;\n\n/// The most.\npub const MAX: u32 = 3;\n\n/// Parses.\n#[inline]\npub fn parse(s: &str) -> u32 {\n    s.len() as u32\n}\n";
    assert_eq!(starts("rust", "a.rs", src), at(&[("MAX", 3), ("parse", 6)]));
}

#[test]
fn a_comment_run_of_several_lines_joins_whole() {
    let src = "fn a() {}\n\n/// One.\n/// Two.\n#[allow(\n    dead_code\n)]\n/* three\n   four */\nfn b() {}\n";
    assert_eq!(starts("rust", "b.rs", src), at(&[("a", 1), ("b", 3)]));
}

#[test]
fn a_comment_that_is_not_directly_above_stays_out() {
    // A blank line after it; a comment that ends a line of code; one that follows an opening brace.
    let src = "// loose\n\nfn lone() {}\nconst A: u32 = 1; // about A\nfn b() {}\nimpl S { // about the block\n    fn m(&self) {}\n}\n";
    let rows = starts("rust", "c.rs", src);
    for want in at(&[("lone", 3), ("A", 4), ("b", 5), ("m", 7)]) { assert!(rows.contains(&want), "{want:?} not in {rows:?}"); }
}

#[test]
fn a_python_comment_joins_the_definition_and_its_decorator() {
    let src = "x = 1  # about x\ndef f():\n    pass\n    # the end of f\ndef g():\n    pass\n\n# about visit\n@dec\n# between\ndef visit(d):\n    return d\n";
    let rows = starts("python", "d.py", src);
    for want in at(&[("f", 2), ("g", 5), ("visit", 8)]) { assert!(rows.contains(&want), "{want:?} not in {rows:?}"); }
}

/// Asserts that each case lists each wanted (name, start_line), and reports every case that does not.
fn each_starts(cases: &[(&str, &str, &str, &[(&str, u32)])]) {
    let mut wrong = Vec::new();
    for (language, file, src, want) in cases {
        let rows = starts(language, file, src);
        if !at(want).iter().all(|w| rows.contains(w)) { wrong.push(format!("{file} {src:?}: want {want:?}, got {rows:?}")); }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_comment_or_attribute_on_its_items_own_line_does_not_join_the_next_item() {
    each_starts(&[
        ("rust", "f1.rs", "#[inline] fn a() {}\nfn b() {}\n", &[("a", 1), ("b", 2)]),
        ("rust", "f2.rs", "/** about a */ fn a() {}\nfn b() {}\n", &[("a", 1), ("b", 2)]),
        ("rust", "f3.rs", "/* x */ const A: u32 = 1;\nfn b() {}\n", &[("A", 1), ("b", 2)]),
        ("rust", "f4.rs", "#[cfg(unix)] use std::os;\nfn b() {}\n", &[("b", 2)]),
        ("c", "f5.c", "/* a */ int a(void) { return 0; }\nint b(void) { return 0; }\n", &[("a", 1), ("b", 2)]),
        ("go", "f6.go", "package p\n\n/* a */ func a() {}\nfunc b() {}\n", &[("a", 3), ("b", 4)]),
        ("javascript", "f7.js", "/* a */ function a() {}\nfunction b() {}\n", &[("a", 1), ("b", 2)]),
        // The comment or attribute starts higher up and ends on its item's line.
        ("rust", "f8.rs", "/* One.\n   Two. */ fn a() {}\nfn b() {}\n", &[("a", 1), ("b", 3)]),
        ("rust", "f9.rs", "#[allow(\n    dead_code\n)] fn a() {}\nfn b() {}\n", &[("a", 1), ("b", 4)]),
    ]);
}

#[test]
fn a_comment_on_its_own_line_still_joins_the_item_below() {
    each_starts(&[
        ("rust", "g1.rs", "/// Doc.\n#[inline] fn a() {}\nfn b() {}\n", &[("a", 1), ("b", 3)]),
        ("c", "g2.c", "int x;\n// about f\nint f(void) { return 0; }\n", &[("f", 2)]),
        ("go", "g3.go", "package p\n\n// about f\nfunc f() {}\n", &[("f", 3)]),
        ("javascript", "g4.js", "// about f\nfunction f() {}\n", &[("f", 1)]),
    ]);
}

#[test]
fn the_contents_point_where_the_section_starts() {
    let dir = std::env::temp_dir().join(format!("duckeye-starts-toc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("e.rs");
    std::fs::write(&path, "/// Doc.\nfn a() {}\n").unwrap();
    let out = run_sql(&duckeye_core::reader::code_toc_sql("rust").unwrap(), path.to_str().unwrap());
    // The CLI prints CSV, which doubles each quote.
    assert!(out.contains("\"\"line\"\":1"), "the Contents and the code view share one rule: {out}");
}

// ---- #122: Contents and sections stop at the same depth

/// A Python file whose functions nest `depth` deep: def f0(): def f1(): ... pass.
fn nested_defs_py(depth: usize) -> String {
    let mut s = String::new();
    for i in 0..depth { s += &format!("{}def f{i}():\n", "    ".repeat(i)); }
    s + &format!("{}pass\n", "    ".repeat(depth))
}

#[test]
fn contents_list_no_deeper_than_the_sections_do() {
    let depth = 40;
    let path = std::env::temp_dir().join(format!("deep-{}.py", std::process::id()));
    std::fs::write(&path, nested_defs_py(depth)).unwrap();
    let out = run_sql(&duckeye_core::reader::code_toc_sql("python").unwrap(), path.to_str().unwrap());
    std::fs::remove_file(&path).unwrap();
    let entries = out.matches("\"title\"").count();
    // The sections for the same definitions: one per nest level up to the cap (ast_html's MAX_NEST).
    let defs: Vec<Definition> = (0..depth as u32).map(|n| Definition { name: format!("f{n}"), kind: "function_definition".into(), signature: format!("def f{n}():"), start_line: n + 1, end_line: depth as u32 + 1, nest: n }).collect();
    let sections = ast_html(&nested_defs_py(depth), &defs, Variant::Reader).matches("<section class=\"ast-def\"").count();
    assert!(sections < depth, "the cap cuts sections ({sections} of {depth})");
    assert_eq!(entries, sections, "each Contents entry has a section to go to: {out}");
}
