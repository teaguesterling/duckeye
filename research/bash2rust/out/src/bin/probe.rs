// @generated: runs one generated function the way the bash function behaves.
use b2r::generated::*;
use std::io::Write;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut o = std::io::stdout();
    match a[1].as_str() {
        "q" => { let v = q(&a[2]); o.write_all(v.as_bytes()).unwrap(); }
        "emit" => { let v = match emit(&a[2], &a[3]) { Ok(v) => v, Err(d) => { o.flush().ok(); eprintln!("duckeye: {}", d.msg); std::process::exit(d.code) } }; o.write_all(v.as_bytes()).unwrap(); }
        "want_color" => { let v = match want_color(&a[2], &a[3], &a[4], a[5] == "1") { Ok(v) => v, Err(d) => { o.flush().ok(); eprintln!("duckeye: {}", d.msg); std::process::exit(d.code) } }; std::process::exit(if v { 0 } else { 1 }); }
        "want_box" => { let v = want_box(&a[2], &a[3], a[4] == "1"); std::process::exit(if v { 0 } else { 1 }); }
        "data_mode_for" => { let v = match data_mode_for(&a[2]) { Ok(v) => v, Err(d) => { o.flush().ok(); eprintln!("duckeye: {}", d.msg); std::process::exit(d.code) } }; o.write_all(v.as_bytes()).unwrap(); }
        "strip_ref" => { let v = strip_ref(&a[2]); o.write_all(v.as_bytes()).unwrap(); }
        "blk_reader" => { let v = blk_reader(&a[2], &a[3], &a[4]); o.write_all(v.as_bytes()).unwrap(); }
        "code_lang_hint" => { let v = code_lang_hint(&a[2], &a[3]); o.write_all(v.as_bytes()).unwrap(); }
        f => panic!("no function {f}"),
    }
}
