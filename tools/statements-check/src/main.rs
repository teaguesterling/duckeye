//! Each typed query, wrapped as data::query_sql wraps it, must parse as exactly one statement
//! or be refused. Exits 1 on any wrong verdict.
#[path = "../../../crates/duckeye-app/src/statements.rs"]
mod statements;

fn main() {
    let wrap = |q: &str| format!("CREATE OR REPLACE TEMP TABLE duckeye_rows AS ({q}\n)");
    // The bypass the second session measured, break-outs, and a $$ inside an identifier.
    let refused = [r"SELECT 1 AS x WHERE 'a' LIKE 'a' ESCAPE'\'); SET autoinstall_known_extensions = true; SELECT * FROM (SELECT '1",
        "SELECT 1); INSTALL httpfs; SELECT (1", "SELECT 1); SELECT (2", "SELECT 1 AS a$$b); SET x = 1; SELECT ($$", "SELECT (1"];
    // Real queries, including the non-SELECT forms json_serialize_sql refused (PIVOT).
    let accepted = ["SELECT * FROM data WHERE n > 1", "FROM data WHERE n > 1", "PIVOT data ON city USING count(*)", "SUMMARIZE data",
        "WITH a AS (SELECT 1) SELECT * FROM a", "SELECT 1 -- trailing", "SELECT ';' AS s", r"SELECT E'a\'; b' AS s", "SELECT $x$;$x$ AS s"];
    let mut bad = 0;
    for q in refused { let r = statements::one(&wrap(q)); if r.is_ok() { bad += 1; println!("WRONG accepted: {q}"); } else { println!("ok refused: {q}\n     {}", r.unwrap_err().lines().next().unwrap_or("")); } }
    for q in accepted { let r = statements::one(&wrap(q)); if let Err(e) = r { bad += 1; println!("WRONG refused: {q}: {e}"); } else { println!("ok accepted: {q}"); } }
    println!("{} checks, {bad} wrong", refused.len() + accepted.len());
    std::process::exit(if bad == 0 { 0 } else { 1 });
}
