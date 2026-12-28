#!/usr/bin/env bash
# duckeyefs tests T1 to T10 (spec docs/dev/duckeyefs-v0.1.0.md, section 12).
#
#   ./test.sh            run every test
#   ./test.sh --bless    write tests/golden.tsv from this build (T1), then run
#   ./test.sh T4 T9      run some tests
#
# Needs: a release build, /dev/fuse, and either root or fusermount. `serve` refuses root, so
# when the tests run as root they set DUCKEYEFS_TEST_ALLOW_ROOT=1 for the server (T9 checks
# the refusal itself without it). T6 needs a large EPUB: BIG_EPUB (default /tmp/r10/rust-book.epub,
# the Rust book, about 550 printed pages); without one, T6 is skipped.
set -u
export LC_ALL=C.UTF-8 # fixed sort order: T3 D11 compares `ls` names, and en_US puts "as" before "README.md"
cd "$(dirname "$0")"
HERE=$(pwd)
REPO=$(cd ../.. && pwd)
B=${DUCKEYEFS:-$HERE/target/release/duckeyefs}
BIG_EPUB=${BIG_EPUB:-/tmp/r10/rust-book.epub}
GOLDEN=$HERE/tests/golden.tsv
BLESS=0
WANT=()
for a in "$@"; do
  case $a in --bless) BLESS=1 ;; T*) WANT+=("$a") ;; *) echo "usage: $0 [--bless] [T1 ... T10]" >&2; exit 64 ;; esac
done
want() { [ ${#WANT[@]} -eq 0 ] && return 0; local w; for w in "${WANT[@]}"; do [ "$w" = "$1" ] && return 0; done; return 1; }

PASS=0 FAIL=0 SKIP=0
ok() { PASS=$((PASS + 1)); printf '  ok    %s\n' "$*"; }
bad() { FAIL=$((FAIL + 1)); printf '  FAIL  %s\n' "$*"; }
skip() { SKIP=$((SKIP + 1)); printf '  skip  %s\n' "$*"; }
check() { local what=$1; shift; if "$@" >/dev/null 2>&1; then ok "$what"; else bad "$what"; fi; }
# GNU grep, not a shell function that wraps it.
GREP=$(command -v grep); case $GREP in /*) ;; *) GREP=/usr/bin/grep ;; esac

T=$(mktemp -d /tmp/duckeyefs-test.XXXXXX)
MOUNTS=()
unmount() { if [ "$(id -u)" = 0 ]; then umount "$1"; else fusermount -u "$1" 2>/dev/null || fusermount3 -u "$1"; fi; }
cleanup() {
  for m in "${MOUNTS[@]}"; do unmount "$m" 2>/dev/null; done
  [ -n "${SERVER_PID:-}" ] && kill "$SERVER_PID" 2>/dev/null
  rm -rf "$T"
}
trap cleanup EXIT
export XDG_RUNTIME_DIR=$T/run XDG_STATE_HOME=$T/state
mkdir -p "$XDG_RUNTIME_DIR" "$XDG_STATE_HOME"
SERVER=$XDG_RUNTIME_DIR/duckeyefs
[ "$(id -u)" = 0 ] && ROOTOK=1 || ROOTOK=

# Fixtures: one of each kind in section 12, T1, copied from the repository.
F=$T/src
mkdir -p "$F/docs/sub" "$F/data" "$F/code"
FX=$REPO/crates/duckeye-core/tests/fixtures
cp "$FX/a.md" "$F/docs/guide.md"
cp "$FX/formats/guide.docx" "$F/docs/guide.docx"
cp "$FX/formats/guide.epub" "$F/docs/sub/guide.epub"
cp "$FX/outline.py" "$F/code/outline.py"
cp "$REPO/crates/duckeye-core/src/reader.rs" "$F/code/reader.rs"
cp "$HERE/tests/fixtures/server.go" "$F/code/server.go"
cp "$FX/gcc.log" "$F/code/gcc.log"
printf '2026-12-01T10:00:00Z INFO server: started\n2026-12-01T10:00:05Z ERROR server: lost the database\n' > "$F/code/app.log"
cp "$FX/q.csv" "$F/data/q.csv"
# D12: a .txt that holds log lines, pinned to -f log by a .duckeye-formats line.
cp "$F/code/app.log" "$F/code/notes.txt"
echo "notes.txt log" > "$F/code/.duckeye-formats"
cp "$FX/latin1.csv" "$F/data/latin1.csv"
cp "$FX/two-sheets.xlsx" "$F/data/two-sheets.xlsx"
cp "$HERE/bench/round11/data/events.parquet" "$F/data/events.parquet"
cp "$HERE/bench/round11/data/logs.jsonl" "$F/data/logs.jsonl"
cp "$HERE/bench/round11/data/config.yaml" "$F/data/config.yaml"
# D16 step 1: database files, two schemas, a view and a macro. SQLite through python3; the
# .duckdb one needs the duckdb CLI (the unit test a_duckdb_file_is_read_read_only covers it too).
python3 - "$F/data/shop.sqlite" <<'PYEOF'
import sqlite3, sys
c = sqlite3.connect(sys.argv[1])
c.executescript("CREATE TABLE items(id INTEGER, name TEXT); INSERT INTO items VALUES (1,'pen'),(2,'ink');"
                "CREATE VIEW cheap AS SELECT * FROM items WHERE id = 1;")
c.commit()
PYEOF
if command -v duckdb >/dev/null; then
  duckdb "$F/data/shop.duckdb" -c "CREATE TABLE items(id INTEGER, name VARCHAR); INSERT INTO items VALUES (1, 'pen'), (2, 'ink');
    CREATE SCHEMA sales; CREATE TABLE sales.orders(item INTEGER, qty INTEGER); INSERT INTO sales.orders VALUES (1, 3), (2, 5), (1, 1);
    CREATE VIEW sales.totals AS SELECT item, sum(qty) AS qty FROM sales.orders GROUP BY item ORDER BY item;
    CREATE MACRO sales.by_item(i) AS TABLE SELECT * FROM sales.orders WHERE item = i;" >/dev/null
  cp "$F/data/shop.duckdb" "$F/data/shop-copy.db"
  DBSUM=$(sha256sum < "$F/data/shop.duckdb")
fi
echo "# A real README" > "$F/README.md"
printf 'no model\n' > "$F/blob.xyz"
# A Git work tree with an ignored folder, for T9.
( cd "$F" && git init -q && mkdir -p target && cp "$FX/a.md" target/ignored.md && echo "target/" > .gitignore )

mount_fs() { # SRC MNT [options...]: mount in the foreground, in the background
  local src=$1 mnt=$2; shift 2
  mkdir -p "$mnt"
  "$B" --foreground "$@" "$src" "$mnt" 2>>"$T/mount.err" &
  for _ in $(seq 100); do mountpoint -q "$mnt" && { MOUNTS+=("$mnt"); return 0; }; sleep 0.05; done
  echo "mount of $src at $mnt did not come up" >&2; return 1
}
serve() {
  DUCKEYEFS_TEST_ALLOW_ROOT=$ROOTOK "$B" serve --foreground "$@" 2>>"$T/serve.err" &
  SERVER_PID=$!
  for _ in $(seq 100); do mountpoint -q "$SERVER" && return 0; sleep 0.05; done
  echo "server did not come up" >&2; return 1
}
stop_server() { unmount "$SERVER" 2>/dev/null; sleep 0.2; }

# Every listed view of every file companion in DIR/.@, and of each folder's own summary
# (DIR/.@/.@), for every folder, as "PATH<TAB>sha256", sorted. ROOT is a mount or a linked
# folder. Subfolders inside DIR/.@ are skipped: they are SUB/.@ again.
views() {
  local root=$1 d rel f
  (cd "$root" && find . -type d -not -path '*/.@*' -not -path './.git*' | sort) | while read -r d; do
    rel=${d#./}; [ "$rel" = . ] && rel=
    for f in $(cd "$root/$rel" && ls .@/ 2>/dev/null) .@; do
      [ "$f" != .@ ] && [ -d "$root/$rel/$f" ] && continue
      [ -d "$root/$rel/.@/$f" ] || continue
      (cd "$root/$rel/.@/$f" && find . -type f | sort | while read -r v; do
        printf '%s\t%s\n' "${rel:+$rel/}.@/$f/${v#./}" "$(sha256sum < "$v" | cut -c1-16)"
      done)
    done
  done
}

echo "duckeyefs tests: $B"
[ -x "$B" ] || { echo "no build at $B: cargo build --release" >&2; exit 1; }

M=$T/mnt
mount_fs "$F" "$M" --log "$T/m.log" || exit 1

# ---------------------------------------------------------------------------------------
if want T1; then
  echo "T1 golden views"
  for v in docs/.@/guide.md/README.md docs/.@/guide.md/outline.tsv docs/.@/guide.docx/outline.tsv \
           docs/sub/.@/guide.epub/outline.tsv code/.@/outline.py/outline.tsv code/.@/reader.rs/outline.tsv \
           code/.@/server.go/outline.tsv code/.@/gcc.log/log.tsv data/.@/q.csv/data/schema.tsv \
           data/.@/latin1.csv/data.tsv data/.@/two-sheets.xlsx/outline.tsv data/.@/events.parquet/data/schema.tsv \
           data/.@/logs.jsonl/data/schema.tsv data/.@/config.yaml/outline.tsv .@/.@/outline.tsv; do
    [ -f "$M/$v" ] || { echo "  (T1 $v: no such view)" >&2; continue; }
    sum=$(sha256sum < "$M/$v" | cut -c1-16)
    printf '%s\t%s\n' "$v" "$sum"
  done > "$T/golden.now"
  if [ $BLESS = 1 ]; then cp "$T/golden.now" "$GOLDEN"; echo "  wrote $GOLDEN"; fi
  if [ -f "$GOLDEN" ]; then
    while IFS=$'\t' read -r v sum; do
      now=$($GREP -F "$v	" "$T/golden.now" | cut -f2)
      [ "$now" = "$sum" ] && ok "T1 $v" || bad "T1 $v changed (was $sum, now ${now:-missing})"
    done < "$GOLDEN"
  else
    skip "T1: no tests/golden.tsv yet (./test.sh --bless)"
  fi
  check "T1 Latin-1 CSV reads as UTF-8 (München)" $GREP -q "München" "$M/data/.@/latin1.csv/data.tsv"
  check "T1 xlsx lists both sheets" test "$(ls "$M/data/.@/two-sheets.xlsx/data/sheet" | wc -l)" -ge 2
  # D16 step 1 (spec 4.11): read-only database files.
  if [ -f "$F/data/shop.duckdb" ]; then
    check "T1 D16 .duckdb overview" $GREP -q '2 schema(s), 2 table(s), 1 view(s), 1 macro(s)' "$M/data/.@/shop.duckdb/data/overview.md"
    check "T1 D16 .duckdb view rows" test "$(cat "$M/data/.@/shop.duckdb/data/sales/totals/data.tsv")" = "$(printf 'row\titem\tqty\n1\t1\t4\n2\t2\t5')"
    check "T1 D16 schema linked at the top" test "$(readlink "$M/data/.@/shop.duckdb/sales")" = data/sales
    check "T1 D16 a .db that sniffs as DuckDB" test -f "$M/data/.@/shop-copy.db/data/overview.md"
    check "T1 D16 reading leaves the file unchanged" test "$(sha256sum < "$F/data/shop.duckdb")" = "$DBSUM"
    check "T1 D16 the CLI overview matches overview.md" bash -c "diff -q <('${DUCKEYEFS_CLI:-$REPO/duckeye}' '$F/data/shop.duckdb') '$M/data/.@/shop.duckdb/data/overview.md'"
    check "T1 D16 CLI --table matches the mount's rows" bash -c "diff -q <('${DUCKEYEFS_CLI:-$REPO/duckeye}' '$F/data/shop.duckdb' --table sales.totals -t tsv) <(cut -f2- '$M/data/.@/shop.duckdb/data/sales/totals/data.tsv')"
  else
    skip "T1 D16 .duckdb: no duckdb CLI to make the fixture (the unit test covers it)"
  fi
  if [ -f "$M/data/.@/shop.sqlite/error.txt" ] && $GREP -q 'sqlite extension' "$M/data/.@/shop.sqlite/error.txt"; then
    skip "T1 D16 .sqlite: the sqlite extension is not installed here"
  else
    check "T1 D16 .sqlite table rows" test "$(cat "$M/data/.@/shop.sqlite/data/main/items/data.tsv")" = "$(printf 'row\tid\tname\n1\t1\tpen\n2\t2\tink')"
    check "T1 D16 .sqlite view" test -f "$M/data/.@/shop.sqlite/data/main/cheap/schema.tsv"
  fi
  if [ -f "$M/docs/.@/guide.md/doc/lines" ]; then
    check "T1 D14 doc/lines is cat -n of the file" bash -c "diff -q <(cat -n '$F/docs/guide.md') '$M/docs/.@/guide.md/doc/lines'"
    check "T1 D14 doc/lines matches the CLI's -n" bash -c "diff -q <('${DUCKEYEFS_CLI:-$REPO/duckeye}' -n '$F/docs/guide.md') '$M/docs/.@/guide.md/doc/lines'"
  else
    skip "T1 D14 doc/lines: the doc model did not load here (needs the markdown extension)"
  fi
  # D14 block numbers: a DOCX has no source lines, so doc/lines numbers its blocks (¶N), with
  # the same bytes as the CLI's -n -t md (the CLI ends with one more newline).
  if [ -f "$M/docs/.@/guide.docx/doc/lines" ]; then
    check "T1 D14 DOCX doc/lines has block 1" $GREP -q '^# ¶1 ' "$M/docs/.@/guide.docx/doc/lines"
    check "T1 D14 DOCX doc/lines matches the CLI's -n -t md" bash -c "test \"\$(cat '$M/docs/.@/guide.docx/doc/lines')\" = \"\$('${DUCKEYEFS_CLI:-$REPO/duckeye}' -n -t md '$F/docs/guide.docx')\""
    check "T1 D14 DOCX outline gives block numbers" bash -c "$GREP -q \$'\tMallard\t3\t6\t' '$M/docs/.@/guide.docx/outline.tsv'"
  else
    skip "T1 D14 DOCX block numbers: the doc model did not load here (needs panduck)"
  fi
  # as/doc/fmt/markdown/ reads a file of any name (the markdown reader wants a .md name).
  check "T1 as/doc/fmt/markdown on a .txt" test -s "$M/code/.@/notes.txt/as/doc/fmt/markdown/doc.md"
  # bin/duckdb loads the doc and ast extensions itself: no ~/.duckdbrc needed.
  if command -v duckdb >/dev/null && [ -d "$HOME/.duckdb" ]; then
    mkdir -p "$T/rchome"; ln -sfn "$HOME/.duckdb" "$T/rchome/.duckdb"
    check "T1 bin/duckdb on a DOCX with no ~/.duckdbrc" bash -c "HOME='$T/rchome' '$M/docs/.@/guide.docx/bin/duckdb' -c 'SELECT count(*) FROM blocks' | $GREP -q '[1-9]'"
    check "T1 bin/duckdb on code with no ~/.duckdbrc" bash -c "HOME='$T/rchome' '$M/code/.@/outline.py/bin/duckdb' -c 'SELECT count(*) FROM outline' | $GREP -q '[1-9]'"
  else
    skip "T1 bin/duckdb with no ~/.duckdbrc: no duckdb on PATH"
  fi
  check "T1 D14 data.tsv numbers its rows" bash -c "head -2 '$M/data/.@/latin1.csv/data.tsv' | cut -f1 | tr '\\n' , | $GREP -qx 'row,1,'"
fi

# ---------------------------------------------------------------------------------------
if want T2; then
  echo "T2 CLI parity"
  skip "T2: waits on duckeye PR #85 (-T --tsv) and the G3 merges; outline.tsv is not yet compared with the CLI"
fi

# ---------------------------------------------------------------------------------------
if want T3; then
  echo "T3 resolution"
  check "T3 exact key" test -s "$M/code/.@/server.go/ast/fn/conn.serve"
  check "T3 letters-and-digits key" test -s "$M/docs/.@/guide.md/doc/sec/$(sed -n 2p "$M/docs/.@/guide.md/outline.tsv" | cut -f9 | sed 's#.*/##')"
  check "T3 unknown key is ENOENT" bash -c "! cat '$M/code/.@/server.go/ast/fn/no_such_function_x' 2>/dev/null"
  check "T3 D11 a file with no model lists README.md and as/ only" test "$(ls "$M/.@/blob.xyz" | tr '\n' ' ')" = "README.md as "
  check "T3 D11 as/ lists the four models" test "$(ls "$M/.@/blob.xyz/as" | tr '\n' ' ')" = "ast data doc log "
  check "T3 D11 as/log reads a .txt as a log" $GREP -q 'lost the database' "$M/code/.@/notes.txt/as/log/log.tsv"
  check "T3 D11 as/log/level/L.md" $GREP -q '| ERROR |' "$M/code/.@/notes.txt/as/log/level/error.md"
  check "T3 D11 as/data/fmt/jsonl reads JSON Lines" test "$(head -1 "$M/data/.@/logs.jsonl/as/data/fmt/jsonl/data.tsv" | cut -f1)" = row
  check "T3 D11 a format that does not exist is ENOENT" bash -c "! test -e '$M/data/.@/q.csv/as/data/fmt/nope'"
  check "T3 D11 as/ is not the default view" test -f "$M/data/.@/q.csv/data.tsv"
  # D13: kind folders of the default model linked at the top (spec 4.8).
  check "T3 D13 sec links to doc/sec" test "$(readlink "$M/docs/.@/guide.md/sec")" = doc/sec
  check "T3 D13 fn links to ast/fn" test "$(readlink "$M/code/.@/server.go/fn")" = ast/fn
  check "T3 D13 level links to log/level" test "$(readlink "$M/code/.@/app.log/level")" = log/level
  check "T3 D13 a link reads the same bytes" cmp -s "$M/code/.@/server.go/fn/conn.serve" "$M/code/.@/server.go/ast/fn/conn.serve"
  check "T3 D13 links are listed" bash -c "ls '$M/docs/.@/guide.md' | $GREP -qx sec"
  check "T3 D13 grep -r does not follow the links" bash -c "! $GREP -rl 'conn) serve' '$M/code/.@/server.go' | $GREP -q '/server.go/fn/'"
  # D12 format pins (spec 4.7).
  check "T3 .@/DIR/ lists the folder's files" bash -c "ls '$M/.@/docs' | $GREP -qx guide.md"
  check "T3 .@/DIR/ lists subfolders" bash -c "ls '$M/.@/docs' | $GREP -qx sub"
  check "T3 .@/DIR/ is DIR/.@" test "$(stat -c %i "$M/.@/docs")" = "$(stat -c %i "$M/docs/.@/")"
  check "T3 .@/DIR/SUB/FILE/ is the file's companion" cmp -s "$M/.@/docs/sub/guide.epub/outline.tsv" "$M/docs/sub/.@/guide.epub/outline.tsv"
  check "T3 the folder summary is .@/DIR/.@/" bash -c "$GREP -q '^sub/guide.epub' '$M/.@/docs/.@/outline.tsv'"
  check "T3 DIR/.@/.@/ is the same summary" cmp -s "$M/docs/.@/.@/outline.tsv" "$M/.@/docs/.@/outline.tsv"
  check "T3 ls -a .@/DIR/ lists .@" bash -c "ls -a '$M/.@/docs' | $GREP -qx .@"
  check "T3 a dot name in .@/DIR/ is ENOENT" bash -c "! test -e '$M/.@/docs/.hidden'"
  check "T3 D12 a pinned .txt reads as a log" test -d "$M/code/.@/notes.txt/log/level"
  check "T3 D12 the pin replaces the .txt doc model" bash -c "! test -e '$M/code/.@/notes.txt/doc'"
  check "T3 D12 set-format is in .@/.duckeye/bin" test -x "$M/code/.@/.duckeye/bin/set-format"
  check "T3 D12 .duckeye/config lists the pin" $GREP -qx 'notes.txt log' "$M/code/.@/.duckeye/config"
  P=$T/pins; mkdir -p "$P"
  check "T3 D12 set refuses an unknown format (64)" bash -c "cd '$P' && '$B' set -f nosuch:x a.txt; test \$? = 64 && ! test -e .duckeye-formats"
  check "T3 D12 set writes one line a file" bash -c "cd '$P' && '$B' set -f log a.txt b.txt && test \"\$(cat .duckeye-formats)\" = \"\$(printf 'a.txt log\\nb.txt log')\""
  check "T3 D12 set replaces an older line" bash -c "cd '$P' && '$B' set -f data:json a.txt && $GREP -qx 'a.txt data:json' .duckeye-formats && test \$($GREP -c '^a.txt ' .duckeye-formats) = 1"
  check "T3 D12 --list prints the rules" bash -c "cd '$P' && '$B' set --list | $GREP -qx 'b.txt log'"
  check "T3 D12 --clear of every line deletes the file" bash -c "cd '$P' && '$B' set --clear a.txt b.txt && ! test -e .duckeye-formats"
fi

# ---------------------------------------------------------------------------------------
if want T4; then
  echo "T4 mount safety"
  : > "$T/m.log"
  n_dirs=$(find "$F" -type d | wc -l)
  n_links=$(find "$M" -name .@ -type l | wc -l)
  check "T4 find: one .@ link per folder ($n_links of $n_dirs)" test "$n_links" = "$n_dirs"
  check "T4 find lists no view" bash -c "! find '$M' | $GREP -q 'outline.tsv'"
  check "T4 find -type d does not enter .@" test "$(find "$M" -type d | wc -l)" = "$(find "$F" -type d | wc -l)"
  check "T4 grep -r skips .@" bash -c "! $GREP -rl 'file	kind	level' '$M' >/dev/null"
  check "T4 rg --hidden skips .@" bash -c "! rg --hidden --no-ignore -l 'file	kind	level' '$M' >/dev/null 2>&1"
  du -s "$M" >/dev/null 2>&1; tar cf "$T/x.tar" -C "$M" . 2>/dev/null
  check "T4 tar keeps .@ as links" bash -c "tar tvf '$T/x.tar' | $GREP -q '^l.* ./.@ -> .__duckeye/%2F'"
  check "T4 find, grep, rg, du and tar built no view" bash -c "! $GREP -q '^built' '$T/m.log'"
  check "T4 links are relative" bash -c "[ \"\$(readlink '$M/docs/sub/.@')\" = '../../.__duckeye/%2Fdocs%2Fsub' ]"
  check "T4 .__duckeye is not listed" bash -c "! ls -a '$M' | $GREP -qx .__duckeye"
  check "T4 the real README.md is the source's" $GREP -qx "# A real README" "$M/README.md"
  check "T4 writes give EROFS" bash -c "! touch '$M/docs/guide.md' 2>&1 | $GREP -q -v 'Read-only'"
  check "T4 a view is read-only" bash -c "! echo x > '$M/docs/.@/guide.md/README.md' 2>/dev/null"
  # A real .@ wins, and --hide, and --no-bin, on a second mount.
  F2=$T/src2; mkdir -p "$F2/a" "$F2/b"; cp "$FX/a.md" "$F2/a/x.md"; cp "$FX/a.md" "$F2/b/x.md"; echo real > "$F2/a/.@"
  M2=$T/mnt2; mount_fs "$F2" "$M2" --hide --no-bin || true
  check "T4 a real .@ wins" $GREP -qx real "$M2/a/.@"
  check "T4 --hide: the companion top lists nothing" test -z "$(ls -A "$M2/b/.@/x.md/")"
  check "T4 --hide: views still answer by name" test -s "$M2/b/.@/x.md/outline.tsv"
  check "T4 --no-bin: no bin/" bash -c "! test -e '$M2/b/.@/x.md/bin'"
  check "T4 a folder with a real .@ has no .@/DIR/" bash -c "! test -e '$M2/.@/a' && test -d '$M2/.@/b'"
  F3=$T/src3; mkdir -p "$F3/.__duckeye" "$F3/c"; cp "$FX/a.md" "$F3/c/x.md"
  M3=$T/mnt3; mount_fs "$F3" "$M3" || true
  check "T4 a real .__duckeye turns companions off" bash -c "! test -e '$M3/c/.@'"
fi

# ---------------------------------------------------------------------------------------
if want T5; then
  echo "T5 change"
  F5=$T/src5; mkdir -p "$F5"; printf '# One\n\ntext\n' > "$F5/n.md"
  M5=$T/mnt5; mount_fs "$F5" "$M5" || true
  cat "$M5/.@/n.md/outline.tsv" >/dev/null
  printf '# One\n\ntext\n\n# Two\n\nmore\n' > "$F5/n.md"
  sleep 1.1
  check "T5 a changed file's outline shows the change after 1.1 s" $GREP -q "Two" "$M5/.@/n.md/outline.tsv"
fi

# ---------------------------------------------------------------------------------------
if want T6; then
  echo "T6 concurrency"
  if [ -f "$BIG_EPUB" ]; then
    F6=$T/src6; mkdir -p "$F6"; cp "$BIG_EPUB" "$F6/big.epub"; cp "$FX/a.md" "$F6/small.md"
    M6=$T/mnt6; mount_fs "$F6" "$M6" || true
    cat "$M6/.@/small.md/outline.tsv" >/dev/null
    python3 - "$M6" <<'PY' > "$T/t6.out"
import sys, time, threading
m = sys.argv[1]
def warm():
    t = time.perf_counter(); open(f"{m}/.@/small.md/outline.tsv").read(); return (time.perf_counter() - t) * 1000
base = sorted(warm() for _ in range(20))[10]
done = []
def build():
    t = time.perf_counter(); open(f"{m}/.@/big.epub/outline.tsv").read(); done.append((time.perf_counter() - t) * 1000)
th = threading.Thread(target=build); th.start()
time.sleep(0.02)
during = []
while th.is_alive() and len(during) < 200:
    during.append(warm()); time.sleep(0.005)
th.join()
print(f"{base:.2f} {max(during) if during else 0:.2f} {len(during)} {done[0]:.0f}")
PY
    read -r base worst n build < "$T/t6.out"
    echo "    warm read alone ${base} ms; worst during the build ${worst} ms over $n reads; build ${build} ms"
    if [ "$n" -lt 3 ]; then skip "T6: the build took ${build} ms, too short to measure"
    else check "T6 a build delays a warm read by no more than 10 ms" python3 -c "import sys; sys.exit(0 if $worst - $base <= 10 else 1)"; fi
  else
    skip "T6: no BIG_EPUB at $BIG_EPUB"
  fi
fi

# ---------------------------------------------------------------------------------------
if want T7; then
  echo "T7 performance (measured; the spec's table is the bar)"
  F7=$T/src7; mkdir -p "$F7"; cp "$REPO/crates/duckeye-core/src/reader.rs" "$F7/r.rs"
  M7=$T/mnt7; mount_fs "$F7" "$M7" || true
  python3 - "$M7" "$F7" <<'PY'
import sys, time, statistics, subprocess
m, f = sys.argv[1], sys.argv[2]
def ms(fn):
    t = time.perf_counter(); fn(); return (time.perf_counter() - t) * 1000
cold = ms(lambda: open(f"{m}/.@/r.rs/outline.tsv").read())
warm = statistics.median(ms(lambda: open(f"{m}/.@/r.rs/outline.tsv").read()) for _ in range(50))
real = statistics.median(ms(lambda: open(f"{m}/r.rs", "rb").read()) for _ in range(50))
src = statistics.median(ms(lambda: open(f"{f}/r.rs", "rb").read()) for _ in range(50))
print(f"    cold outline of a {sum(1 for _ in open(f+'/r.rs'))}-line Rust file: {cold:.1f} ms; warm read: {warm:.3f} ms; real file through the mount: {real:.3f} ms, direct: {src:.3f} ms")
PY
  ok "T7 measured (see the line above)"
fi

# ---------------------------------------------------------------------------------------
if want T8; then
  echo "T8 verbs"
  s=$("$M/code/.@/server.go/bin/search" ListenAndServe 2>/dev/null | head -3)
  d=$(head -3 "$M/code/.@/server.go/dynamic/text:ListenAndServe/hits" 2>/dev/null)
  check "T8 bin/search equals dynamic/text:WORDS/hits" test -n "$s" -a "$s" = "$d"
  check "T8 the folder's bin/search searches every file" bash -c "'$M/.@/.@/bin/search' ListenAndServe | $GREP -q 'code/server.go'"
  check "T8 a bad term gives error.txt" test -s "$M/code/.@/server.go/dynamic/nosuchfield:x/error.txt"
fi

# ---------------------------------------------------------------------------------------
if want T9; then
  echo "T9 linked mode"
  check "T9 serve refuses root" bash -c "[ \"\$(id -u)\" != 0 ] || ! env -u DUCKEYEFS_TEST_ALLOW_ROOT '$B' serve --foreground 2>/dev/null"
  check "T9 serve needs XDG_RUNTIME_DIR" bash -c "! env -u XDG_RUNTIME_DIR '$B' status 2>/dev/null"
  views "$M" > "$T/views.mount"
  for m in "${MOUNTS[@]}"; do unmount "$m" 2>/dev/null; done; MOUNTS=()
  serve --log "$T/s.log" || exit 1
  out=$("$B" link "$F")
  echo "    $out" | head -2
  views "$F" > "$T/views.linked"
  $GREP -v '^target/' "$T/views.mount" > "$T/views.mount.linked"
  nm=$(wc -l < "$T/views.mount.linked"); nl=$(wc -l < "$T/views.linked")
  check "T9 same bytes as the mount for every view ($nl linked, $nm in the mount outside ignored target/)" cmp -s "$T/views.mount.linked" "$T/views.linked"
  cmp -s "$T/views.mount.linked" "$T/views.linked" || diff "$T/views.mount.linked" "$T/views.linked" | head -20
  check "T9 links are absolute, into the server" bash -c "[ \"\$(readlink '$F/docs/.@')\" = '$SERVER$F/docs/.@' ]"
  check "T9 an ignored folder gets no link" bash -c "! test -L '$F/target/.@'"
  check "T9 .git gets no link" bash -c "! test -L '$F/.git/.@'"
  check "T9 the exclude line is added" $GREP -qx '.@' "$F/.git/info/exclude"
  check "T9 git status shows no .@" bash -c "! git -C '$F' status --porcelain --ignored=no | $GREP -q '\.@'"
  again=$("$B" link "$F")
  check "T9 link again changes nothing" bash -c "echo '$again' | $GREP -q 'linked 0 folders'"
  check "T9 the exclude line is added once" test "$($GREP -cx '.@' "$F/.git/info/exclude")" = 1
  mkdir -p "$F/own"; echo mine > "$F/own/.@"
  "$B" link "$F" >/dev/null 2>&1
  check "T9 link never replaces a real .@" $GREP -qx mine "$F/own/.@"
  mkdir -p "$F/new"; "$B" link "$F" >/dev/null 2>&1
  check "T9 link adds new folders" test -L "$F/new/.@"
  check "T9 status lists the linked folder" bash -c "'$B' status | $GREP -q 'linked: $F'"
  check "T9 the server root lists only README.md" test "$(ls -A "$SERVER")" = README.md
  check "T9 a server folder lists only .@" test "$(ls -A "$SERVER$F/docs")" = .@
  check "T9 the server answers no real file" bash -c "! test -e '$SERVER$F/docs/guide.md'"
  check "T9 the server refuses its own mount point" bash -c "! test -e '$SERVER$SERVER'"
  check "T9 the server refuses /proc" bash -c "! test -e '$SERVER/proc/self'"
  check "T9 .@/.@/ is SRC's own companion" test -s "$F/.@/.@/outline.tsv"
  : > "$T/s.log"
  n_dirs=$(find "$F" -type d -not -path '*/.git*' -not -path '*/target*' -not -path '*/own' | wc -l)
  check "T9 find sees one .@ link per linked folder ($n_dirs)" test "$(find "$F" -name .@ -type l | wc -l)" = "$n_dirs"
  check "T9 grep -r skips .@" bash -c "! $GREP -rl 'file	kind	level' '$F' >/dev/null"
  check "T9 rg --hidden skips .@" bash -c "! rg --hidden --no-ignore -l 'file	kind	level' '$F' >/dev/null 2>&1"
  check "T9 find, grep -r and rg built no view" bash -c "! $GREP -q '^built' '$T/s.log'"
  check "T9 the real files stay writable" bash -c "echo '# edit' >> '$F/docs/guide.md'"
  stop_server
  check "T9 a stopped server gives ENOENT" bash -c "cat '$F/docs/.@/guide.md/outline.tsv' 2>&1 | $GREP -q 'No such file or directory'"
  check "T9 status says the server is not running" bash -c "'$B' status | $GREP -q 'not running'"
  "$B" unlink "$F" >/dev/null
  check "T9 unlink removes its links" test "$(find "$F" -name .@ -type l | wc -l)" = 0
  check "T9 unlink leaves a real .@" $GREP -qx mine "$F/own/.@"
  check "T9 unlink leaves the exclude line" $GREP -qx '.@' "$F/.git/info/exclude"
  # mount and unmount: what `duckeye --fs mount|unmount` and eyesup run.
  (cd "$F" && DUCKEYEFS_TEST_ALLOW_ROOT=$ROOTOK "$B" mount --log "$T/m.log") >/dev/null
  check "T9 mount starts the server" bash -c "'$B' status | $GREP -q 'server: running'"
  check "T9 mount links . by default" test -L "$F/docs/.@"
  check "T9 mount's links give views" test -s "$F/docs/.@/guide.md/outline.tsv"
  (cd "$F" && "$B" mount) >/dev/null
  check "T9 mount again uses the running server" bash -c "'$B' status | $GREP -q 'server: running'"
  (cd "$F" && "$B" unmount) >/dev/null
  check "T9 unmount removes its links" test "$(find "$F" -name .@ -type l | wc -l)" = 0
  check "T9 unmount leaves the server running" bash -c "'$B' status | $GREP -q 'server: running'"
  check "T9 mount refuses two folders" bash -c "! '$B' mount '$F' '$F' 2>/dev/null"
  stop_server
fi

# ---------------------------------------------------------------------------------------
if want T10; then
  echo "T10 folder layouts b and c (#161)"
  L=$T/lsrc; mkdir -p "$L/sub"
  cp "$FX/a.md" "$L/a.md"; cp "$FX/a.md" "$L/sub/x.md"
  # A source file named like layout b's own-folder entry, with a model by its pin.
  printf '2026-12-01T10:00:00Z INFO server: started\n2026-12-01T10:00:05Z ERROR server: lost the database\n' > "$L/folder"
  echo "folder log" > "$L/.duckeye-formats"
  # Layout b.
  MB=$T/mntb; mount_fs "$L" "$MB" --layout b || true
  check "T10 b: a file's views are in _views/FILE, with plain names" test -s "$MB/_views/a.md/outline.tsv" -a -d "$MB/_views/a.md/document/sections"
  check "T10 b: the old names still resolve" test -d "$MB/_views/a.md/doc/sec"
  check "T10 b: no folder has an as/ entry listed" bash -c "! ls -a '$MB/_views/a.md' | $GREP -qx as"
  check "T10 b: no .@ is listed" bash -c "! ls -a '$MB' | $GREP -qx '.@'"
  check "T10 b: a folder without a clash has its own views in _views/folder" $GREP -q 'x\.md' "$MB/sub/_views/folder/outline.tsv"
  check "T10 b #161: _views lists folder once" test "$(ls -a "$MB/_views" | $GREP -cx folder)" = 1
  check "T10 b #161: a real file named folder keeps its views in _views/folder" test -d "$MB/_views/folder/levels" -a -d "$MB/_views/folder/log"
  check "T10 b #161: the folder's own tables are at .@/.@ (fallback)" $GREP -q 'a\.md' "$MB/.@/.@/outline.tsv"
  check "T10 b: .@ is not listed, and answers by name" bash -c "! ls -a '$MB/_views' | $GREP -qx '.@' && test -d '$MB/.@/a.md'"
  # Layout c: the entry of FILE is FILE.views, the folder's is the hidden .views.
  MC=$T/mntc; mount_fs "$L" "$MC" --layout c || true
  check "T10 c: a file's views are in FILE.views, with plain names" test -s "$MC/a.md.views/outline.tsv" -a -d "$MC/a.md.views/document/sections"
  check "T10 c: the old names still resolve" test -d "$MC/a.md.views/doc/sec"
  check "T10 c: the folder's own views are in .views" test -s "$MC/sub/.views/outline.tsv"
  # A real file X.views hides the views of X.
  for m in "$MB" "$MC"; do unmount "$m" 2>/dev/null; done; MOUNTS=()
  echo real > "$L/a.md.views"
  MC2=$T/mntc2; mount_fs "$L" "$MC2" --layout c || true
  check "T10 c: a real a.md.views is the real file, not the views of a.md" test "$(cat "$MC2/a.md.views")" = real
  # Only a direct mount takes b or c.
  for x in "serve --layout b" "link --layout b $L" "mount --layout c $L" "link --layout c $L"; do
    check "T10 refuses: duckeyefs $x" bash -c "out=\$('$B' $x 2>&1); rc=\$?; [ \$rc != 0 ] && grep -q 'direct mount only' <<<\"\$out\""
  done
fi

echo "passed $PASS, failed $FAIL, skipped $SKIP"
[ "$FAIL" = 0 ]
