#!/usr/bin/env bash
# time-rs.sh -- a record, not a gate: wall time of the script and of the Rust CLI on the
# same native-path runs. Needs a release build: cargo build --release -p duckeye-cli.
set -u
cd "$(dirname "$0")/.." || exit 1
rs=${DUCKEYE_RS:-target/release/duckeye-rs}
n=${N:-20}
fx=crates/duckeye-core/tests/fixtures
run() { local s e; s=$(date +%s%N); for ((i = 0; i < n; i++)); do "$@" >/dev/null 2>&1; done; e=$(date +%s%N)
        echo $(( (e - s) / n / 1000000 )); }
printf '%-40s %10s %10s\n' "run ($n each, ms per run)" script rust
for args in "-t md $fx/a.md" "-t html $fx/a.md" "-t text $fx/a.html" "-t blocks $fx/a.html" "--reader -t html $fx/chrome.html"; do
  # shellcheck disable=SC2086
  printf '%-40s %10s %10s\n' "$args" "$(run ./duckeye $args)" "$(run "$rs" $args)"
done
