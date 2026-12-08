//! Which runs the Rust CLI does itself, and which go to the script. Kept narrow on purpose:
//! a path moves here only when scripts/parity.sh shows the same bytes, exit code and stderr.
use duckeye_core::reader::{Output, Reader};

#[derive(Debug, PartialEq)]
pub enum Plan {
    /// `-V`, `--version`: the script's DUCKEYE_VERSION, read at build time.
    Version,
    Render(Render),
    /// The script does it; the reason, for DUCKEYE_RS_TRACE.
    Script(String),
}

#[derive(Debug, PartialEq)]
pub struct Render {
    pub path: String,
    pub reader: Reader,
    pub output: Output,
    pub reading: bool,
}

/// `args` without the program name. `stdout_tty`: colour and the pager are the script's.
pub fn plan(args: &[String], stdout_tty: bool) -> Plan {
    if let [one] = args {
        if one == "-V" || one == "--version" {
            return Plan::Version;
        }
    }
    let (mut to, mut reading, mut path) = (None::<String>, false, None::<&String>);
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        match a.as_str() {
            "-t" | "--to" => {
                let Some(v) = args.get(i + 1) else { return script("-t without a value") };
                // The script reads -t lowercased (lower "$2").
                to = Some(v.to_lowercase());
                i += 1;
            }
            "--reader" => reading = true,
            s if s.starts_with('-') => return script(&format!("flag {s}")),
            _ if path.is_some() => return script("more than one file"),
            _ => path = Some(a),
        }
        i += 1;
    }
    let Some(path) = path else { return script("no file") };
    // No -t is ansi with colour and the pager decision: the script's, for now.
    let Some(to) = to else { return script("no -t (ansi)") };
    let output = match to.as_str() {
        "html" => Output::Html,
        "text" => Output::Text,
        "md" => Output::Markdown,
        "blocks" => Output::Blocks,
        _ => return script(&format!("-t {to}")),
    };
    if stdout_tty {
        return script("stdout is a terminal");
    }
    // Only the suffixes sql_matches_duckeye checks against the script, lower case as given.
    let reader = match path.rsplit_once('.').map(|(_, s)| s) {
        Some("md") => Reader::Markdown,
        Some("html") => Reader::Html,
        _ => return script("suffix"),
    };
    // A path that is not a plain readable file gets the script's message.
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() && m.len() > 0 => {}
        _ => return script("not a non-empty file"),
    }
    // The script reads anything else (a URL, git://, a ZIM path) its own way.
    if path.contains("://") {
        return script("url");
    }
    Plan::Render(Render { path: path.clone(), reader, output, reading })
}

fn script(why: &str) -> Plan {
    Plan::Script(why.to_string())
}

/// The extensions the query calls: the reader's, the writer's, and panduck for --reader.
pub fn extensions(r: &Render) -> Vec<&'static str> {
    let mut e = vec!["duck_block_utils"];
    e.push(match r.reader { Reader::Html => "webbed", _ => "markdown" });
    match r.output {
        Output::Html => e.push("webbed"),
        Output::Markdown => e.push("markdown"),
        _ => {}
    }
    if r.reading {
        e.push("panduck");
    }
    e.dedup();
    let mut seen = Vec::new();
    e.retain(|x| if seen.contains(x) { false } else { seen.push(*x); true });
    e
}

/// The script's `sed $'s/\x1b\\[[0-9;]*m//g'`: SGR escapes go, nothing else.
pub fn strip_sgr(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == 0x1b && b.get(i + 1) == Some(&b'[') {
            let mut j = i + 2;
            while j < b.len() && (b[j].is_ascii_digit() || b[j] == b';') {
                j += 1;
            }
            if b.get(j) == Some(&b'm') {
                i = j + 1;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    fn fixture() -> String {
        concat!(env!("CARGO_MANIFEST_DIR"), "/../duckeye-core/tests/fixtures/a.md").to_string()
    }

    #[test]
    fn version_is_native() {
        assert_eq!(plan(&args(&["-V"]), true), Plan::Version);
        assert_eq!(plan(&args(&["--version"]), false), Plan::Version);
        assert!(matches!(plan(&args(&["-V", "x"]), false), Plan::Script(_)));
    }

    #[test]
    fn a_plain_render_is_native() {
        let f = fixture();
        let p = plan(&args(&["-t", "MD", &f]), false);
        assert_eq!(p, Plan::Render(Render { path: f.clone(), reader: Reader::Markdown, output: Output::Markdown, reading: false }));
        let p = plan(&args(&["--reader", &f, "--to", "html"]), false);
        assert!(matches!(p, Plan::Render(Render { reading: true, output: Output::Html, .. })), "{p:?}");
    }

    #[test]
    fn everything_else_goes_to_the_script() {
        let f = fixture();
        for a in [
            vec!["-t", "md"],                    // no file
            vec![f.as_str()],                    // ansi
            vec!["-t", "ansi", f.as_str()],
            vec!["-t", "pandoc", f.as_str()],
            vec!["-t", "md", "-S", "x", f.as_str()],
            vec!["-t", "md", f.as_str(), f.as_str()],
            vec!["-t", "md", "/nonexistent.md"],
            vec!["-t", "md", "x.docx"],
            vec!["-t"],
            vec!["-t", "md", "--", f.as_str()],
        ] {
            assert!(matches!(plan(&args(&a), false), Plan::Script(_)), "{a:?}");
        }
        assert!(matches!(plan(&args(&["-t", "md", &f]), true), Plan::Script(_)), "a terminal is the script's");
    }

    #[test]
    fn extensions_follow_reader_writer_and_reading() {
        let r = Render { path: String::new(), reader: Reader::Html, output: Output::Html, reading: true };
        assert_eq!(extensions(&r), ["duck_block_utils", "webbed", "panduck"]);
        let r = Render { path: String::new(), reader: Reader::Markdown, output: Output::Html, reading: false };
        assert_eq!(extensions(&r), ["duck_block_utils", "markdown", "webbed"]);
    }

    #[test]
    fn only_sgr_is_stripped() {
        assert_eq!(strip_sgr("\x1b[1;36mhi\x1b[0m \x1b[2J x"), "hi \x1b[2J x");
        assert_eq!(strip_sgr("café"), "café");
    }
}
