# duckeye's Rust core

One copy of duckeye's logic, with thin front ends over it (Teague, 2026-12-08: "one Rust
core"). The plan is in the doc "duckeye: one core, three front ends".

| Crate | What it is | Used by |
|---|---|---|
| `duckeye-core` | The decisions: which reader, the SQL for every view, shares, the view document. No DuckDB in it, so it tests on any host. | all |
| `duckeye-app` | The app commands without a UI toolkit: one engine connection, page fetches, `dispatch(state, cmd, args)`, the view styles and fonts. | cosmic-duckeye, duckeye-android |
| `duckeye-cli` | The command line, binary `duckeye-rs`. | the terminal |

Both apps depend on these crates by git revision of this repo. They came from
duckeye-android (`core/` at 4d25707, `app/` from PR #123 at 6a8388d), where their history is.

## Where logic goes

Lowest first. A DuckDB extension, when it can live there, because every front end gets it,
including a future web one. Then `duckeye-core`. A front end owns its screen, input and
output, never a feature.

## The script is still the reference

`duckeye` (bash) is what users run. The Rust CLI does a run itself only when it is sure to
print the same bytes; anything else goes to the script with the same arguments, so
`duckeye-rs` always behaves as `duckeye` does. `DUCKEYE_RS_TRACE=1` says which way each
run went, on stderr. `crates/duckeye-cli/src/plan.rs` lists what it does itself today.

A path moves into Rust only with these green (the `rust` workflow runs all three):

- `scripts/parity.sh ./duckeye target/release/duckeye-rs`: the same stdout and exit code,
  case by case, for the native md and html renders; stderr too for its other cases.
- `test.sh` through the script and through `duckeye-rs` gives the same output.
- `cargo test -p duckeye-core`: `sql_matches_duckeye` runs the core's SQL against this
  checkout's script, byte for byte.

When everything is covered, `duckeye-rs` becomes `duckeye` and the script retires.

## Building

The crates link libduckdb (DuckDB v2.0.0, the `duckdb` crate `=1.20000.1`) from
`DUCKDB_LIB_DIR`. The apps use their pinned engine with every extension linked in
(cosmic-duckeye's `scripts/env.sh`). The CLI also works on a stock libduckdb: it `LOAD`s the
extensions `duckeye --init` installed for that DuckDB version.

```sh
export DUCKDB_LIB_DIR=... DUCKDB_INCLUDE_DIR=... LD_LIBRARY_PATH=...
cargo test -p duckeye-core
cargo build --release -p duckeye-cli
scripts/parity.sh ./duckeye target/release/duckeye-rs
scripts/time-rs.sh
```

`sql_matches_duckeye` needs the `duckdb` CLI on PATH (or `DUCKEYE_TEST_DUCKDB`) with the
extensions installed. It checks against `./duckeye` unless `DUCKEYE_TEST_DUCKEYE` names
another script.
