//! duckeye's command line over the shared core (duckeye-core).
//!
//! One process: it reads the file with the engine linked in, and keeps no second copy of the
//! SQL. An invocation it does not cover yet goes to the duckeye script, unchanged (`plan`
//! says which). So every run gives the script's output, and each path moved here is checked
//! with `scripts/parity.sh ./duckeye target/release/duckeye-rs`.
//!
//! Rule: a native path prints only a result it is sure of. A failure, an empty result or
//! anything unexpected hands the whole run to the script, which owns every message and exit
//! code.
mod plan;
mod script;

use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let trace = std::env::var_os("DUCKEYE_RS_TRACE").is_some();
    let stdout_tty = is_tty(1);
    // An alias run is the script's: der and dep change what a plain invocation means.
    let name = script::invoked();
    if name == "der" || name == "dep" {
        if trace { eprintln!("duckeye-rs: to the script (alias {name:?})"); }
        script::exec(&args);
    }
    match plan::plan(&args, stdout_tty) {
        plan::Plan::Version => {
            println!("duckeye {}", env!("DUCKEYE_VERSION"));
        }
        plan::Plan::Render(r) => match render(&r) {
            Ok(out) => {
                if trace { eprintln!("duckeye-rs: native {:?}", r); }
                let mut so = std::io::stdout().lock();
                // The script strips SGR escapes when colour is off (stdout not a tty, no -p).
                let _ = so.write_all(plan::strip_sgr(&out).as_bytes());
                let _ = so.write_all(b"\n");
                let _ = so.flush();
            }
            Err(why) => {
                if trace { eprintln!("duckeye-rs: to the script ({why})"); }
                script::exec(&args);
            }
        },
        plan::Plan::Script(why) => {
            if trace { eprintln!("duckeye-rs: to the script ({why})"); }
            script::exec(&args);
        }
    }
}

/// The document in one connection: load the extensions the query needs, then run the core's
/// SQL with the path as its one parameter.
fn render(r: &plan::Render) -> Result<String, String> {
    let sql = duckeye_core::reader::render_sql(r.reader, r.output, r.reading).ok_or("no render SQL")?;
    let conn = duckdb::Connection::open_in_memory().map_err(|e| e.to_string())?;
    let mut load = String::new();
    for e in plan::extensions(r) {
        load += &format!("LOAD {e}; ");
    }
    conn.execute_batch(&load).map_err(|e| format!("load: {e}"))?;
    let out: Option<String> = conn.query_row(&sql, [&r.path], |row| row.get(0)).map_err(|e| e.to_string())?;
    match out {
        // duckdb prints a blank line for a NULL row; the script then reports "nothing". Its job.
        Some(s) if s.chars().any(|c| !c.is_whitespace()) => Ok(s),
        _ => Err("empty result".into()),
    }
}

fn is_tty(fd: i32) -> bool {
    extern "C" { fn isatty(fd: i32) -> i32; }
    unsafe { isatty(fd) == 1 }
}
