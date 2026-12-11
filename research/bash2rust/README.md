# bash2rust (research, not for merge)

Inverts duckeye's usual direction: the bash script is the source of truth, and
annotated pure functions are converted to Rust.

Annotation, on the line directly above a function:

    #@rs NAME(PARAMS) -> KIND

- PARAMS: `$1` or `$1:name` (positional), `%var` (a global the function reads,
  passed in as a parameter), `@tty1` (the answer to `[[ -t 1 ]]`).
- KIND: `str` (stdout becomes a String), `bool` (exit status). A `!` suffix
  means the function may call `die MSG CODE`, so it returns `Result<_, Die>`.
- `#@rs const` above `NAME='...'` makes a Rust const.

Needs Python 3 with `tree-sitter` and `tree-sitter-bash` (the grammar
sitting_duck uses). Run from this folder:

    python3 bash2rust.py emit ../../duckeye out     # writes out/src/generated.rs
    (cd out && cargo build --release)
    python3 parity.py ../../duckeye                  # bash vs Rust on generated inputs
    python3 bash2rust.py check ../../duckeye         # census of what fits and why not

Result on main 02327ca: 8 of 11 annotated functions generate; 5,620 parity
cases, 0 differ. See the write-up in the research Claude Doc.
