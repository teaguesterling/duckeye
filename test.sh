#!/usr/bin/env bash
# duckeye test suite. Generates its own fixtures; needs duckdb, and pandoc for the
# pandoc-routed formats. ZIM cases use fixtures/test.zim unless DUCKEYE_TEST_ZIM names another.
#
#   ./test.sh                                  # everything available
#   DUCKEYE_TEST_ZIM=~/wiki.zim ./test.sh      # against a different archive
set -uo pipefail

cd "$(dirname "$0")" || exit 1
DUCKEYE=${DUCKEYE:-./duckeye}
# SCRIPT is duckeye's bash source, for the cases that read, copy or run it with bash. A
# DUCKEYE that is not a script (duckeye-rs) hands these runs to ./duckeye.
SCRIPT=${DUCKEYE%% *}
[[ $(head -c2 "$SCRIPT" 2>/dev/null) == '#!' ]] || SCRIPT=./duckeye
export DUCKEYE_THEME=dark
export COLUMNS=120
TMP=$(mktemp -d) || exit 1
trap 'rm -rf "$TMP"' EXIT

pass=0 fail=0 skip=0 known=0 fixed=0
# Known-broken guards are grouped by WHAT UNBLOCKS THEM, not just counted. A single
# total misleads: it reads as one body of outstanding work when the causes are
# independent and land at different times. $cause is set before each guard group.
known_causes=()
known_counts=()
record_known() {
  local c=$1 i found=
  for i in "${!known_causes[@]}"; do
    if [[ "${known_causes[i]}" == "$c" ]]; then
      known_counts[i]=$(( known_counts[i] + 1 ))
      found=1
      break
    fi
  done
  if [[ -z $found ]]; then
    known_causes+=("$c")
    known_counts+=(1)
  fi
}
cause=unattributed
strip() { sed $'s/\x1b\\[[0-9;]*m//g'; }

canonical_path() {
  if command -v realpath >/dev/null 2>&1; then
    realpath "$1" 2>/dev/null
  elif readlink -f "$1" >/dev/null 2>&1; then
    readlink -f "$1" 2>/dev/null
  else
    local target="$1"
    while [[ -L "$target" ]]; do
      local link; link=$(readlink "$target" 2>/dev/null) || break
      if [[ "$link" = /* ]]; then
        target="$link"
      else
        target="$(dirname "$target")/$link"
      fi
    done
    (cd "$(dirname "$target")" 2>/dev/null && printf '%s/%s\n' "$(pwd -P)" "$(basename "$target")")
  fi
}

# bash runs command_not_found_handle in a SUBSHELL, so a counter incremented here is
# discarded -- measured. The marker file is what survives, and the summary turns it
# into a non-zero exit. Without this a misspelled or missing helper is a silent no-op:
# bash reports it on stderr and the suite counts neither pass nor fail, so the
# assertion simply vanishes. Measured: 13 no_leak calls and 2 no calls disappeared
# this way while the suite still printed "0 failed".
SUITE_BUG=$TMP/.suite_bug
command_not_found_handle() {
  printf '  FAIL undefined helper or command: %s\n' "$1"
  : >"$SUITE_BUG"
  return 127
}

# ok NAME CMD...        — must exit 0
# no NAME CMD...        — must exit non-zero
# has NAME PATTERN CMD... — must exit 0 and its output must match PATTERN
# Extensions the community registry does not build for the DuckDB running this suite.
# PROBED, never hard-coded: the set is whatever fails to LOAD right now, so when the
# registry publishes, every assertion below comes back on its own with no edit here.
# On DuckDB 1.5.6 that is sitting_duck (-Q and all code ASTs) and toml.
unavailable=
for _e in sitting_duck toml; do
  duckdb -c "LOAD $_e;" >/dev/null 2>&1 || unavailable="$unavailable $_e"
done
# The sitting_duck that LOADs here. The registry builds a different one for each DuckDB
# (2026-11-26: v1.18.4 for DuckDB v2.0.0, v1.19.0 for v2.0.1), so an assertion about a
# sitting_duck change asserts the behaviour of the version that runs: the new output
# from that version on, and the old refusal before it. Both halves stay hard checks.
sd_ver=$(duckdb -noheader -list -c "LOAD sitting_duck; SELECT extension_version FROM duckdb_extensions() WHERE extension_name = 'sitting_duck'" 2>/dev/null)
sd_ver=${sd_ver#v}
# sd_at_least X.Y.Z -- the loaded sitting_duck is X.Y.Z or newer. False when it is not loadable.
sd_at_least() { [[ -n $sd_ver && $(printf '%s\n%s\n' "$1" "$sd_ver" | sort -V | head -n 1) == "$1" ]]; }
printf 'note: sitting_duck %s\n' "${sd_ver:-unavailable}"
if [[ -n $unavailable ]]; then
  printf 'note: unavailable on %s:%s\n' "$(duckdb -version | awk '{print $1}')" "$unavailable"
  printf '      assertions that fail ONLY for that reason are skipped, not passed\n'
fi

# pdf and textplot have no loadable build on every DuckDB. A case that needs one is
# skipped ONLY when this LOAD fails -- never because the case failed, so a real pdf bug
# cannot hide as a skip. textplot is loaded the way duckeye loads it.
ddb_ver=$(duckdb -version | awk '{print $1}')
absent=
duckdb -c 'LOAD pdf;' >/dev/null 2>&1 || absent="$absent pdf"
duckdb -c 'LOAD textplot FROM query_farm;' >/dev/null 2>&1 || absent="$absent textplot"
duckdb -c 'LOAD dmb;' >/dev/null 2>&1 || absent="$absent dmb"
if [[ -n $absent ]]; then printf 'note: LOAD fails on %s:%s\n' "$ddb_ver" "$absent"; fi
lacks() { [[ " $absent " == *" $1 "* ]]; }

# missing_ext OUTPUT -> prints the unavailable extension the output blames, else fails.
# Matched on DuckDB's own IO Error text, so a real failure that merely mentions the
# extension still counts as a failure. An assertion that cannot run is a SKIP: counting
# it as a pass is the vacuous-green trap, and counting it as a failure blames duckeye
# for an artifact that does not exist.
missing_ext() {
  local e
  for e in $unavailable; do
    case $1 in *"$e.duckdb_extension\" not found"*|*"Extension \"$e\" not found"*) printf '%s' "$e"; return 0 ;; esac
  done
  return 1
}
# Run CMD capturing stdout and stderr separately: classification needs stderr, while
# has/no_leak must keep asserting on stdout alone.
_run() { _out=$("$@" 2>"$TMP/.stderr" </dev/null); _rc=$?; _err=$(cat "$TMP/.stderr"); }

ok() { local n=$1 m; shift
  _run "$@"
  if (( _rc == 0 )); then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  elif m=$(missing_ext "$_err$_out"); then skipping "$n" "$m unavailable"
  else fail=$((fail+1)); printf '  FAIL %s\n' "$n"; fi; }
# `no` asserts a NON-ZERO exit, so a missing extension would make it pass for the wrong
# reason -- the exact vacuous green this helper exists to catch elsewhere.
no() { local n=$1 m; shift
  _run "$@"
  if (( _rc == 0 )); then fail=$((fail+1)); printf '  FAIL %s (expected nonzero)\n' "$n"
  elif m=$(missing_ext "$_err$_out"); then skipping "$n" "$m unavailable (exit status would be vacuous)"
  else pass=$((pass+1)); printf '  ok   %s\n' "$n"; fi; }
# dies_with NAME PATTERN ARGS... -- nonzero exit AND PATTERN in stderr.
#
# `no` alone cannot tell duckeye's own refusal from a bash crash: both exit nonzero. That is
# how the --find unbound-variable bug survived a test that covered its exact path -- the
# intended "could not connect to LLM daemon" die() was replaced by `compiled: unbound
# variable` and the assertion never noticed. Where the MESSAGE is the product, assert it.
dies_with() { local n=$1 pat=$2 m; shift 2
  _run "$@"
  if (( _rc == 0 )); then fail=$((fail+1)); printf '  FAIL %s (expected nonzero)\n' "$n"
  elif [[ $_err == *"unbound variable"* || $_err == *"syntax error"* ]]; then
    fail=$((fail+1)); printf '  FAIL %s (crashed instead of refusing: %s)\n' "$n" "${_err##*$'\n'}"
  elif [[ $_err == *"$pat"* ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  elif m=$(missing_ext "$_err$_out"); then skipping "$n" "$m unavailable"
  else fail=$((fail+1)); printf '  FAIL %s (stderr has no match for %q)\n' "$n" "$pat"; fi; }
# refuses64 NAME PATTERN ARGS... -- exit status EXACTLY 64 (usage) and PATTERN in stderr.
# dies_with accepts any nonzero status, so a refusal that regressed to exit 1 would pass.
refuses64() { local n=$1 pat=$2; shift 2
  _run "$@"
  if (( _rc == 64 )) && [[ $_err == *"$pat"* ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s, stderr %q)\n' "$n" "$_rc" "${_err:0:160}"; fi; }
# exits1 NAME ARGS... -- exit status EXACTLY 1 (no match), not a crash and not 0.
refuses1() { local n=$1; shift
  _run "$@"
  if (( _rc == 1 )); then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s, stderr %q)\n' "$n" "$_rc" "${_err:0:160}"; fi; }
has() { local n=$1 pat=$2 m; shift 2
  _run "$@"
  local out; out=$(printf '%s' "$_out" | strip)
  if [[ $out == *"$pat"* ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  elif m=$(missing_ext "$_err$_out"); then skipping "$n" "$m unavailable"
  else fail=$((fail+1)); printf '  FAIL %s (no match for %q)\n' "$n" "$pat"; fi; }
skipping() { skip=$((skip+1)); printf '  skip %s (%s)\n' "$1" "$2"; }
# gated EXT HELPER NAME ARGS... -- run HELPER only while EXT is available, else skip.
#
# For the assertions missing_ext CANNOT classify, because the assertion's own shape
# destroys the evidence. Two cases, both measured on DuckDB 1.5.6:
#   - a nested redirect: `bash -c "duckeye ... 2>/dev/null | python3 ..."` throws away
#     the very stderr carrying DuckDB's "Extension not found".
#   - duckeye's own message replacing it: with -Q yielding nothing, `-R` reports
#     "no candidates available to rank" and never mentions the extension.
# The second case is the dangerous one. `no_leak 'rank threshold drops low scores'`
# asserts an ABSENCE, and empty output satisfies it, so it scored green while the
# feature under test never ran. Gating is explicit here rather than widening
# missing_ext, because a looser match would start swallowing real failures -- the
# matcher's ability to still say FAIL is the property worth protecting.
gated() { local e=$1 h=$2 n=$3; shift 3
  if [[ " $unavailable " == *" $e "* ]]; then
    skipping "$n" "$e unavailable (the assertion's own construction hides the error)"
  else "$h" "$n" "$@"; fi; }

# needs EXT HELPER NAME ARGS... -- run HELPER only while EXT loads, else skip by name.
needs() { local e=$1; shift
  if lacks "$e"; then skipping "$2" "$e: LOAD fails on $ddb_ver"; else "$@"; fi; }
# says_only NAME CODE LINE CMD... -- exit status EXACTLY CODE, stderr EXACTLY the one
# LINE, and nothing on stdout.
says_only() { local n=$1 code=$2 line=$3; shift 3
  _run "$@"
  if (( _rc == code )) && [[ $_err == "$line" && -z $_out ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s, stderr %q)\n' "$n" "$_rc" "${_err:0:200}"; fi; }

# no_leak NAME PATTERN CMD... — output must NOT contain PATTERN. The negative half
# of an assertion pair: "the prose is present" and "the raw AST is absent" are
# different claims, and output can satisfy the first while failing the second.
# An ABSENT pattern proves nothing if the command never ran, so a missing extension
# skips here too rather than scoring a pass.
no_leak() { local n=$1 pat=$2 m; shift 2
  _run "$@"
  local out; out=$(printf '%s' "$_out" | strip)
  if [[ $out == *"$pat"* ]]; then fail=$((fail+1)); printf '  FAIL %s (leaked %q)\n' "$n" "$pat"
  elif m=$(missing_ext "$_err$_out"); then skipping "$n" "$m unavailable (absence would be vacuous)"
  else pass=$((pass+1)); printf '  ok   %s\n' "$n"; fi; }

# Guards for defects that live UPSTREAM, in duck_block_utils' renderer and
# extractor, not in duckeye. duckeye composes function calls and delegates every
# rendering decision, so it cannot fix these -- but it can notice when they move.
#
# They assert the CORRECT behaviour and are expected to fail today. A failure is
# reported as 'known' and does NOT fail the suite: going red because someone else
# has not fixed their bug yet is noise. When upstream does fix one it flips to
# 'FIXED', which is loud, actionable, and still exits 0.
#
# broken NAME WANT CMD...   — WANT is what correct output contains; absent today.
# emits  NAME JUNK CMD...   — JUNK is what broken output leaks; should vanish.
broken() { local n=$1 pat=$2; shift 2
  local out; out=$("$@" 2>/dev/null </dev/null | strip)
  if [[ $out == *"$pat"* ]]; then fixed=$((fixed+1))
    printf '  FIXED %s — upstream now emits "%s"; drop this guard\n' "$n" "$pat"
  else known=$((known+1)); record_known "$cause"
    printf '  known %s\n' "$n"; fi; }
emits() { local n=$1 pat=$2; shift 2
  local out; out=$("$@" 2>/dev/null </dev/null | strip)
  if [[ $out == *"$pat"* ]]; then known=$((known+1)); record_known "$cause"
    printf '  known %s\n' "$n"
  else fixed=$((fixed+1))
    printf '  FIXED %s — "%s" no longer leaks; drop this guard\n' "$n" "$pat"; fi; }

command -v duckdb >/dev/null || { echo 'duckdb not on PATH'; exit 1; }

# ---------------------------------------------------------------- fixtures
cat >"$TMP/doc.md" <<'EOF'
# Title

Preamble mentioning kumquat before any section.

## Alpha

alpha body

### Alpha Child

child body with widget

## Beta

beta body, **bold phrase** here

```sh
code_block_token
```
EOF

cat >"$TMP/flat.md" <<'EOF'
just a paragraph, no headings at all
EOF

# The README's "what doesn't work yet" table for -Q. Those are measured limits, and a
# limit that quietly lifts makes the README wrong, so each row is asserted.
mkdir -p "$TMP/nopandoc"   # an empty bin dir, to run duckeye with no pandoc on PATH
cat >"$TMP/sel.md" <<'EOF'
# Guide

Prose with a [link](https://example.com) inside.

```sh
fenced_code_here
```

> A quoted warning.
EOF

# A TIGHT list, to watch the markdown reader's tight/loose fidelity.
printf -- '- a\n- b\n' >"$TMP/tight.md"
printf -- '- a\n\n- b\n' >"$TMP/loose.md"

# A notebook whose markdown cell holds two headings, and the .rst shapes that keep
# .rst on pandoc(1). See the guards below.
cat >"$TMP/nb.ipynb" <<'EOF'
{"cells":[{"cell_type":"markdown","metadata":{},"source":["# Top\n","\n","## Sub\n"]}],"metadata":{},"nbformat":4,"nbformat_minor":5}
EOF
cat >"$TMP/footnote.rst" <<'EOF'
Title
=====

Text with a note [1]_ and more.

.. [1] The one line footnote body.

Closing paragraph.
EOF

# Frontmatter, for the metadata-leak guard below.
printf -- '---\ntitle: Secret Title\nauthor: Jane\n---\n\n# Real Heading\n\nbody\n' >"$TMP/fm.md"

# A list, for the -Q ancestor-chain cases. A list_item is not well-formed outside
# its list, so selecting one has to bring the list along.
cat >"$TMP/list.md" <<'EOF'
# Listing

- alpha item
- beta item
EOF

# Two adjacent prose blocks inside ONE section, for the cross-block search case.
cat >"$TMP/span.md" <<'EOF'
# Doc

## Sec

first para ends here

second para starts
EOF

printf '<html><body><h1>Head</h1><p>html body text</p><h2>Sub</h2><p>sub text</p></body></html>\n' >"$TMP/doc.html"

# A nested list, for the webbed reader's list-shape defect. Flat lists are fine;
# nesting is what breaks.
printf '<html><body><h1>H</h1><ul><li>L1<ul><li>L2<ul><li>L3</li></ul></li></ul></li></ul></body></html>\n' >"$TMP/nest.html"
printf '<html><body><h1>H</h1><ul><li>alpha</li><li>beta</li></ul></body></html>\n' >"$TMP/flat.html"
# Two sections carrying ids, for the -Q '#id' cases. markdown gives every heading a
# slug id, so doc.md covers the "block has BOTH a text and an id" case; HTML gives
# an id only where the author wrote one, which is the case #23 was reported from.
printf '<html><body><h2>Alpha</h2><section id="week"><p>week body</p></section><section id="other"><p>other body</p></section></body></html>\n' >"$TMP/ids.html"

duckdb -dark-mode -noheader -c "COPY (SELECT i::INTEGER AS id, 'name_'||i AS name, repeat('long_description_', i) AS descr, i*1.5 AS score,
                      ('2026-01-01'::DATE + i::INTEGER) AS created_date,
                      '2026-01-01 10:00:00'::TIMESTAMP + INTERVAL (i * 2) HOUR AS updated_at,
                      [i, i+1] AS tags,
                      map(['k1'], [i]) AS attrs,
                      repeat('b', i)::BLOB AS payload
               FROM range(1,8) t(i))
           TO '$TMP/d.parquet';
           COPY (SELECT i AS id, 'name_'||i AS name FROM range(1,5) t(i)) TO '$TMP/d.csv';
           COPY (SELECT i AS id, 'item_'||i AS item FROM range(1,5) t(i)) TO '$TMP/data.json';"

python3 -c "
pdf = b'''%PDF-1.4
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj
2 0 obj<</Type/Pages/Kids[3 0 R 6 0 R]/Count 2>>endobj
3 0 obj<</Type/Page/MediaBox[0 0 612 792]/Parent 2 0 R/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>endobj
4 0 obj<</Length 55>>stream
BT /F1 18 Tf 72 720 Td (First PDF Page alpha body) Tj ET
endstream
endobj
5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj
6 0 obj<</Type/Page/MediaBox[0 0 612 792]/Parent 2 0 R/Contents 7 0 R/Resources<</Font<</F1 5 0 R>>>>>>endobj
7 0 obj<</Length 54>>stream
BT /F1 18 Tf 72 720 Td (Second PDF Page beta body) Tj ET
endstream
endobj
xref
0 8
0000000000 65535 f 
0000000009 00000 n 
0000000058 00000 n 
0000000120 00000 n 
0000000271 00000 n 
0000000377 00000 n 
0000000455 00000 n 
0000000606 00000 n 
trailer<</Size 8/Root 1 0 R>>
startxref
711
%%EOF'''
with open('$TMP/doc.pdf', 'wb') as f:
    f.write(pdf)
"

# A MANY-page PDF. The 2-page fixture above nearly always passed while multi-page
# rendering was aborting 3 runs in 5: each page is parsed separately, so the
# concurrency that races cmark scales with page count. Page count IS the variable
# under test, and no small fixture stands in for it.
python3 - "$TMP/many.pdf" <<'MANYPDF'
import sys
N = 40
kids, body = [], []
oid = 3
for i in range(1, N + 1):
    pid, cid = oid, oid + 1; oid += 2
    kids.append(f"{pid} 0 R")
    stream = f"BT /F1 14 Tf 72 720 Td (Page {i} body text kumquat{i}) Tj ET"
    body.append(f"{pid} 0 obj<</Type/Page/MediaBox[0 0 612 792]/Parent 2 0 R"
                f"/Contents {cid} 0 R/Resources<</Font<</F1 {2*N+3} 0 R>>>>>>endobj")
    body.append(f"{cid} 0 obj<</Length {len(stream)}>>stream\n{stream}\nendstream\nendobj")
objs = ["1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj",
        f"2 0 obj<</Type/Pages/Kids[{' '.join(kids)}]/Count {N}>>endobj", *body,
        f"{2*N+3} 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj"]
open(sys.argv[1], "w").write("%PDF-1.4\n" + "\n".join(objs) +
                             f"\ntrailer<</Size {2*N+4}/Root 1 0 R>>\n%%EOF")
MANYPDF
 2>/dev/null

echo 'documents'
ok  'md renders'                 $DUCKEYE "$TMP/doc.md"
has 'md content'      'alpha body' $DUCKEYE "$TMP/doc.md"
has 'md toc nests'    '  Alpha'   $DUCKEYE -T "$TMP/doc.md"
has 'md toc depth'    '    Alpha Child' $DUCKEYE -T "$TMP/doc.md"
has 'html renders'    'html body text' $DUCKEYE "$TMP/doc.html"
ok  'html toc'                   $DUCKEYE -T "$TMP/doc.html"

echo 'reader mode (--reader)'
# Page chrome a browser's reading mode removes: header, nav, aside, footer, and
# everything outside <main> (else outside the <article>s). A header inside an article
# is the article's own title block, so it stays. Presentation <meta> stays out.
cat >"$TMP/chrome.html" <<'HTML'
<html><head><title>Chrome Test</title><meta name="viewport" content="width=device-width"><meta name="author" content="A. Writer"></head><body>
<header><nav><a href="/">Home</a> <a href="/signin">Sign in here</a></nav><h2>Site banner</h2></header>
<main><article><header><p>By the byline</p></header><h1>Article title</h1><p>Article body text.</p><h2>Second part</h2><p>More body.</p></article></main>
<aside><h2>Related rail</h2></aside>
<footer><p>Copyright notice</p></footer>
</body></html>
HTML
has     'reader keeps the article'        'Article body text.' $DUCKEYE --reader "$TMP/chrome.html"
has     'reader keeps an article header'  'By the byline'      $DUCKEYE --reader "$TMP/chrome.html"
no_leak 'reader drops the nav'            'Sign in here'       $DUCKEYE --reader "$TMP/chrome.html"
no_leak 'reader drops the page header'    'Site banner'        $DUCKEYE --reader "$TMP/chrome.html"
no_leak 'reader drops the aside'          'Related rail'       $DUCKEYE --reader "$TMP/chrome.html"
no_leak 'reader drops the footer'         'Copyright notice'   $DUCKEYE --reader "$TMP/chrome.html"
no_leak 'reader drops presentation meta'  'viewport'           $DUCKEYE --reader -t md "$TMP/chrome.html"
has     'reader keeps the author'         'A. Writer'          $DUCKEYE --reader -t md "$TMP/chrome.html"
no_leak 'reader toc has no chrome'        'Related rail'       $DUCKEYE --reader -T "$TMP/chrome.html"
has     'reader toc has the article'      'Second part'        $DUCKEYE --reader -T "$TMP/chrome.html"
# Opt-in: without the flag the page is untouched.
has     'no reader keeps the nav'         'Sign in here'       $DUCKEYE "$TMP/chrome.html"
# A page with no named sections passes through whole.
has     'reader on a plain page'          'html body text'     $DUCKEYE --reader "$TMP/doc.html"
# The reading rules are panduck's, so both duckeyes read a page the same way: --reader
# must call panduck, not a rule of duckeye's own. A duckdb in front of the real one records
# the SQL duckeye sends.
mkdir -p "$TMP/spy"
printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$@" >>%q\nexec %q "$@"\n' \
    "$TMP/spy/sql" "$(command -v duckdb)" >"$TMP/spy/duckdb"
chmod +x "$TMP/spy/duckdb"
# sent ARGS... -- the SQL one duckeye run sends to duckdb. Fails when duckeye fails.
sent() { : >"$TMP/spy/sql"; PATH="$TMP/spy:$PATH" $DUCKEYE "$@" >/dev/null && cat "$TMP/spy/sql"; }
has     'reader calls panduck'            'FROM doc_reader_blocks(' sent --reader "$TMP/chrome.html"
has     'reader loads panduck'            'LOAD panduck;'      sent --reader "$TMP/chrome.html"
no_leak 'no reader, no panduck reading'   'doc_reader_blocks'  sent "$TMP/chrome.html"
# panduck reads a blocks list, so --reader still works on a document that is not a file.
has     'reader on stdin keeps the article' 'Article body text.' bash -c "$DUCKEYE --reader - <'$TMP/chrome.html'"
no_leak 'reader on stdin drops the nav'     'Sign in here'       bash -c "$DUCKEYE --reader - <'$TMP/chrome.html'"
has     'reader keeps document order'     $'Article title\n  Second part' $DUCKEYE --reader -T "$TMP/chrome.html"
has     'reader composes with -S'         'More body.'         $DUCKEYE --reader -S 'Second part' "$TMP/chrome.html"
# A page that is all chrome is an empty document, not a missing one.
printf '<html><body><nav><p>only menu</p></nav></body></html>\n' >"$TMP/allchrome.html"
ok      'reader on an all-chrome page'    bash -c "[[ \$($DUCKEYE --reader -t blocks '$TMP/allchrome.html') == '[]' ]]"
# The same page with real links and text, from duckeye-android's chrome-only fixture.
# Measured at 27a609a (the macro this replaced): empty page, rc 0; -t blocks [] rc 0;
# -T "no headings" rc 1. A bare list() over panduck's zero rows would give NULL.
printf '<html><body><nav><a href="/">Home</a></nav><aside><p>Sign in here</p></aside></body></html>\n' >"$TMP/chrome-only.html"
ok      'all-chrome: --reader exits 0'        $DUCKEYE --reader "$TMP/chrome-only.html"
ok      'all-chrome: --reader prints nothing' bash -c "[[ -z \$($DUCKEYE --reader '$TMP/chrome-only.html') ]]"
ok      'all-chrome: -t blocks is []'         bash -c "[[ \$($DUCKEYE --reader -t blocks '$TMP/chrome-only.html') == '[]' ]]"
says_only 'all-chrome: -T says no headings, rc 1' 1 "duckeye: no headings in $TMP/chrome-only.html" \
    $DUCKEYE --reader -T "$TMP/chrome-only.html"
# Landmarks nested the other way round: <nav> and <aside> INSIDE <main> go, <header> and
# <footer> OUTSIDE it go, and the rest of <main> stays, either side of the removed spans.
# Measured identical at 27a609a (old duckeye rules) and at the panduck rewrite.
cat >"$TMP/landmarks.html" <<'HTML'
<html><head><title>Landmarks</title></head><body>
<header><h2>Outer banner</h2></header>
<main><h1>Main title</h1><p>Main body.</p><nav><p>Inner menu</p></nav><aside><p>Inner rail</p></aside><p>Main tail.</p></main>
<footer><p>Outer footer</p></footer>
</body></html>
HTML
has     'landmarks: main body stays'          'Main body.'    $DUCKEYE --reader "$TMP/landmarks.html"
has     'landmarks: text after the aside stays' 'Main tail.'  $DUCKEYE --reader "$TMP/landmarks.html"
no_leak 'landmarks: nav inside main goes'     'Inner menu'    $DUCKEYE --reader "$TMP/landmarks.html"
no_leak 'landmarks: aside inside main goes'   'Inner rail'    $DUCKEYE --reader "$TMP/landmarks.html"
no_leak 'landmarks: header outside main goes' 'Outer banner'  $DUCKEYE --reader "$TMP/landmarks.html"
no_leak 'landmarks: footer outside main goes' 'Outer footer'  $DUCKEYE --reader "$TMP/landmarks.html"
# A panduck without doc_reader_blocks (before v0.10.0) must give one clear line, not a
# SQL Catalog Error. The shim hides the function by renaming it in the SQL it is given.
mkdir -p "$TMP/noreader"
cat >"$TMP/noreader/duckdb" <<SHIM
#!/usr/bin/env bash
args=(); for a in "\$@"; do args+=("\${a//doc_reader_blocks/doc_reader_blocks_hidden}"); done
exec '$(command -v duckdb)' "\${args[@]}"
SHIM
chmod +x "$TMP/noreader/duckdb"
says_only 'reader on an old panduck says so, exit 2' 2 \
    'duckeye: --reader needs panduck 0.10.0 or later (doc_reader_blocks); run `duckeye --update`' \
    env PATH="$TMP/noreader:$PATH" $DUCKEYE --reader "$TMP/chrome.html"
# Without --reader the same shim changes nothing.
has     'old panduck: no --reader still reads' 'Article body text.' env PATH="$TMP/noreader:$PATH" $DUCKEYE "$TMP/chrome.html"
# Source code has no page chrome. Several files number their blocks per file, and
# --reader must not reorder them.
mkdir -p "$TMP/rcode"; printf 'x = 1\n' >"$TMP/rcode/a.py"; printf 'y = 2\n' >"$TMP/rcode/b.py"
gated sitting_duck ok 'reader leaves source code as it is' bash -c \
    "p=\$($DUCKEYE -t blocks '$TMP/rcode/*.py') && [[ -n \$p && \$($DUCKEYE --reader -t blocks '$TMP/rcode/*.py') == \"\$p\" ]]"

echo 'DCS sheets (--sheet)'
# dmb applies the sheet to the blocks before -T, -S, -Q and the writer see them.
printf '# Sheet Title\n\n## Keep Me\n\nkeep body kumquat\n\n## Drop Me\n\ndropped body persimmon\n' >"$TMP/sheet.md"
printf '#drop-me { -dcs-prune: section; }\n' >"$TMP/prune.dcs"
printf 'h2#keep-me { -dcs-id: anchored; }\n' >"$TMP/id.dcs"
# Nothing here parses, so dmb has no rule to apply: line 2, column 3.
printf '\n  oops {{{\n' >"$TMP/broken.dcs"
# `self` parses but is not a value dmb takes.
printf '#drop-me { -dcs-prune: self; }\n' >"$TMP/badvalue.dcs"
# A quote in the path, SQL-shaped text behind it, and the same inside the sheet. If either
# reached the query text, the quote would end the literal and PWNED would run.
qsheet="$TMP/it's'); SELECT 'PWNED'; --.dcs"
printf "/* it's'); SELECT 'PWNED'; -- */\n#drop-me { -dcs-prune: section; }\n" >"$qsheet"
# DuckDB reads a path with [ ] as a glob, and the decoy is what that glob matches.
cp "$TMP/prune.dcs" "$TMP/glob[1].dcs"; printf '#keep-me { -dcs-prune: section; }\n' >"$TMP/glob1.dcs"
# warns NAME STDERR-PATTERN CMD... -- exit 0, the whole document on stdout, PATTERN on stderr.
warns() { local n=$1 pat=$2; shift 2
  _run "$@"
  if (( _rc == 0 )) && [[ $_err == *"$pat"* && $_out == *kumquat* && $_out == *persimmon* ]]; then
    pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s, stderr %q)\n' "$n" "$_rc" "${_err:0:200}"; fi; }
# quiet NAME CMD... -- exit 0 and nothing on stderr: a good sheet draws no warning.
quiet() { local n=$1; shift
  _run "$@"
  if (( _rc == 0 )) && [[ -z $_err ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s, stderr %q)\n' "$n" "$_rc" "${_err:0:200}"; fi; }
# drops NAME PATTERN CMD... -- exit 0 AND no PATTERN on stdout. no_leak would pass on a
# command that refused the flag and printed nothing.
drops() { local n=$1 pat=$2; shift 2
  _run "$@"
  if (( _rc == 0 )) && [[ $_out != *"$pat"* ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s, or leaked %q)\n' "$n" "$_rc" "$pat"; fi; }
# sheeted HELPER NAME ARGS... -- needs dmb. sheeted_q also needs sitting_duck, for -Q.
sheeted() { needs dmb "$@"; }
sheeted_q() { local h=$1; shift
  if lacks dmb; then skipping "$1" "dmb: LOAD fails on $ddb_ver"; else gated sitting_duck "$h" "$@"; fi; }
sheeted has     'sheet keeps the other section'     'keep body kumquat' $DUCKEYE --sheet "$TMP/prune.dcs" -t text "$TMP/sheet.md"
sheeted drops 'sheet prunes a section'            'persimmon'         $DUCKEYE --sheet "$TMP/prune.dcs" -t text "$TMP/sheet.md"
sheeted drops 'sheet prunes in the ansi view'     'persimmon'         $DUCKEYE --sheet="$TMP/prune.dcs" "$TMP/sheet.md"
sheeted quiet   'a good sheet is silent on stderr'                      $DUCKEYE --sheet "$TMP/prune.dcs" "$TMP/sheet.md"
sheeted has     'sheet adds a heading id (-t html)' 'id="anchored"'     $DUCKEYE --sheet "$TMP/id.dcs" -t html "$TMP/sheet.md"
sheeted has     'sheet then -S finds the new id'    'kumquat'           $DUCKEYE --sheet "$TMP/id.dcs" -S anchored -t text "$TMP/sheet.md"
sheeted has     'sheet then -T keeps a heading'     'Keep Me'           $DUCKEYE --sheet "$TMP/prune.dcs" -T "$TMP/sheet.md"
sheeted drops 'sheet then -T drops the pruned'    'Drop Me'           $DUCKEYE --sheet "$TMP/prune.dcs" -T "$TMP/sheet.md"
sheeted dies_with 'sheet then -S cannot find a pruned section' 'no section matching' $DUCKEYE --sheet "$TMP/prune.dcs" -S 'Drop Me' "$TMP/sheet.md"
sheeted has     'sheet then -s searches the rest'   'kumquat'           $DUCKEYE --sheet "$TMP/prune.dcs" -s 'Keep' -t text "$TMP/sheet.md"
sheeted has     'sheet then -t md writes markdown'  '## Keep Me'        $DUCKEYE --sheet "$TMP/prune.dcs" -t md "$TMP/sheet.md"
sheeted drops 'sheet then -t md drops the pruned' 'Drop Me'           $DUCKEYE --sheet "$TMP/prune.dcs" -t md "$TMP/sheet.md"
sheeted_q has     'sheet then -Q selects from the rest' 'kumquat'   $DUCKEYE --sheet "$TMP/prune.dcs" -Q p -t text "$TMP/sheet.md"
sheeted_q drops 'sheet then -Q cannot select the pruned' 'persimmon' $DUCKEYE --sheet "$TMP/prune.dcs" -Q p -t text "$TMP/sheet.md"
# The empty-result probe re-runs the span, so it needs the sheet too: the section is there.
sheeted_q dies_with 'sheet -S -Q names the empty half' "inside 'Keep Me'" $DUCKEYE --sheet "$TMP/prune.dcs" -S 'Keep Me' -Q table "$TMP/sheet.md"
sheeted warns 'a broken sheet renders unchanged and warns' 'broken.dcs:2:3: error:' $DUCKEYE --sheet "$TMP/broken.dcs" -t text "$TMP/sheet.md"
sheeted warns 'a bad value renders unchanged and warns'    'takes section, not self' $DUCKEYE --sheet "$TMP/badvalue.dcs" -t text "$TMP/sheet.md"
sheeted has     "a ' in the sheet path and text works"     'kumquat'   $DUCKEYE --sheet "$qsheet" -t text "$TMP/sheet.md"
sheeted drops "a ' in the sheet applies the sheet"       'persimmon' $DUCKEYE --sheet "$qsheet" -t text "$TMP/sheet.md"
sheeted drops "a ' in the sheet changes no query"        'PWNED'     $DUCKEYE --sheet "$qsheet" -t text "$TMP/sheet.md"
sheeted has     'a [ ] sheet path reads that file'         'kumquat'   $DUCKEYE --sheet "$TMP/glob[1].dcs" -t text "$TMP/sheet.md"
sheeted drops 'a [ ] sheet path is not a glob'           'persimmon' $DUCKEYE --sheet "$TMP/glob[1].dcs" -t text "$TMP/sheet.md"
# Usage errors. A flag that was accepted and did nothing would be worse than a refusal.
printf 'a,b\n1,2\n' >"$TMP/sheet.csv"; printf 'def f():\n    return 1\n' >"$TMP/sheet.py"
for _f in -d -z -Z -x; do
  refuses64 "--sheet with $_f is refused" "--sheet changes a document" $DUCKEYE --sheet "$TMP/prune.dcs" $_f "$TMP/sheet.md"
done
refuses64 '--sheet on a data file is refused'   '--sheet changes a document' $DUCKEYE --sheet "$TMP/prune.dcs" "$TMP/sheet.csv"
refuses64 'a missing sheet is a usage error'    'cannot read sheet' $DUCKEYE --sheet "$TMP/nosuch.dcs" "$TMP/sheet.md"
refuses64 'a directory is not a sheet'          'cannot read sheet' $DUCKEYE --sheet "$TMP" "$TMP/sheet.md"
refuses64 '--sheet needs a file'                '--sheet needs'     $DUCKEYE "$TMP/sheet.md" --sheet
refuses64 'an empty --sheet= is refused'        '--sheet needs'     $DUCKEYE --sheet= "$TMP/sheet.md"
refuses64 'a second --sheet is refused'         'only one --sheet'  $DUCKEYE --sheet "$TMP/prune.dcs" --sheet "$TMP/id.dcs" "$TMP/sheet.md"
refuses64 '--sheet on an archive listing is refused' '--sheet applies to documents' $DUCKEYE --sheet "$TMP/prune.dcs" -T fixtures/test.zim
refuses64 '--sheet with -R on code is refused'  '--sheet does not apply to -R' $DUCKEYE --sheet "$TMP/prune.dcs" -R x "$TMP/sheet.py"
has 'help names --sheet' '--sheet' $DUCKEYE --help
has 'help lists what refuses --sheet' '-x, -E, -w, -c' $DUCKEYE --help
has 'help says what a non-UTF-8 sheet does' 'not UTF-8: exit 1' $DUCKEYE --help
for _f in '-E table:1' '-w 1=1' '-c content'; do
  refuses64 "--sheet with ${_f%% *} is refused" "--sheet changes a document" $DUCKEYE --sheet "$TMP/prune.dcs" $_f "$TMP/sheet.md"
done

# applied NAME CMD... -- exit 0, the kept text on stdout and the pruned text gone. Empty
# output fails, and so does a sheet that matched nothing.
applied() { local n=$1; shift
  _run "$@"
  if (( _rc == 0 )) && [[ $_out == *kumquat* && $_out != *persimmon* ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s, stdout %q, stderr %q)\n' "$n" "$_rc" "${_out:0:160}" "${_err:0:160}"; fi; }
# A relative sheet name is a local file, even when DuckDB would read the bare name as HOME,
# as a file: URL or as an http: URL. The scratch HOME shares only the installed extensions.
SD=$TMP/names; mkdir -p "$SD/home" "$SD/cwd/~" "$SD/decoy" "$SD/cwd/file:$SD/decoy"
ln -s "$HOME/.duckdb" "$SD/home/.duckdb"
duck_abs=$DUCKEYE; [[ $duck_abs == */* && $duck_abs != /* ]] && duck_abs=$PWD/$duck_abs
from_cwd() { ( cd "$SD/cwd" && HOME="$SD/home" "$@" ); }
cp "$TMP/prune.dcs" "$SD/cwd/~/t.dcs"
cp "$TMP/prune.dcs" "$SD/cwd/file:$SD/decoy/x.dcs"
printf '#keep-me { -dcs-prune: section; }\n' >"$SD/decoy/x.dcs"
sheeted applied 'a local ~/ sheet name is not HOME' from_cwd $duck_abs --sheet '~/t.dcs' -t text "$TMP/sheet.md"
sheeted applied 'a local file: sheet name is not a URL' from_cwd $duck_abs --sheet "file:$SD/decoy/x.dcs" -t text "$TMP/sheet.md"
# The listener records every connection, so a fetch cannot pass unseen.
python3 -c 'import socket, sys
s = socket.socket(); s.bind(("127.0.0.1", 0)); s.listen()
open(sys.argv[1], "w").write("%d" % s.getsockname()[1])
while True:
    c = s.accept()[0]; open(sys.argv[2], "a").write("hit\n"); c.close()' "$SD/port" "$SD/hits" &
_listener=$!
for _i in {1..100}; do [[ -s $SD/port ]] && break; sleep 0.1; done
_url="http://127.0.0.1:$(cat "$SD/port")/x.dcs"
mkdir -p "$SD/cwd/${_url%/*}"; cp "$TMP/prune.dcs" "$SD/cwd/$_url"
sheeted applied 'a local http: sheet name is not a URL' from_cwd $duck_abs --sheet "$_url" -t text "$TMP/sheet.md"
sheeted ok 'a local http: sheet name makes no connection' test -s "$SD/port" -a ! -e "$SD/hits"
kill "$_listener" 2>/dev/null; wait "$_listener" 2>/dev/null

# sheet_fails NAME SHEET CMD... -- exit 1, no document, and stderr names SHEET as the user
# typed it, never the temporary link duckeye reads a glob-like name through.
sheet_fails() { local n=$1 s=$2; shift 2
  _run "$@"
  if (( _rc == 1 )) && [[ -z $_out && $_err == *"cannot use sheet $s"* && $_err != *"/sheet.dcs"* ]]; then
    pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s, stderr %q)\n' "$n" "$_rc" "${_err:0:300}"; fi; }
# DuckDB gets this name without its final newline, finds no file and returns no row. That
# left the sheet NULL, and the document empty with exit 0.
cp "$TMP/prune.dcs" "$SD/cwd/nl.dcs"$'\n'
sheeted sheet_fails 'a sheet that reads as NULL is an error' nl.dcs from_cwd $duck_abs --sheet $'nl.dcs\n' "$TMP/sheet.md"
printf '\xff\n' >"$SD/cwd/u.dcs"; cp "$SD/cwd/u.dcs" "$SD/cwd/u[1].dcs"
sheeted sheet_fails 'a non-UTF-8 sheet exits 1 and is named' u.dcs from_cwd $duck_abs --sheet u.dcs "$TMP/sheet.md"
sheeted sheet_fails 'a non-UTF-8 [ ] sheet is named, not its link' 'u[1].dcs' from_cwd $duck_abs --sheet 'u[1].dcs' "$TMP/sheet.md"

# ESC, BEL and the C1 control U+009B from a sheet must not reach the terminal in a warning.
printf '#drop-me { -dcs-prune: \033]0;X\007\302\233; }\n' >"$TMP/ctrl.dcs"
no_ctrl() { local n=$1; shift
  _run "$@"
  if (( _rc == 0 )) && [[ $_err == *'ctrl.dcs:1:'* && $_err != *$'\033'* && $_err != *$'\007'* && $_err != *$'\302\233'* ]]; then
    pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s, stderr %q)\n' "$n" "$_rc" "${_err:0:300}"; fi; }
sheeted no_ctrl 'sheet warnings carry no control bytes' $DUCKEYE --sheet "$TMP/ctrl.dcs" -t text "$TMP/sheet.md"

# webbed leaves class out unless asked, so a class selector matched nothing in HTML.
printf '<html><body><h1>Page</h1><section class="c"><p>persimmon one</p></section><p class="c">persimmon two</p><p>kumquat</p></body></html>\n' >"$TMP/class.html"
printf '.c { display: none; }\n' >"$TMP/class.dcs"
sheeted applied 'a class selector matches HTML' $DUCKEYE --sheet "$TMP/class.dcs" -t text "$TMP/class.html"
has   'HTML blocks render without --sheet'  'persimmon two' $DUCKEYE -t blocks "$TMP/class.html"
drops 'HTML without --sheet leaves class out' '"class"' $DUCKEYE -t blocks "$TMP/class.html"

echo 'sections'
# a parent section carries its children, and stops before the next same-level heading
has 'S parent keeps child' 'child body with widget' $DUCKEYE -S Alpha "$TMP/doc.md"
has 'S child alone'        'child body with widget' $DUCKEYE -S 'Alpha Child' "$TMP/doc.md"
has 'S last section'       'beta body'              $DUCKEYE -S Beta "$TMP/doc.md"
if [[ $($DUCKEYE -S Alpha "$TMP/doc.md" | strip) == *'beta body'* ]]; then
  fail=$((fail+1)); echo '  FAIL S stops at next sibling'
else pass=$((pass+1)); echo '  ok   S stops at next sibling'; fi
no  'S no match exits 1'         $DUCKEYE -S Nope "$TMP/doc.md"
# 'Alpha' matches both "Alpha" and "Alpha Child"; the parent subsumes the child
out=$($DUCKEYE -S Alpha "$TMP/doc.md" | strip)
# Occurrences, not lines: grep -c would count a doubled section that happened to
# wrap onto one line as 1 and pass with the dedup defect present.
count=$(printf '%s' "$out" | grep -o 'child body' | wc -l)
if [[ $count -le 1 ]]; then pass=$((pass+1)); printf '  ok   %s\n' "S dedup nested matches"
else fail=$((fail+1)); printf '  FAIL %s (child body appeared %d times)\n' "S dedup nested matches" "$count"; fi

echo 'search'
has 's finds body'        'widget'            $DUCKEYE -s widget "$TMP/doc.md"
has 's reads inline bold' 'bold phrase'       $DUCKEYE -s 'bold phrase' "$TMP/doc.md"
has 's reads code blocks' 'code_block_token'  $DUCKEYE -s code_block_token "$TMP/doc.md"
has 's finds preamble'    'kumquat'           $DUCKEYE -s kumquat "$TMP/doc.md"
has 's headingless doc'   'no headings at all' $DUCKEYE -s paragraph "$TMP/flat.md"
# A phrase that spans a block boundary must still match. duckeye flattens the
# section with a SPACE separator before the ILIKE, so "...ends here" followed by
# "second para..." reads as one stream. duck_block_utils' duck_blocks_sections_like
# uses to_text's default "\n\n" separator instead, under which this same search
# returns nothing -- so this pins the behaviour ahead of the v1 migration onto that
# macro. If it fails after the swap, the separator is the reason, and the symptom
# is silently missing hits rather than an error.
has 's phrase across blocks' 'second para' $DUCKEYE -s 'here second' "$TMP/span.md"
# innermost section only: matching the child must not drag the parent's own prose along
if [[ $($DUCKEYE -s widget "$TMP/doc.md" | strip) == *'alpha body'* ]]; then
  fail=$((fail+1)); echo '  FAIL s reports innermost section'
else pass=$((pass+1)); echo '  ok   s reports innermost section'; fi
no  's no match exits 1'         $DUCKEYE -s zzzqqq "$TMP/doc.md"

echo 'wildcards'
has 'S * glob wildcard'    'alpha body'  $DUCKEYE -S 'Al*a' "$TMP/doc.md"
has 'S ? glob wildcard'    'beta body'   $DUCKEYE -S 'Bet?' "$TMP/doc.md"
has 's * glob wildcard'    'widget'      $DUCKEYE -s 'wid*et' "$TMP/doc.md"
has 's ? glob wildcard'    'widget'      $DUCKEYE -s 'widg?t' "$TMP/doc.md"
has 's literal underscore' 'code_block_token' $DUCKEYE -s 'code_block' "$TMP/doc.md"
no  's literal underscore no false positive' $DUCKEYE -s 'code_block_tokeX' "$TMP/doc.md"
no  'S wildcard no match'                $DUCKEYE -S 'Zzz*' "$TMP/doc.md"

echo 'quoting'
cp "$TMP/doc.md" "$TMP/it's a doc.md"
has 'apostrophe in filename' 'alpha body' $DUCKEYE -S Alpha "$TMP/it's a doc.md"
no  'sql injection is inert'              $DUCKEYE -S "x'; DROP TABLE t; --" "$TMP/doc.md"

echo 'stdin and -f'
has 'explicit - reads stdin'   'alpha body' bash -c "$DUCKEYE -S Alpha - <'$TMP/doc.md'"
has 'bare pipe reads stdin'    'alpha body' bash -c "$DUCKEYE -S Alpha <'$TMP/doc.md'"
has 'sniffs markdown'          '  Alpha'    bash -c "$DUCKEYE -T - <'$TMP/doc.md'"
has 'sniffs html'              'Head'       bash -c "$DUCKEYE -T - <'$TMP/doc.html'"
needs pdf has 'sniffs pdf by magic'      'alpha body' bash -c "$DUCKEYE - <'$TMP/doc.pdf'"
# -f must beat the filename, or it isn't an override
cp "$TMP/doc.html" "$TMP/liar.md"
has '-f overrides extension'   'Head'       $DUCKEYE -T -f html "$TMP/liar.md"
no  '-f needs an argument'                  $DUCKEYE -f
# stdin has no extension, so a producer that checks the name must still be satisfied
has 'spooled stdin gets named' '  Alpha'    bash -c "cat '$TMP/doc.md' | $DUCKEYE -T -f md -"
no  'empty stdin is an error'               bash -c "printf '' | $DUCKEYE -T -"
if command -v pandoc >/dev/null && command -v unzip >/dev/null; then
  pandoc "$TMP/doc.md" -o "$TMP/z.docx" 2>/dev/null
  has 'sniffs docx in a zip'   'Alpha'      bash -c "$DUCKEYE -T - <'$TMP/z.docx'"
else
  skipping 'zip container sniffing' 'needs pandoc and unzip'
fi

# C3: panduck_sniff_format (panduck 0.15.0) names the format, so the CLI and
# duckeye-android give one answer for one file. It gets the name, no MIME type (the CLI
# fetches nothing itself, so it never has one) and the first bytes. A guessed MIME
# would hide a URL's suffix: duckeye-android read a .md page as HTML that way.
# sent_any ARGS... -- the SQL one duckeye run sends, whether or not the run succeeds
# (a URL on .invalid cannot be read, but its SQL shows the route).
sent_any() { : >"$TMP/spy/sql"; PATH="$TMP/spy:$PATH" $DUCKEYE "$@" >/dev/null 2>&1; cat "$TMP/spy/sql"; }
# sent_in FILE ARGS... -- as sent, with FILE on standard input.
sent_in() { local i=$1; shift; : >"$TMP/spy/sql"; PATH="$TMP/spy:$PATH" $DUCKEYE "$@" <"$i" >/dev/null && cat "$TMP/spy/sql"; }
# Name and bytes, not the SQL that carries the bytes: the name is the first argument,
# the MIME is NULL, and the bytes argument is not NULL.
has 'c3: a .md file asks panduck by name' "panduck_sniff_format('$TMP/doc.md', NULL," \
    sent -T "$TMP/doc.md"
no_leak 'c3: a .md file gives panduck its bytes' "panduck_sniff_format('$TMP/doc.md', NULL, NULL)" \
    sent -T "$TMP/doc.md"
has 'c3: a .md file still reads as markdown' '  Alpha'  $DUCKEYE -T "$TMP/doc.md"
has 'c3: a .ipynb file asks panduck' "panduck_sniff_format('$TMP/nb.ipynb', NULL," sent "$TMP/nb.ipynb"
# Own fixtures: test_code.py and test_code.rs are written further down.
printf 'class Worker:\n    def execute(self):\n        pass\n' >"$TMP/c3.py"
printf 'struct Worker;\nfn process() -> bool { true }\n' >"$TMP/c3.rs"
# A code suffix sitting_duck reads is a kept row: it is answered before panduck, so no
# sniff process starts (+0.38 s each, measured at b3ad001) and panduck 0.14.0 still
# reads it. panduck names .py itself, and to the same code route.
no_leak 'c3: a .py file does not ask panduck' 'panduck_sniff_format' sent -T "$TMP/c3.py"
has 'c3: a .py file still reads as code' 'execute' $DUCKEYE -T "$TMP/c3.py"
if [[ -f $TMP/z.docx ]]; then
  has 'c3: a .docx file asks panduck' "panduck_sniff_format('$TMP/z.docx', NULL," sent -T "$TMP/z.docx"
  has 'c3: a .docx file still reads'  'Alpha' $DUCKEYE -T "$TMP/z.docx"
else
  skipping 'c3: .docx sniffing' 'needs pandoc'
fi
# Start-up cost: every duckdb process is 0.1-0.3 s. A suffix panduck always answers the
# same way is read in one process, the sniff asked in the same run; a code or data file
# never asks. DUCKEYE_NO_SPEC=1 is the old path: sniff first, then read.
mkdir -p "$TMP/cnt"
printf '#!/usr/bin/env bash\necho x >>%q\nexec %q "$@"\n' "$TMP/cnt/n" "$(command -v duckdb)" >"$TMP/cnt/duckdb"
chmod +x "$TMP/cnt/duckdb"
# starts ARGS... -- how many duckdb processes one duckeye run starts.
starts() { : >"$TMP/cnt/n"; PATH="$TMP/cnt:$PATH" $DUCKEYE "$@" >/dev/null 2>&1; printf 'starts=%s\n' "$(wc -l <"$TMP/cnt/n" | tr -d ' ')"; }
starts_nospec() { DUCKEYE_NO_SPEC=1 starts "$@"; }
has 'startup: a .md file is one duckdb process'   'starts=1' starts -T "$TMP/doc.md"
has 'startup: a .md body read is one process'     'starts=1' starts "$TMP/doc.md"
has 'startup: a .md section is one process'       'starts=1' starts -S Alpha "$TMP/doc.md"
has 'startup: a .html file is one duckdb process' 'starts=1' starts -T "$TMP/doc.html"
has 'startup: a .py file is one duckdb process'   'starts=1' starts -T "$TMP/c3.py"
has 'startup: the old path still sniffs first (two)' 'starts=2' starts_nospec -T "$TMP/doc.md"
has 'startup: the same text on both paths' "$(DUCKEYE_NO_SPEC=1 $DUCKEYE -T "$TMP/doc.md" | strip)" $DUCKEYE -T "$TMP/doc.md"
if [[ -f $TMP/z.docx ]]; then
  has 'startup: a .docx file is one duckdb process' 'starts=1' starts -T "$TMP/z.docx"
fi
# No suffix: the first bytes decide. Before C3 only a shebang counted here, and an HTML
# page with no suffix was an unsupported extension.
cp "$TMP/doc.html" "$TMP/page-noext"
has 'c3: a no-suffix html page reads by its first bytes' 'html body text' $DUCKEYE "$TMP/page-noext"
printf '#!/usr/bin/env python3\nclass Worker:\n    pass\n' >"$TMP/runme"
has 'c3: a no-suffix python script reads by its shebang' 'Worker' $DUCKEYE -T "$TMP/runme"
# Standard input has no name: panduck gets NULL for it, not the spool file's name.
has 'c3: stdin asks panduck with no name and no MIME' 'panduck_sniff_format(NULL, NULL,' \
    sent_in "$TMP/doc.md" -T -
no_leak 'c3: stdin gives panduck its bytes' 'panduck_sniff_format(NULL, NULL, NULL)' \
    sent_in "$TMP/doc.md" -T -
has 'c3: stdin markdown still reads as markdown' '  Alpha' bash -c "$DUCKEYE -T - <'$TMP/doc.md'"
# A URL: the name only, MIME NULL. The query string is not part of the suffix.
has 'c3: a URL asks panduck with no MIME and no bytes' \
    "panduck_sniff_format('https://example.invalid/README.md?raw=1', NULL, NULL)" \
    sent_any -T 'https://example.invalid/README.md?raw=1'
has 'c3: a URL .md with a query reads as markdown' \
    "read_markdown_blocks('https://example.invalid/README.md?raw=1')" \
    sent_any -T 'https://example.invalid/README.md?raw=1'
# Kept row: a URL panduck has no answer for is still read as HTML.
has 'c3: a URL with no suffix still reads as html' "read_html_blocks('https://example.invalid/'" \
    sent_any -T 'https://example.invalid/'
# Kept rows: panduck has no answer (NULL) for a code suffix it does not name, so the
# CLI's own table still routes it.
has 'c3: panduck NULL: a .rs file still reads as code' 'Worker' $DUCKEYE -T "$TMP/c3.rs"
# Each kept kind: no sniff, and the same route as at b3ad001, where panduck said NULL
# (or, for .py/.sh/.rb/.js, a name with the same route). sent_any shows the SQL even when
# the read itself fails, as .tab does on both sides (a Binder Error, pre-existing).
no_leak 'c3: kept: a .rs file does not ask panduck' 'panduck_sniff_format' sent -T "$TMP/c3.rs"
printf 'package main\nfunc Worker() {}\n' >"$TMP/c3.go"
has     'c3: kept: a .go file reads as code' "read_ast('$TMP/c3.go'" sent_any -T "$TMP/c3.go"
no_leak 'c3: kept: a .go file does not ask panduck' 'panduck_sniff_format' sent_any -T "$TMP/c3.go"
printf 'a\tb\n1\t2\n' >"$TMP/c3.tab"
has     'c3: kept: a .tab file reads as data' "'$TMP/c3.tab'" sent_any "$TMP/c3.tab"
no_leak 'c3: kept: a .tab file does not ask panduck' 'panduck_sniff_format' sent_any "$TMP/c3.tab"
printf 'x' >"$TMP/c3.xls"
has     'c3: kept: a .xls file reads as excel' "read_xlsx('$TMP/c3.xls'" sent_any "$TMP/c3.xls"
no_leak 'c3: kept: a .xls file does not ask panduck' 'panduck_sniff_format' sent_any "$TMP/c3.xls"
has     'c3: kept: a .zip URL reads as a zip' "zip_contents('https://example.invalid/a.zip'" \
    sent_any 'https://example.invalid/a.zip'
no_leak 'c3: kept: a .zip URL does not ask panduck' 'panduck_sniff_format' \
    sent_any 'https://example.invalid/a.zip'
mkdir -p "$TMP/c3repo/.git"
has     'c3: kept: a .git path reads as a repo' "git_log('$TMP/c3repo'" sent_any "$TMP/c3repo/.git"
no_leak 'c3: kept: a .git path does not ask panduck' 'panduck_sniff_format' sent_any "$TMP/c3repo/.git"
# A local .zip is NOT kept: panduck reads its entries, and names a docx or an epub held
# in a .zip (measured on panduck 0.15.0), so the answer can differ from the suffix.
printf 'x' >"$TMP/c3.zip"
has     'c3: a local .zip still asks panduck' "panduck_sniff_format('$TMP/c3.zip', NULL," \
    sent_any "$TMP/c3.zip"
# A kept suffix wins over the bytes, as it did before C3: panduck reads an HTML page
# saved as .ts as html (measured), but duckeye reads a .ts as code.
cp "$TMP/doc.html" "$TMP/c3page.ts"
# The code route names the file to sitting_duck: read_ast, or ast_to_blocks_list when
# the whole-file view tries style 'source' (sitting_duck v1.20.0).
_s=$(sent_any "$TMP/c3page.ts")
if [[ $_s == *"read_ast('$TMP/c3page.ts'"* || $_s == *"ast_to_blocks_list('$TMP/c3page.ts'"* ]]; then
  pass=$((pass+1)); printf '  ok   %s\n' 'c3: kept: a code suffix wins over its bytes'
else fail=$((fail+1)); printf '  FAIL %s\n' 'c3: kept: a code suffix wins over its bytes'; fi
# Schemes and data modes name their own route; they were not asked at b3ad001 either.
no_leak 'c3: kept: zim:// does not ask panduck' 'panduck_sniff_format' sent_any 'zim://c3.zim/A'
no_leak 'c3: kept: git:// does not ask panduck' 'panduck_sniff_format' sent_any "git://$TMP/c3repo/x.md"
# Only a git:// path has an @REF revision. Elsewhere @ is part of the name: a duckeyefs
# mount path book.epub@/sections/1.md is markdown, and -d read it as an EPUB.
mkdir -p "$TMP/at/book.epub@/sections" "$TMP/at/data.csv@"
printf '# Rc and Arc\n\nbody\n' >"$TMP/at/book.epub@/sections/1.md"
printf '# Read me\n' >"$TMP/at/data.csv@/r.md"
has     '@ in a path: -d reads the last name'   '"content":"Rc and Arc"' $DUCKEYE -d "$TMP/at/book.epub@/sections/1.md"
no_leak '@ in a path: -d asks no epub reader'   'read_epub_blocks' sent_any -d "$TMP/at/book.epub@/sections/1.md"
has     '@ in a path: a view reads it too'      'Rc and Arc' $DUCKEYE "$TMP/at/book.epub@/sections/1.md"
has     '@ in a path: a .md under data.csv@ is a document' 'Read me' $DUCKEYE -T "$TMP/at/data.csv@/r.md"
no_leak 'c3: kept: -d does not ask panduck' 'panduck_sniff_format' sent_any -d "$TMP/c3.tab"
# .txt is panduck's text, which duckeye reads as markdown. It was an unsupported extension.
cp "$TMP/doc.md" "$TMP/notes.txt"
has 'c3: a .txt file reads as markdown' 'alpha body' $DUCKEYE "$TMP/notes.txt"
# Every name panduck returns maps to a route; one that does not is a usage error that
# names the format, never a silent fallback.
printf 'x' >"$TMP/c3.arrow"
refuses64 'c3: a format duckeye cannot read is named' "format arrow" $DUCKEYE "$TMP/c3.arrow"
# A panduck without panduck_sniff_format (v0.14.0 and older) gives one line, not a
# Catalog Error, and no fallback to the old table. The shim hides the function.
mkdir -p "$TMP/nosniff"
cat >"$TMP/nosniff/duckdb" <<SHIM
#!/usr/bin/env bash
args=(); for a in "\$@"; do args+=("\${a//panduck_sniff_format/panduck_sniff_format_hidden}"); done
exec '$(command -v duckdb)' "\${args[@]}"
SHIM
chmod +x "$TMP/nosniff/duckdb"
says_only 'c3: sniffing on an old panduck says so, exit 2' 2 \
    'duckeye: reading a file without -f needs panduck 0.15.0 or later (panduck_sniff_format); run `duckeye --update`' \
    env PATH="$TMP/nosniff:$PATH" $DUCKEYE "$TMP/doc.md"
# -f skips the sniffer, so it is the way through on an old panduck.
has 'c3: -f still reads on an old panduck' 'alpha body' env PATH="$TMP/nosniff:$PATH" $DUCKEYE -f md "$TMP/doc.md"
# A code read needs no panduck_sniff_format, so an old panduck still reads it.
has 'c3: a .py file reads on an old panduck' 'execute' \
    env PATH="$TMP/nosniff:$PATH" $DUCKEYE -T "$TMP/c3.py"
# Data suffixes are kept rows too: before C3 the suffix table read them as data with no
# panduck at all (is_data_file), so they ask no sniff (+0.34 s, 4.2x on data.csv at
# 80c6a05) and read on panduck 0.14.0. .json keeps its own rule, a grep for
# "pandoc-api-version": an AST is a document, any other .json is data.
printf 'k,v\nalpha,1\n' >"$TMP/c3d.csv"
printf 'k\tv\nalpha\t1\n' >"$TMP/c3d.tsv"
printf 'k: alpha\n' >"$TMP/c3d.yml"; cp "$TMP/c3d.yml" "$TMP/c3d.yaml"
printf '[{"k":"alpha"}]\n' >"$TMP/c3d.json"
printf '{"k":"alpha"}\n' >"$TMP/c3d.jsonl"; cp "$TMP/c3d.jsonl" "$TMP/c3d.ndjson"
printf 'k = "alpha"\n' >"$TMP/c3d.toml"
cp "$TMP/d.parquet" "$TMP/c3d.parquet"; cp "$TMP/d.parquet" "$TMP/c3d.pq"
printf 'x' >"$TMP/c3d.xlsx"
printf '{"pandoc-api-version":[1,23],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"astbody"}]}]}\n' \
    >"$TMP/c3ast.json"
for s in csv tsv yml yaml json jsonl ndjson toml parquet pq xlsx; do
  no_leak "c3: kept: a .$s file does not ask panduck" 'panduck_sniff_format' sent_any "$TMP/c3d.$s"
done
no_leak 'c3: kept: a pandoc AST .json does not ask panduck' 'panduck_sniff_format' sent_any "$TMP/c3ast.json"
# A local .csv is a replacement scan (FROM 'path'), as .tab is above.
has 'c3: kept: a .csv file reads as data'   "FROM '$TMP/c3d.csv'" sent_any "$TMP/c3d.csv"
has 'c3: kept: a .xlsx file reads as excel' "read_xlsx('$TMP/c3d.xlsx'" sent_any "$TMP/c3d.xlsx"
for s in csv tsv yml yaml json jsonl; do
  has "c3: a .$s file reads on an old panduck" 'alpha' env PATH="$TMP/nosniff:$PATH" $DUCKEYE "$TMP/c3d.$s"
done
has 'c3: a .parquet file reads on an old panduck' 'name_1' \
    env PATH="$TMP/nosniff:$PATH" $DUCKEYE "$TMP/c3d.parquet"
has 'c3: a pandoc AST .json reads as a document on an old panduck' 'astbody' \
    env PATH="$TMP/nosniff:$PATH" $DUCKEYE "$TMP/c3ast.json"

echo 'output formats'
has '-t text drops escapes'  'alpha body'   $DUCKEYE -t text -S Alpha "$TMP/doc.md"
has '-t html is real html'   '<h2'          $DUCKEYE -t html -S Alpha "$TMP/doc.md"
has '-t blocks is duck_blocks json' '"element_type":"heading"' \
                                            $DUCKEYE -t blocks -S Alpha "$TMP/doc.md"
# the AST must carry the local pandoc's api version, not the extension's hardcoded one
has '-t pandoc stamps local api version' '"pandoc-api-version"' \
                                            $DUCKEYE -t pandoc -S Alpha "$TMP/doc.md"
if command -v pandoc >/dev/null; then
  has '-t pandoc is readable by pandoc' 'Alpha' \
      bash -c "$DUCKEYE -t pandoc -S Alpha '$TMP/doc.md' | pandoc -f json -t markdown"
  has '-t md converts a section'  '## Alpha' $DUCKEYE -t md -S Alpha "$TMP/doc.md"
  # -o composes with -S, which is the point: extract, then convert
  has '-t md keeps inline code'   '`'        bash -c "printf '# T\n\n## S\n\nrun \`x\` now\n' | $DUCKEYE -t md -S S -"
else
  skipping '-t md' 'pandoc not installed'
fi
# These assert the MESSAGE, not just a nonzero exit. The exit codes stayed correct
# through the v1 rename while every message still named -o and -r, and a `no` test
# reads neither -- so the suite was green on advice that pointed at flags which no
# longer meant that.
# -t under a data mode names a DuckDB WRITER, the mirror of -f naming a reader there.
# The old expectation was that -t was refused outright; what made that wrong is the -o
# migration guard, which already advises `-t csv` for a format-shaped -o value -- so
# refusing it sent the user to a flag that then called csv an unknown format.
has 'a document -t under -d says so' '-t pandoc is a document format' \
    bash -c "$DUCKEYE -t pandoc -d '$TMP/d.parquet' 2>&1 >/dev/null"
no  '-t pandoc is refused under -d'         $DUCKEYE -t pandoc -d "$TMP/d.parquet"
# The other direction closes the loop the -o guard opens: a data format without -d
# advises -d rather than calling the format unknown.
has 'a data -t without -d advises -d' '-t csv is a data-table format' \
    bash -c "$DUCKEYE -t csv '$TMP/doc.md' 2>&1 >/dev/null"
no  '-t csv is refused on a document'       $DUCKEYE -t csv "$TMP/doc.md"
# .mode trash is a real DuckDB mode that emits NOTHING with exit 0, so accepting it
# would turn a typo into an empty result that looks like a successful query.
no  '-t trash is refused under -d'          $DUCKEYE -t trash -d "$TMP/d.parquet"
# -T takes -t: the outline's headings go through the same writers (duckeyefs spike,
# round 4: an agent told to add -t md everywhere spent a call on the old refusal).
has '-T -t md is a markdown outline'        $'## Alpha\n\n### Alpha Child' $DUCKEYE -t md -T "$TMP/doc.md"
no_leak '-T -t md has no body text'         'alpha body'  $DUCKEYE -T -t md "$TMP/doc.md"
has '-T -t text is the plain outline'       $'  Alpha\n    Alpha Child' $DUCKEYE -T -t text "$TMP/doc.md"
has '-T -t blocks is heading blocks'        '"element_type":"heading","content":"Beta"' $DUCKEYE -T -t blocks "$TMP/doc.md"
no_leak '-T -t blocks has only headings'    '"paragraph"' $DUCKEYE -T -t blocks "$TMP/doc.md"
no  '-T -t unparse is refused'              $DUCKEYE -T -t unparse "$TMP/doc.md"
has '-T -t md with no headings says so'     'no headings in' \
    bash -c "printf 'just text\n' >'$TMP/nohead.md'; $DUCKEYE -T -t md '$TMP/nohead.md' 2>&1"
no  '-t rejects an unknown format'          $DUCKEYE -t bogus "$TMP/doc.md"
has 'unknown -t format lists the valid ones' 'ansi, text, md, html, pandoc, blocks' \
    bash -c "$DUCKEYE -t bogus '$TMP/doc.md' 2>&1 >/dev/null"
has 'unknown -f format names -d'  'unknown format for -d' \
    bash -c "$DUCKEYE -d -f nonsense '$TMP/d.parquet' 2>&1 >/dev/null"
# -o composes with -s just as it does with -S
has '-t text with -s'    'widget'            $DUCKEYE -t text -s widget "$TMP/doc.md"
has '-t html with -s'    '<h'                $DUCKEYE -t html -s widget "$TMP/doc.md"

echo 'colour'
esc=$(printf '\033')
# the helpers strip SGR, so these check the raw bytes instead
nocolor() { [[ $("$@" 2>/dev/null </dev/null) != *"$esc"* ]]; }
ok  'piped output has no escapes'   nocolor $DUCKEYE "$TMP/doc.md"
no  '--color=always keeps them'     nocolor $DUCKEYE --color=always "$TMP/doc.md"
ok  '--color=never strips them'     nocolor $DUCKEYE --color=never --color=never "$TMP/doc.md"
ok  'NO_COLOR is honoured'          env NO_COLOR=1 $DUCKEYE "$TMP/doc.md"
# -p hands output to less -R, which renders escapes — so paging must keep them even
# though duckeye's own stdout is then a pipe rather than a tty
no  '-p keeps colour through less' \
    env DUCKEYE_PAGER=cat bash -c "$DUCKEYE -p '$TMP/doc.md' | grep -q '$esc' && exit 1 || exit 0"
no  '--color rejects a bad value'   $DUCKEYE --color=purple "$TMP/doc.md"
has 'stripping preserves content'   'alpha body' $DUCKEYE --color=never -S Alpha "$TMP/doc.md"
ok  'DUCKEYE_THEME=light runs'      env DUCKEYE_THEME=light $DUCKEYE -r -l 1 "$TMP/d.parquet"
ok  'DUCKEYE_THEME=dark runs'       env DUCKEYE_THEME=dark $DUCKEYE -r -l 1 "$TMP/d.parquet"
ok  'COLORFGBG dark detection'      env COLORFGBG="15;0" $DUCKEYE -r -l 1 "$TMP/d.parquet"
ok  'COLORFGBG light detection'     env COLORFGBG="0;15" $DUCKEYE -r -l 1 "$TMP/d.parquet"

echo 'raw'
has 'raw parquet'  'name_1' $DUCKEYE -r "$TMP/d.parquet"
has 'raw csv'      'name_1' $DUCKEYE -r "$TMP/d.csv"
printf 'name: test\nvalue: 42\n' >"$TMP/d.yaml"
has 'raw yaml'     'test'   $DUCKEYE -r "$TMP/d.yaml"
printf '[pkg]\nname = "test"\n' >"$TMP/d.toml"
has 'raw toml'     'test'   $DUCKEYE -r "$TMP/d.toml"
# XML reads as data through webbed's read_xml: a sitemap is one row per <url>.
# Before this, .xml fell through to DuckDB's replacement scan ("No extension found")
# and -f data:xml died with "unknown format for -d".
printf '<?xml version="1.0"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"><url><loc>https://a.example/x</loc></url><url><loc>https://a.example/y</loc></url></urlset>\n' >"$TMP/d.xml"
cp "$TMP/d.xml" "$TMP/d-xml.txt"
has 'raw xml: a sitemap, one row per url' 'https://a.example/y' $DUCKEYE -d -c loc "$TMP/d.xml"
has 'raw xml: -f data:xml names the reader' 'https://a.example/y' $DUCKEYE -f data:xml -c loc "$TMP/d-xml.txt"
has 'raw lines'    'line_number' $DUCKEYE -r -f lines -l 2 "$TMP/doc.md"
has 'raw git'      'commit_hash' $DUCKEYE -r -l 1 "$PWD/.git"
if command -v zip >/dev/null; then
  (cd "$TMP" && zip -q "$TMP/d.zip" d.yaml d.toml 2>/dev/null)
  has 'raw zip'    'd.yaml' $DUCKEYE -r "$TMP/d.zip"
fi
has 'where filters' 'name_7' $DUCKEYE -w 'score > 6' "$TMP/d.parquet"
if [[ $($DUCKEYE -w 'score > 6' "$TMP/d.parquet") == *'name_1'* ]]; then
  fail=$((fail+1)); echo '  FAIL where excludes non-matches'
else pass=$((pass+1)); echo '  ok   where excludes non-matches'; fi
has 'where with quotes' 'name_3' $DUCKEYE -w "name = 'name_3'" "$TMP/d.parquet"
ok  'limit'                      $DUCKEYE -r -l 2 "$TMP/d.parquet"
has 'raw reads a named parquet from stdin' 'name_1' \
    bash -c "$DUCKEYE -r -f parquet - <'$TMP/d.parquet'"
has 'raw reads a named csv from stdin'     'name_4' \
    bash -c "$DUCKEYE -f csv -w 'id > 3' - <'$TMP/d.csv'"
has 'summary with -z' 'null_percentage' $DUCKEYE -z "$TMP/d.parquet"
needs textplot has 'profile with -Z' 'distribution'    $DUCKEYE -Z "$TMP/d.parquet"
needs textplot has 'profile with -Z and -w' '33.3%'     $DUCKEYE -Z -w 'score > 6' "$TMP/d.parquet"
needs textplot has 'profile temporal date' 'created_date' $DUCKEYE -Z "$TMP/d.parquet"

# Piped data output is read by programs, not people, so it leaves the box behind.
# These assertions exist because the box->JSONL switch passed this entire suite
# unnoticed: every data test above matches a bare token like name_1 that appears in
# both formats, so nothing here could distinguish them. An assertion that cannot
# fail occupies the space where a real check belongs.
duckdb -c "COPY (SELECT 1 AS id, 'a'||chr(9)||'b' AS has_tab, 'l1'||chr(10)||'l2' AS has_nl)
           TO '$TMP/gnarly.csv';" >/dev/null 2>&1
has 'piped -r emits JSONL'        '{"id":' $DUCKEYE -r "$TMP/gnarly.csv"
# The TAB is the discriminator, not the newline: DuckDB's box mode already escapes an
# embedded newline as \n but emits an embedded tab RAW, so a '\n' assertion passes in
# both formats and proves nothing. Asserting the whole record is stronger still -- it
# pins structure, both escapes, and field order in one check that box cannot satisfy.
has 'piped -r escapes a tab'      '\t'     $DUCKEYE -r "$TMP/gnarly.csv"
has 'piped -r emits the exact record' \
    '{"id":1,"has_tab":"a\tb","has_nl":"l1\nl2"}' $DUCKEYE -r "$TMP/gnarly.csv"
# One record stays on one physical line. This is the whole reason for JSONL over
# TSV/CSV: .mode tabs emits the embedded tab and newline RAW and splits this single
# row across two lines, and CSV quotes them but still spans lines, so grep and
# wc -l miscount either way.
ok  'piped -r keeps a record on one line' \
    bash -c "[[ \$($DUCKEYE -r '$TMP/gnarly.csv' 2>/dev/null | wc -l) -eq 1 ]]"
has 'piped -z emits JSONL'        '{"'     $DUCKEYE -z "$TMP/d.parquet"
# -Z is textplot ANSI histograms and the picture IS the output, so it keeps the box
# on every path; as JSON it would be a table of bar-chart strings.
needs textplot has 'piped -Z stays visual'       '│'      $DUCKEYE -Z "$TMP/d.parquet"
# A pager means a person is reading, so -p keeps the box even though stdout is a pipe.
has '-p keeps the box'            '│'      env DUCKEYE_PAGER=cat $DUCKEYE -p -r "$TMP/d.parquet"

# -t names a DuckDB writer under a data mode, on either side of the tty test. These
# assert the FORMAT's own shape, not a bare token: every data assertion above matches
# something like name_1 that appears in every mode, so none of them can tell csv from
# box. That is the same gap the JSONL block above was written to close.
has '-t csv under -d'        'id,has_tab,has_nl'  $DUCKEYE -t csv -d "$TMP/gnarly.csv"
has '-t json under -d'       '[{'                 $DUCKEYE -t json -d "$TMP/d.csv"
has '-t md under -d'         '| id |'             $DUCKEYE -t md -d "$TMP/d.csv"
# DuckDB 2.0 enters "agent mode" by itself when AI_AGENT or CLAUDECODE is set and stdout
# is not a terminal, and that CHANGES the markdown writer: `| id:BIGINT | name:VARCHAR |`
# with an unaligned rule instead of `| id | name  |`. duckeye parses and emits duckdb's
# stdout as data, so its output must not depend on who is calling it. This pins that:
# the same command under both environments, compared byte for byte.
#
# It is asserted on `md` because markdown is the ONE writer that moves -- box, jsonlines,
# csv and json were measured byte-identical either way on v2.0.0 (2026-11-08). A general
# claim would be untestable; this is the case that broke.
#
# The assertion above it is what FAILED when an agent ran this suite while CI stayed
# green, because a GitHub runner sets neither variable. That asymmetry is the defect:
# the gate could not reach it.
ok  'agent mode does not change -t md under -d' \
    bash -c "[[ \"\$(AI_AGENT=test CLAUDECODE=1 $DUCKEYE -t md -d '$TMP/d.csv')\" == \"\$(env -u AI_AGENT -u CLAUDECODE $DUCKEYE -t md -d '$TMP/d.csv')\" ]]"
# The assertion above pins the DEFAULT. This one pins the OPT-IN, and the pair is the
# point: a change that silenced agent mode unconditionally would satisfy the default
# assertion and fail this one, so neither can quietly become the other.
#
# Gated on the DuckDB major, because agent mode arrived in 2.0. On 1.5.x setting
# DUCKEYE_AGENT changes nothing, so asserting the typed header would fail for a reason
# that is not duckeye's -- and a failure that blames the wrong component is worse than
# a skip that names the cause.
_ddb_major=$(duckdb -version 2>/dev/null | sed -n '1s/^v\([0-9]*\).*/\1/p')
[[ $_ddb_major =~ ^[0-9]+$ ]] || _ddb_major=0
if (( _ddb_major >= 2 )); then
  has 'DUCKEYE_AGENT opts into agent mode' '| id:' \
      env AI_AGENT=test DUCKEYE_AGENT=1 $DUCKEYE -t md -d "$TMP/d.csv"
else
  skipping 'DUCKEYE_AGENT opts into agent mode' "agent mode needs DuckDB 2.0+, found major $_ddb_major"
fi
has '-t box forces the box onto a pipe' '│'       $DUCKEYE -t box -d "$TMP/d.parquet"
has '-t jsonl under -d'      '{"id":'             $DUCKEYE -t jsonl -d "$TMP/d.csv"
# DuckDB has no `tsv` mode -- it spells that `tabs` -- but the -o migration guard
# advises `-t tsv`, so duckeye owns the alias or that advice is a dead end.
ok  '-t tsv is an alias for tabs' \
    bash -c "[[ \"\$($DUCKEYE -t tsv -d '$TMP/d.csv')\" == \"\$($DUCKEYE -t tabs -d '$TMP/d.csv')\" ]]"
# -Z keeps the box by default because the picture is the output, but an explicit -t is
# the user saying otherwise.
needs textplot has '-t csv overrides the -Z box' 'column,type' $DUCKEYE -t csv -Z "$TMP/d.parquet"

# --color decides ESCAPES, never which format the output is in. These two are the
# pipe-side halves of that: a program must not receive box drawing just because
# colour was forced on.
has '--color always keeps JSONL on a pipe' '{"id":' $DUCKEYE --color=always -d "$TMP/d.csv"
no_leak '--color always does not box a pipe' '│'    $DUCKEYE --color=always -d "$TMP/d.parquet"

# -o names a file, and a file is read by programs just as a pipe is, so data modes
# write JSONL to it rather than the box. Before this, -o was accepted and IGNORED in
# a data mode: the rows went to stdout and no file was created.
rm -f "$TMP/o.jsonl"
ok  '-d -o creates the file' \
    bash -c "$DUCKEYE -d -o '$TMP/o.jsonl' '$TMP/gnarly.csv' && [[ -s '$TMP/o.jsonl' ]]"
has '-d -o writes data, not the box' '{"id":1,"has_tab":"a\tb","has_nl":"l1\nl2"}' \
    bash -c "cat '$TMP/o.jsonl' 2>/dev/null"
no_leak '-d -o does not also print to stdout' '{"id":' \
    bash -c "$DUCKEYE -d -o '$TMP/o2.jsonl' '$TMP/gnarly.csv'"

# The TERMINAL side of the box/JSONL rule needs a pty: [[ -t 1 ]] is false under the
# command substitution every other assertion here runs through, so none of them can
# see the box-on-a-tty branch at all. util-linux and BSD/macOS spell script(1)
# differently; when neither works these SKIP, because a tty claim proven on a pipe is
# the vacuous green this suite keeps catching.
pty_kind=
if script -qec true /dev/null >/dev/null 2>&1; then pty_kind=linux
elif script -q /dev/null true >/dev/null 2>&1; then pty_kind=bsd; fi
pty_run() {
  case $pty_kind in
    linux) script -qec "$1" /dev/null ;;
    bsd)   script -q /dev/null bash -c "$1" ;;
    *)     return 97 ;;
  esac
}
pty_has() { local n=$1 pat=$2 cmd=$3 out
  if [[ -z $pty_kind ]]; then skipping "$n" 'no usable script(1) for a pty'; return; fi
  out=$(pty_run "$cmd" 2>/dev/null </dev/null | strip | tr -d '\r')
  if [[ $out == *"$pat"* ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (no match for %q)\n' "$n" "$pat"; fi; }
pty_has 'a terminal gets the box'           '│'      "$DUCKEYE -d '$TMP/d.parquet'"
pty_has '--color never keeps the box'       '│'      "$DUCKEYE --color=never -d '$TMP/d.parquet'"
pty_has 'NO_COLOR keeps the box'            '│'      "NO_COLOR=1 $DUCKEYE -d '$TMP/d.parquet'"
pty_has '-t csv beats the box on a tty'     'id,name' "$DUCKEYE -t csv -d '$TMP/d.csv'"
pty_has '-p still boxes under a pty'        '│'      "DUCKEYE_PAGER=cat $DUCKEYE -p -d '$TMP/d.parquet'"
# -o from a terminal must still write data: the file is the consumer, not the screen.
if [[ -n $pty_kind ]]; then
  rm -f "$TMP/o3.jsonl"
  pty_run "$DUCKEYE -d -o '$TMP/o3.jsonl' '$TMP/gnarly.csv'" >/dev/null 2>&1 </dev/null
  has '-o from a tty writes data, not the box' '{"id":1,' bash -c "cat '$TMP/o3.jsonl' 2>/dev/null"
else
  skipping '-o from a tty writes data, not the box' 'no usable script(1) for a pty'
fi
needs textplot has 'profile temporal span' 'days' $DUCKEYE -Z "$TMP/d.parquet"
needs textplot has 'profile list len' 'len' $DUCKEYE -Z "$TMP/d.parquet"
needs textplot has 'profile map entries' 'entries' $DUCKEYE -Z "$TMP/d.parquet"
# BLOB is bytes, so it profiles by size like a list profiles by length -- not as a
# category histogram over the escaped byte string, which is what the catch-all
# branch would otherwise do to it.
needs textplot has 'profile blob bytes' 'bytes min:' $DUCKEYE -Z "$TMP/d.parquet"
if lacks textplot; then skipping 'profile scales with terminal width' "textplot: LOAD fails on $ddb_ver"
else
w80=$(COLUMNS=80 $DUCKEYE -Z "$TMP/d.parquet" | wc -L)
w140=$(COLUMNS=140 $DUCKEYE -Z "$TMP/d.parquet" | wc -L)
if [[ $w80 -le $w140 ]]; then
  pass=$((pass+1)); echo '  ok   profile scales with terminal width'
else
  fail=$((fail+1)); echo "  FAIL profile width scaling: w80=$w80 > w140=$w140"
fi
fi
no  'raw stdin refuses to guess'           bash -c "$DUCKEYE -r - <'$TMP/d.parquet'"

echo 'data mode on documents (-d)'
# A document under -d gives its duck_blocks as ROWS. The prose path's by-path readers
# (read_markdown_blocks, read_html_blocks, the panduck family) are TABLE functions that
# already return one row per block -- prose wraps them in `list(b) AS blocks`, and data
# mode wants the same reader without that wrapper. So this adds no SQL, only routing.
#
# Before it, every document fell through to DuckDB's replacement scan, which has no
# reader for .md and died: `Binder Error: No extension found that is capable of reading
# the file`. MEASURED on origin/main before the change, for all four positive cases.
has 'doc -d markdown gives block rows'   'heading'        $DUCKEYE -d -t csv "$TMP/doc.md"
has 'doc -d markdown gives prose rows'   'paragraph'      $DUCKEYE -d -t csv "$TMP/doc.md"
has 'doc -d names the block columns'     'element_order'  $DUCKEYE -d -t csv "$TMP/doc.md"
has 'doc -d html gives block rows'       'paragraph'      $DUCKEYE -d -t csv "$TMP/doc.html"
# -w implies data mode, so it has to reach a document too and filter on block columns.
has 'doc -d filters on a block column'   'Alpha'          $DUCKEYE -w "element_type = 'heading'" -t csv "$TMP/doc.md"
no_leak 'doc -d filter drops prose rows' 'alpha body'     $DUCKEYE -w "element_type = 'heading'" -t csv "$TMP/doc.md"
# -n limits rows, and doc.md's first block is its title heading, so one row cannot be prose.
no_leak 'doc -d row limit applies'       'paragraph'      $DUCKEYE -d -n 1 -t csv "$TMP/doc.md"
# GUARDS, not fix detectors: both pass against the pre-change script as well. They pin the
# boundary -- that adding a document route to data mode leaves prose mode and -D alone.
has 'doc default render stays prose'     'alpha body'     $DUCKEYE -t text "$TMP/doc.md"
has 'doc -D forces prose on a document'  'alpha body'     $DUCKEYE -d -D -t text "$TMP/doc.md"

echo 'summary and profile on documents (-z, -Z)'
# All three data modes share one `from=` reader selection, so once -d routed documents
# the only thing keeping -z and -Z off them was a `mode == raw` guard. Teague lifted that
# deferral on 2026-11-13. These assert the two modes reach a document's duck_blocks:
# SUMMARIZE's own column names for -z, the profile's for -Z. MEASURED before the change:
# -z died with `Binder Error: No extension found ...` and -Z with `duckeye: failed to
# inspect columns for profiling`, on .md, .html, .docx and .ipynb alike.
has 'doc -z summarizes the blocks'       'element_order'  $DUCKEYE -z -t csv "$TMP/doc.md"
has 'doc -z names SUMMARIZE columns'     'approx_unique'  $DUCKEYE -z -t csv "$TMP/doc.md"
has 'doc -z html summarizes'             'element_order'  $DUCKEYE -z -t csv "$TMP/doc.html"
needs textplot has 'doc -Z profiles the blocks'         'null_pct'       $DUCKEYE -Z -t csv "$TMP/doc.md"
# attributes is MAP(VARCHAR, VARCHAR). A profile over a MAP column is the one thing here
# that could have needed new code; it does not -- the profile reports entry counts.
needs textplot has 'doc -Z handles the MAP column'      'attributes'     $DUCKEYE -Z -t csv "$TMP/doc.md"
# -D still wins: it undoes the implied -d, so a document renders as prose.
has 'doc -z -D is still prose'           'alpha body'     $DUCKEYE -z -D -t text "$TMP/doc.md"

echo 'pandoc formats'
if command -v pandoc >/dev/null; then
  printf 'Alpha\n=====\n\nintro text\n\nBeta\n----\n\nbeta body with widget\n' >"$TMP/t.rst"
  has 'rst renders'  'intro text'  $DUCKEYE "$TMP/t.rst"
  has 'rst toc'      'Beta'        $DUCKEYE -T "$TMP/t.rst"
  has 'rst section'  'beta body'   $DUCKEYE -S Beta "$TMP/t.rst"
  has 'rst search'   'beta body'   $DUCKEYE -s widget "$TMP/t.rst"
  pandoc "$TMP/t.rst" -t json >"$TMP/t.json" 2>/dev/null
  has 'pandoc ast json' 'Beta'     $DUCKEYE -T "$TMP/t.json"

  # One document carrying every construct that was silently mishandled, read twice:
  # natively as markdown, and through pandoc as rst. Same content, two readers.
  cat >"$TMP/rich.md" <<'RICH'
# Doc

- alpha item
- beta item

1. one item
2. two item

> quoted line here

| fruit | count |
|---|---|
| kumquat | 7 |
| **plum** | 3 |

Term one
:   First definition

![A caption](img.png)
RICH
  pandoc "$TMP/rich.md" -t rst -o "$TMP/rich.rst" 2>/dev/null

  # ---- pandoc-path fidelity, formerly a block of known-broken guards ----------
  # duck_block_utils shipped these fixes in the community build that replaced
  # 078a9b3; webbed's nested-list fix arrived in the same window. Everything below
  # was a guard reporting "known" and is now an ordinary assertion. Kept rather
  # than deleted: they are the cases that were silently wrong, so they are the ones
  # worth holding.
  #
  # Each pandoc-path assertion is paired with the same document read NATIVELY. The
  # pairing is what made the guards trustworthy while they were failing, and it is
  # what will localise a future regression to a reader rather than to the renderer.
  has 'md path list'       '• alpha item'     $DUCKEYE "$TMP/rich.md"
  has 'md path ordered'    '1. one item'      $DUCKEYE "$TMP/rich.md"
  has 'md path blockquote' 'quoted line here' $DUCKEYE "$TMP/rich.md"
  has 'md path table'      'kumquat │ 7'      $DUCKEYE "$TMP/rich.md"
  # a cell whose ONLY content is formatted -- the inline flattener used to empty it
  has 'md path table formatted cell' 'plum    │ 3' $DUCKEYE "$TMP/rich.md"

  # Containers arrive as encoding='json' holding raw Pandoc AST; decoding them is
  # the consumer's job. These four assert the consumer does it.
  has   'pandoc list keeps item text'  '• alpha item'    $DUCKEYE "$TMP/rich.rst"
  has   'pandoc ordered list numbers'  '1. one item'     $DUCKEYE "$TMP/rich.rst"
  has   'pandoc table renders'         'kumquat │ 7'     $DUCKEYE "$TMP/rich.rst"
  has   'pandoc table formatted cell'  'plum    │ 3'     $DUCKEYE "$TMP/rich.rst"
  has   'pandoc blockquote is prose'   'quoted line here' $DUCKEYE "$TMP/rich.rst"
  # the negative half: prose present is not the same as AST absent
  no_leak 'pandoc blockquote leaks ast' '{"t":"Para"'    $DUCKEYE "$TMP/rich.rst"
  no_leak 'to_text leaks ast tokens'    '{"t":"Str"'     $DUCKEYE -t text "$TMP/rich.rst"
  has   'to_text yields prose'          'alpha item'     $DUCKEYE -t text "$TMP/rich.rst"

  # DefinitionList and Figure were dropped outright on read. They now survive --
  # asserted on CONTENT rather than on layout, which is the property. The two paths
  # render them differently (a deflist becomes bullets via pandoc and "Term : def"
  # natively; a figure's caption is a separate line via pandoc), and pinning the
  # native layout would assert something that was never true of this path.
  has 'pandoc deflist term'       'Term one'          $DUCKEYE "$TMP/rich.rst"
  has 'pandoc deflist definition' 'First definition'  $DUCKEYE "$TMP/rich.rst"
  has 'pandoc figure caption'     'A caption'         $DUCKEYE "$TMP/rich.rst"

  # -t md and -t pandoc route through duck_blocks_to_pandoc_ast. A table with no
  # preserved pandoc_ast tuple -- i.e. every table a native reader produces -- was
  # exported as a JSON object where pandoc requires a list, and pandoc refused the
  # whole document.
  has 'md export survives a table' 'kumquat' $DUCKEYE -t md "$TMP/rich.md"

  # webbed's HTML reader emitted one extra top-level list PER NESTING LEVEL with
  # cumulatively fused text: at depth 3, ["L1L2L3"] ["L2L3"] ["L3"], so the deepest
  # item rendered three times. Depth 3 rather than 2 on purpose -- two top-level
  # lists is also what a document with two ordinary lists produces, so a depth-2
  # count is satisfiable by innocent input.
  has     'html flat list'         '• alpha' $DUCKEYE "$TMP/flat.html"
  no_leak 'html nested list fuses' 'L1L2L3'  $DUCKEYE "$TMP/nest.html"
  # occurrences, not lines: grep -c would count the same defect rendered on one
  # line as 1 and pass with it fully present
  n=$($DUCKEYE "$TMP/nest.html" 2>/dev/null | strip | grep -o 'L3' | wc -l)
  if (( n == 1 )); then pass=$((pass+1)); printf '  ok   %s\n' 'html nested list keeps one L3'
  else fail=$((fail+1)); printf '  FAIL %s (L3 x%d)\n' 'html nested list keeps one L3' "$n"; fi

  # pandoc cannot infer these two from the extension; .mediawiki in particular
  # fails quietly (warns, falls back to markdown, exits 0), so duckeye names the
  # reader explicitly. Regression guard for that.
  printf '= Guide =\n\nintro\n\n== Usage ==\n\nusage body\n' >"$TMP/w.mediawiki"
  has 'mediawiki reader named' 'Usage'      $DUCKEYE -T "$TMP/w.mediawiki"
  has 'mediawiki section'      'usage body' $DUCKEYE -S Usage "$TMP/w.mediawiki"

  # docx/epub/odt — generated from the markdown fixture
  pandoc "$TMP/doc.md" -o "$TMP/doc.docx" 2>/dev/null
  pandoc "$TMP/doc.md" -o "$TMP/doc.epub" --metadata title=Test 2>/dev/null
  pandoc "$TMP/doc.md" -o "$TMP/doc.odt"  2>/dev/null

  has 'docx renders'    'alpha body'    $DUCKEYE "$TMP/doc.docx"
  has 'docx toc'        'Alpha'         $DUCKEYE -T "$TMP/doc.docx"
  has 'docx section'    'child body'    $DUCKEYE -S Alpha "$TMP/doc.docx"
  has 'docx search'     'widget'        $DUCKEYE -s widget "$TMP/doc.docx"

  has 'epub renders'    'alpha body'    $DUCKEYE "$TMP/doc.epub"
  has 'epub toc'        'Alpha'         $DUCKEYE -T "$TMP/doc.epub"
  has 'epub section'    'beta body'     $DUCKEYE -S Beta "$TMP/doc.epub"

  has 'odt renders'     'alpha body'    $DUCKEYE "$TMP/doc.odt"
  has 'odt toc'         'Alpha'         $DUCKEYE -T "$TMP/doc.odt"

  # -t md drops Word and LibreOffice paragraph styles (the duckeyefs spike): no
  # `::: {.first-paragraph}` divs, no `{.heading-1}` on headings. -t blocks keeps them.
  for _st in docx odt; do
    no_leak "$_st -t md has no style divs"       ':::'          $DUCKEYE -t md "$TMP/doc.$_st"
    no_leak "$_st -t md has no style classes"    '{.'           $DUCKEYE -t md "$TMP/doc.$_st"
    has     "$_st -t md keeps the text"          'alpha body'   $DUCKEYE -t md "$TMP/doc.$_st"
    no_leak "$_st -S -t md has no style classes" '{.'           $DUCKEYE -S Alpha -t md "$TMP/doc.$_st"
  done
  has 'docx -t blocks keeps the style class'     '"class":'     $DUCKEYE -t blocks "$TMP/doc.docx"

  # LaTeX
  cat >"$TMP/doc.tex" <<'LATEX'
\documentclass{article}
\begin{document}
\section{Alpha}
alpha body
\subsection{Alpha Child}
child body with widget
\section{Beta}
beta body
\end{document}
LATEX
  has 'tex renders'     'alpha body'    $DUCKEYE "$TMP/doc.tex"
  has 'tex toc'         'Alpha'         $DUCKEYE -T "$TMP/doc.tex"
  has 'tex section'     'child body'    $DUCKEYE -S Alpha "$TMP/doc.tex"

  # Org-mode
  cat >"$TMP/doc.org" <<'ORG'
* Alpha

alpha body

** Alpha Child

child body with widget

* Beta

beta body
ORG
  has 'org renders'     'alpha body'    $DUCKEYE "$TMP/doc.org"
  has 'org toc'         'Alpha'         $DUCKEYE -T "$TMP/doc.org"
  has 'org section'     'beta body'     $DUCKEYE -S Beta "$TMP/doc.org"

  # Jupyter notebook
  pandoc "$TMP/doc.md" -o "$TMP/doc.ipynb" 2>/dev/null
  has 'ipynb renders'   'alpha body'    $DUCKEYE "$TMP/doc.ipynb"
  has 'ipynb toc'       'Alpha'         $DUCKEYE -T "$TMP/doc.ipynb"

  # No man page assertions. Man support was removed entirely, so `.man` and `.1`-`.9`
  # are unsupported extensions now and the refusal below is what pins that.
else
  skipping 'pandoc formats' 'pandoc not installed'
fi

echo 'pdf'
needs pdf has 'pdf renders'           'First PDF Page'   $DUCKEYE "$TMP/doc.pdf"
needs pdf has 'pdf search'            'beta body'        $DUCKEYE -s 'beta body' "$TMP/doc.pdf"
needs pdf has 'pdf page range'        'Second PDF Page'  $DUCKEYE -P 2 "$TMP/doc.pdf"
needs pdf has 'pdf page range 1-2'    'First PDF Page'   $DUCKEYE -P 1-2 "$TMP/doc.pdf"
# Pages are a separate axis from the heading outline. A page_break is a marker --
# an hr with a number, not a section -- so -t must NOT list pages. duckeye used to
# synthesise "## Page N" as a real markdown heading, which put physical pagination
# into the semantic outline: -t reported "Page 1, Page 2" as though an author had
# written them, and -S would slice on one. Asserted as an absence, because that is
# what regressing back to headings would look like.
needs pdf no_leak 'pdf pages stay out of the toc'  'Page 1' $DUCKEYE -P 1-2 -t "$TMP/doc.pdf"
needs pdf has     'pdf page marker renders'        'page 1' $DUCKEYE -P 1-2 "$TMP/doc.pdf"
# markers appear without -P too: the page axis is not conditional on a flag about
# ranges, which is what it used to be
needs pdf has     'pdf page marker without -P'     'page 2' $DUCKEYE "$TMP/doc.pdf"
# -P pushes down into read_pdf rather than slicing after the fact, so the pages
# outside the range are never read at all
needs pdf no_leak 'pdf page range excludes others' 'First PDF Page' $DUCKEYE -P 2 "$TMP/doc.pdf"
needs pdf has 'pdf raw'               'First PDF Page'   $DUCKEYE -r "$TMP/doc.pdf"
needs pdf has 'pdf -t text'           'alpha body'       $DUCKEYE -t text "$TMP/doc.pdf"
no  'pdf invalid page range'                   $DUCKEYE -P abc "$TMP/doc.pdf"

# Many pages, run repeatedly: the failure this guards was a RATE, not a verdict.
# Rendering 40 pages aborted 3 times in 5 at v0.17.0 because each page is parsed
# separately and cmark's global registration is not thread-safe. One pass would
# have passed more often than not.
needs pdf ok  'pdf many pages renders'   $DUCKEYE -t text "$TMP/many.pdf"
needs pdf has 'pdf many pages last page' 'kumquat40' $DUCKEYE -t text "$TMP/many.pdf"

# fixtures/multiline.pdf wraps one sentence across three lines with a HYPHENATED break
# ("contin-" / "ues"). pdftotext keeps both the lines and the hyphen; duckeye must give
# one paragraph with a space at the soft break and no hyphen at the hard one.
needs pdf has     'pdf joins a hyphenated line break'    'continues onto a third line' $DUCKEYE -t text fixtures/multiline.pdf
needs pdf has     'pdf joins wrapped lines with a space' 'over the lazy dog'           $DUCKEYE -t text fixtures/multiline.pdf
needs pdf no_leak 'pdf leaves no hyphen at the break'    'contin-'                     $DUCKEYE -t text fixtures/multiline.pdf

# Every PDF duckeye produced used to FAIL duck_block_utils' own validator: the
# page_break marker had a NULL level and shared its element_order with the next block.
# Asserted on one page and on the generated two-page PDF, since the order collision
# happens once per page and a one-page file shows it only once.
blocks_valid() {  # FILE -> "true"/"false" from duck_blocks_validate over duckeye -t blocks
  local j; j=$(mktemp)
  $DUCKEYE -t blocks "$1" 2>/dev/null >"$j"
  duckdb -noheader -list -c "LOAD duck_block_utils; SELECT (duck_blocks_validate(from_json(content, '[{\"kind\":\"VARCHAR\",\"element_type\":\"VARCHAR\",\"content\":\"VARCHAR\",\"level\":\"INTEGER\",\"encoding\":\"VARCHAR\",\"attributes\":\"MAP(VARCHAR,VARCHAR)\",\"element_order\":\"INTEGER\"}]'))).valid FROM read_text('$j');" 2>/dev/null
  rm -f "$j"
}
needs pdf has 'pdf blocks pass the spec validator (1 page)'  'true' blocks_valid fixtures/multiline.pdf
needs pdf has 'pdf blocks pass the spec validator (2 pages)' 'true' blocks_valid "$TMP/doc.pdf"
if lacks pdf; then skipping 'pdf many pages is stable over 5 runs' "pdf: LOAD fails on $ddb_ver"
else
f=0; for _ in 1 2 3 4 5; do $DUCKEYE -t text "$TMP/many.pdf" >/dev/null 2>&1 || f=$((f+1)); done
if (( f == 0 )); then pass=$((pass+1)); echo '  ok   pdf many pages is stable over 5 runs'
else fail=$((fail+1)); printf '  FAIL %s (%d/5 failed)\n' 'pdf many pages is stable over 5 runs' "$f"; fi
fi

# The message a user gets when either extension cannot LOAD. A duckdb shim refuses those
# two LOADs and passes everything else on, so these run on every DuckDB.
mkdir -p "$TMP/noext"
cat >"$TMP/noext/duckdb" <<SHIM
#!/usr/bin/env bash
for a in "\$@"; do case \$a in *'LOAD pdf'*|*'LOAD textplot'*|*'LOAD dmb'*) printf 'IO Error: Extension not found\\n\\nCandidate extensions: "md"\\n' >&2; exit 1 ;; esac; done
exec '$(command -v duckdb)' "\$@"
SHIM
chmod +x "$TMP/noext/duckdb"
missing_line() { printf 'duckeye: extension %s did not load on this DuckDB (%s)' "$1" "$ddb_ver"; }
init_hint='  run `duckeye --init` to install extensions or see why one cannot be installed'
# The line, then DuckDB's own reason cut to one line, then what to do about it.
missing_msg() { printf '%s\n  IO Error: Extension not found\n%s' "$(missing_line "$1")" "$init_hint"; }
says_only 'missing pdf: a document says so, exit 2' 2 "$(missing_msg pdf)" \
    env PATH="$TMP/noext:$PATH" $DUCKEYE "$TMP/doc.pdf"
says_only 'missing pdf: -d says so, exit 2' 2 "$(missing_msg pdf)" \
    env PATH="$TMP/noext:$PATH" $DUCKEYE -d "$TMP/doc.pdf"
says_only 'missing dmb: --sheet says so, exit 2' 2 "$(missing_msg dmb)" \
    env PATH="$TMP/noext:$PATH" $DUCKEYE --sheet "$TMP/prune.dcs" "$TMP/sheet.md"
says_only 'missing textplot: -Z says so, exit 2' 2 "$(missing_msg textplot)" \
    env PATH="$TMP/noext:$PATH" $DUCKEYE -Z "$TMP/d.parquet"
# No shim: a HOME with nothing installed is the ordinary way to lack textplot, and the
# reason is DuckDB's own, so only its shape is asserted.
mkdir -p "$TMP/freshhome"
_run env HOME="$TMP/freshhome" $DUCKEYE -Z "$TMP/d.parquet"
if (( _rc == 2 )) && [[ -z $_out && $_err == "$(missing_line textplot)"$'\n  '*Error:*$'\n'"$init_hint" &&
      $(grep -c '' <<<"$_err") == 3 ]]; then
  pass=$((pass+1)); printf '  ok   %s\n' 'fresh HOME: -Z gives the reason and the --init hint'
else
  fail=$((fail+1)); printf '  FAIL %s (rc %s, stderr %q)\n' 'fresh HOME: -Z gives the reason and the --init hint' "$_rc" "${_err:0:300}"
fi

echo 'code AST (sitting_duck)'
cat >"$TMP/test_code.py" <<'PY'
class Service:
    def execute(self, task: str) -> bool:
        return True

    def cancel(self) -> None:
        pass
PY
has 'python renders'   'Service'        $DUCKEYE "$TMP/test_code.py"
has 'python toc'       'execute'        $DUCKEYE -T "$TMP/test_code.py"

# DuckDB's .mode jsonlines prints an EXTENSION-DEFINED type's label UNQUOTED at the top
# level, so sitting_duck's SEMANTIC_TYPE made every AST row invalid JSON -- 6425 of 6425
# lines. Parquet/CSV/git rows were unaffected, which is why nothing else caught it.
#
# These live HERE, after test_code.py exists. Placed earlier they ran against a missing
# file, and the validity check PASSED ON EMPTY INPUT -- zero lines parsed is zero
# failures. It must therefore assert it actually saw rows; a check that cannot fail is
# worse than no check, because it occupies the place where a real one belongs.
gated sitting_duck ok 'piped -r on code emits valid JSON' \
    bash -c "$DUCKEYE -r '$TMP/test_code.py' 2>/dev/null | python3 -c \
      'import sys,json
n=0
for l in sys.stdin:
    l=l.strip()
    if l:
        json.loads(l); n+=1
assert n > 0, \"no rows -- vacuous pass\"'"
# The cast must keep the LABEL. to_json() would also be valid JSON but renders this as
# 252, which is worse than the box output it replaced. Assert parseability AND label
# separately: a bare \'DEFINITION_MODULE\' match passes on the broken output too, since
# the label is present either way -- just unquoted.
has 'piped -r on code keeps the enum label' '"semantic_type":"DEFINITION_MODULE"' \
    $DUCKEYE -r "$TMP/test_code.py"
# stderr must stay clean: the first cut of this fix used `local` outside a function and
# tripped `set -u` on every non-AST source, invisible because the check that "passed"
# had 2>/dev/null on it.
no_leak 'data modes keep stderr clean' 'line ' \
    bash -c "$DUCKEYE -r '$TMP/d.parquet' 2>&1 >/dev/null"
has 'python section'   'return True'    $DUCKEYE -S execute "$TMP/test_code.py"
has 'python search'    'execute'        $DUCKEYE -s task "$TMP/test_code.py"
has 'python -t md'     'Service'        $DUCKEYE -t md "$TMP/test_code.py"

# duckeye#14: the code view rendered sitting_duck's ast_to_blocks, a DEFINITIONS outline.
# Imports, conditionals and calls vanished -- a shell hook rendered as its variable
# assignments alone, its `if ... grep -qE` logic gone. A reader that hides the logic is
# worse than cat, so agents left duckeye for it. The view must show what the file says.
cat >"$TMP/test_stmts.py" <<'PY'
import sys

def f(a):
    return a

if __name__ == "__main__":
    if len(sys.argv) > 1:
        print(f(sys.argv))
PY
cat >"$TMP/test_stmts.sh" <<'SH'
#!/bin/bash
OPS="commit|push"
if echo "$1" | grep -qE "^git ($OPS)"; then
  echo warn >&2
fi
exit 0
SH
has 'code view keeps imports'        'import sys'          $DUCKEYE -t text "$TMP/test_stmts.py"
has 'code view keeps conditionals'   'if __name__'         $DUCKEYE -t text "$TMP/test_stmts.py"
has 'shell view keeps conditionals'  'grep -qE'            $DUCKEYE -t text "$TMP/test_stmts.sh"
has 'shell view keeps commands'      'exit 0'              $DUCKEYE -t text "$TMP/test_stmts.sh"
has 'code view keeps definitions'    'def f(a)'            $DUCKEYE -t text "$TMP/test_stmts.py"
# -Q on a statement selected the nodes and then rendered nothing: the same outline
# filter, applied after the selection.
has '-Q renders a selected statement' 'grep -qE'           $DUCKEYE -Q if_statement -t text "$TMP/test_stmts.sh"
# The inner `if` is selected too, inside the outer one. Print it once, not twice.
ok  '-Q prints a nested match once' \
    bash -c "[[ \$($DUCKEYE -Q if_statement -t text '$TMP/test_stmts.py' | grep -c 'len(sys.argv)') == 1 ]]"

cat >"$TMP/test_code.rs" <<'RS'
pub struct Worker {
    pub id: u64,
}

impl Worker {
    pub fn process(&self) -> bool {
        true
    }
}
RS
has 'rust renders'     'Worker'         $DUCKEYE "$TMP/test_code.rs"
has 'rust toc'         'process'        $DUCKEYE -T "$TMP/test_code.rs"
# On code each outline line ends with the lines its definition spans, as the
# duckeyefs mount's outline does; the spike's Go agent fell back to awk without them.
has 'rust toc has line ranges'   $'Worker: struct  L1-3\n  id  L2\nWorker: impl  L5-9\n  process(self: &self) -> bool  L6-8' \
    $DUCKEYE -T "$TMP/test_code.rs"
has 'rust toc --json has lines'  '"start_line":6,"end_line":8' $DUCKEYE -T --json "$TMP/test_code.rs"
has 'rust toc -t md has lines'   '## process(self: &self) -> bool  L6-8' $DUCKEYE -T -t md "$TMP/test_code.rs"
has 'a copied toc line feeds -S' 'true' $DUCKEYE -S 'process(self: &self) -> bool  L6-8' "$TMP/test_code.rs"
no_leak 'md toc has no line ranges' '  L' $DUCKEYE -T "$TMP/doc.md"
# A document's --json keeps its old keys: the app's toc_sql matches it byte for byte.
no_leak 'md toc --json has no line keys' 'start_line' $DUCKEYE -T --json "$TMP/doc.md"
has 'rust section'     'true'           $DUCKEYE -S process "$TMP/test_code.rs"
has 'shebang sniffing' 'Worker'         bash -c "printf '#!/usr/bin/env python3\nclass Worker:\n    pass\n' | $DUCKEYE -T -"
has 'python raw AST with peek' 'def execute' $DUCKEYE -r -w "name = 'execute'" "$TMP/test_code.py"
has 'python -Q selector'       'execute'        $DUCKEYE -Q '.func#execute' "$TMP/test_code.py"
has 'python -Q -t md'          'execute'        $DUCKEYE -Q '.func#execute' -t md "$TMP/test_code.py"
has 'python raw -Q selector'   'function_definition' $DUCKEYE -r -Q '.func#execute' "$TMP/test_code.py"
has 'script -f ast -T'         'usage()'        $DUCKEYE -f ast -T "$PWD/duckeye"
has 'script bare -t'           'usage()'        $DUCKEYE -T "$PWD/duckeye"
has 'script -S section'        'die()'          $DUCKEYE -S die "$PWD/duckeye"
has 'code glob toc'            'execute'        $DUCKEYE -T "$TMP/*.py"
has 'code glob -Q'             'execute'        $DUCKEYE -Q '.func#execute' "$TMP/*.py"
has 'code glob -f ast'         'execute'        $DUCKEYE -f ast -T "$TMP/test_code.*"

# #14, second half: line numbers. An agent told to read with duckeye fell back to the
# Read tool because nothing here could say WHICH line it was looking at, so these pin
# file line numbers -- what an Edit or Read call needs -- not positions in the output.
# The -Q text is cut as whole source lines: read_ast's peek starts at the node's
# column, so the first line lost its indentation while the body kept it (#14 bug).
# duckeye builds the plain view and STATEMENT matches itself, so those are asserted.
has 'code -Q statement keeps its indent' '        return True' \
    $DUCKEYE -Q 'return_statement' -t text "$TMP/test_code.py"
has 'line numbers: plain code view'  $'     2\t    def execute' \
    $DUCKEYE -n -t text "$TMP/test_code.py"
has 'line numbers: -Q statement'     $'     3\t        return True' \
    $DUCKEYE -n -Q 'return_statement' -t text "$TMP/test_code.py"
has 'line numbers: --number long form' $'     2\t    def execute' \
    $DUCKEYE --number -t text "$TMP/test_code.py"
no_leak 'line numbers are off by default' $'     2\t' \
    $DUCKEYE -t text "$TMP/test_code.py"
# The position travels in the block, so --json and -t blocks can cite it with no flag.
has 'code -Q statement carries start_line' '"start_line":"3"' \
    $DUCKEYE -Q 'return_statement' -t blocks "$TMP/test_code.py"
has 'code view carries start_line'     '"start_line":"1"' \
    $DUCKEYE -t blocks "$TMP/test_code.py"
# DEFINITIONS (-Q .func, -S/-s/-T on code) come from sitting_duck's ast_to_blocks_from
# and ast_to_blocks_list. Since sitting_duck v1.19.0 their blocks carry start_line and
# end_line, so -n numbers a definition by its file lines. -S cuts whole source lines.
# -Q passes the file's root row to ast_to_blocks_from along with the matches, so the
# body is cut as whole lines and its first line keeps its indent.
has 'definition -Q keeps the first line indent' '    def execute(self' \
    $DUCKEYE -Q '.func#execute' -t text "$TMP/test_code.py"
has 'line numbers: definition -Q'  $'     5\t    def cancel' \
    $DUCKEYE -n -Q '.func#cancel' -t text "$TMP/test_code.py"
# A definition's doc comments and decorators sit BESIDE it in the syntax tree, so its
# own lines cut them off: -s and -Q on a Rust const printed no `///` docs (the duckeyefs
# spike). -Q also passes the comment and annotation rows, and sitting_duck's outline
# starts the body at them. Before that sitting_duck change these report "known".
printf '/// The largest buffer.\npub const MAX_BUF: usize = 4096;\n\n/// Parse it.\n#[inline]\npub fn parse(s: &str) -> u32 {\n    s.parse().unwrap()\n}\n' > "$TMP/docs.rs"
if [[ $(duckdb -noheader -list -s "LOAD sitting_duck; SELECT count(*) FROM ast_to_blocks('$TMP/docs.rs') WHERE block.element_type = 'code' AND block.content LIKE '///%';" 2>/dev/null | tail -1) == 2 ]]; then
  check=has
else
  check=broken
fi
cause=sitting_duck
$check '-Q on a Rust const keeps its doc comment' '/// The largest buffer.' \
    $DUCKEYE -Q '.var#MAX_BUF' -t text "$TMP/docs.rs"
$check '-s on a Rust const keeps its doc comment' '/// The largest buffer.' \
    $DUCKEYE -s MAX_BUF -t text "$TMP/docs.rs"
$check '-Q on a Rust fn keeps its docs and attribute' $'/// Parse it.\n#[inline]' \
    $DUCKEYE -Q '.func#parse' -t text "$TMP/docs.rs"
cause=unattributed
# -Q on YAML and JSON (#24). Both reach the data path, which has no selector engine, so
# the selector used to be SILENTLY IGNORED: the whole document, exit 0. They route through
# sitting_duck like code: each match prints as its source lines, so a key prints with its
# value. A selector that matches nothing exits 1, as -Q does on code.
printf 'strength: 42\nname: alpha\nnested:\n  strength: 7\n' > "$TMP/g.yaml"
printf '{\n  "strength": 42,\n  "name": "alpha",\n  "nested": {\n    "strength": 7\n  }\n}\n' > "$TMP/g.json"
for _f in yaml json; do
  gated sitting_duck has "-Q '#strength' on $_f finds the top-level key and value" '42' \
      $DUCKEYE -Q '#strength' "$TMP/g.$_f"
  gated sitting_duck has "-Q '#strength' on $_f finds the nested key and value" '7' \
      $DUCKEYE -Q '#strength' "$TMP/g.$_f"
  gated sitting_duck no_leak "-Q '#strength' on $_f drops the other keys" 'alpha' \
      $DUCKEYE -Q '#strength' "$TMP/g.$_f"
  gated sitting_duck refuses1 "-Q on $_f that matches nothing exits 1" \
      $DUCKEYE -Q '#nomatch' "$TMP/g.$_f"
done
# Each match prints ITS OWN key and value, once (#54). sitting_duck's read_ast gives a pair
# start_line and end_line only -- no column, no byte offset -- so a line cut printed a whole
# one-line document once per match, and a nested match printed its siblings. peek := 'full'
# is the pair's own source text, so that is what prints.
exact() { local n=$1 want=$2 m; shift 2
  _run "$@"
  local out; out=$(printf '%s' "$_out" | strip)
  if [[ $out == "$want" ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  elif m=$(missing_ext "$_err$_out"); then skipping "$n" "$m unavailable"
  else fail=$((fail+1)); printf '  FAIL %s (got %q)\n' "$n" "$out"; fi; }
printf '{"strength":42,"name":"alpha","nested":{"strength":7}}\n' > "$TMP/g1.json"
printf '{strength: 42, name: alpha, nested: {strength: 7}}\n' > "$TMP/g1.yaml"
gated sitting_duck exact "-Q '#strength' on one-line json prints each pair once" \
    $'"strength":42\n\n"strength":7' $DUCKEYE -Q '#strength' -t text "$TMP/g1.json"
gated sitting_duck exact "-Q '#strength' on multi-line json prints the pair, not its line" \
    $'"strength": 42\n\n"strength": 7' $DUCKEYE -Q '#strength' -t text "$TMP/g.json"
gated sitting_duck exact "-Q '#strength' on one-line yaml prints each pair once" \
    $'strength: 42\n\nstrength: 7' $DUCKEYE -Q '#strength' -t text "$TMP/g1.yaml"
gated sitting_duck exact "-Q '#nested' on multi-line json prints the whole pair once" \
    $'"nested": {\n    "strength": 7\n  }' $DUCKEYE -Q '#nested' -t text "$TMP/g.json"
if sd_at_least 1.19.0; then
cause=unattributed
has 'line numbers: -S on code'    $'     6\t        pass' \
    $DUCKEYE -n -S cancel -t text "$TMP/test_code.py"
has 'definition block carries start_line' '"start_line":"5"' \
    $DUCKEYE -Q '.func#cancel' -t blocks "$TMP/test_code.py"
# -n on a definition numbers it by FILE line, not from 1. Line 6 is the body's second
# line, so this holds while the first-line indent guard above is still "known".
has '-n on definitions numbers by file line' $'     6\t        pass' \
    $DUCKEYE -n -Q '.func#cancel' -t text "$TMP/test_code.py"
else
# Before v1.19.0 a definition block has no start_line. -n must then REFUSE: numbering
# from 1 would print wrong file lines. This refusal is the only guard on that path.
broken 'line numbers: -S on code'     $'     6\t        pass' \
    $DUCKEYE -n -S cancel -t text "$TMP/test_code.py"
broken 'definition block carries start_line' '"start_line":"5"' \
    $DUCKEYE -Q '.func#cancel' -t blocks "$TMP/test_code.py"
cause=unattributed
dies_with '-n on definitions refuses until sitting_duck' 'line numbers' \
    $DUCKEYE -n -Q '.func#cancel' -t text "$TMP/test_code.py"
fi
# A whole code file is viewed through sitting_duck's ast_to_blocks style 'source' (v1.20.0):
# every byte of the file, cut into whole-line code blocks, with a heading for each
# definition. Before v1.20.0 that style is an error, and duckeye falls back to today's
# one code block. duckeye has no probe run: it reads the version in the extension
# file's footer, and on a 'source' error reruns with today's view. The suite PROBES the
# feature here, not the version string (a local build reports its commit, not v1.20.0).
printf 'x = 1\n' > "$TMP/src_probe.py"
sd_source=
duckdb -c "LOAD sitting_duck; SELECT count(*) FROM ast_to_blocks_list('$TMP/src_probe.py', style := 'source');" \
  >/dev/null 2>&1 && sd_source=1
printf 'note: sitting_duck style source %s\n' "$([[ -n $sd_source ]] && echo available || echo 'unavailable (source tests skip)')"
# srctrip FILE -> "bytes=<same|DIFF> headings=<yes|no>" for `duckeye -t blocks FILE`: the code
# blocks joined in order against the file's bytes, and whether any heading block is there.
srctrip() {
  local j=$TMP/.srctrip.json
  $DUCKEYE -t blocks "$1" >"$j" || return
  duckdb -noheader -list -c "
    WITH a AS (SELECT content::JSON AS j FROM read_text('$j')),
    b AS (SELECT i, a.j->(i::INTEGER) AS x FROM a, range(json_array_length(a.j)::BIGINT) t(i))
    SELECT printf('bytes=%s headings=%s',
      CASE WHEN coalesce(string_agg(x->>'content', '' ORDER BY i) FILTER (WHERE x->>'element_type' = 'code'), '')
              = (SELECT content FROM read_text('$1')) THEN 'same' ELSE 'DIFF' END,
      CASE WHEN count(*) FILTER (WHERE x->>'element_type' = 'heading') > 0 THEN 'yes' ELSE 'no' END) FROM b"
}
printf '#!/usr/bin/env python3\nimport os\n\n# helper\ndef f(x):\n    return x\n\nclass C:\n    def m(self):\n        pass\n\nprint(f(1))\n' > "$TMP/src.py"
printf '// lib\nuse std::fmt;\n\nstruct P { x: i32 }\n\nfn main() {\n    println!("{}", 1);\n}\n' > "$TMP/src.rs"
printf '#!/bin/sh\n# say hi\ngreet() {\n  echo hi\n}\ngreet\n' > "$TMP/src_script"
: > "$TMP/src_empty.py"
# srccnt ARGS... runs duckeye ARGS with a duckdb wrapper first on PATH. The wrapper
# counts the duckdb processes duckeye starts ($TMP/srccnt.log, one line each) and keeps
# their arguments ($TMP/srccnt.args). It returns duckeye's exit code.
mkdir -p "$TMP/srccnt"
printf '#!/bin/sh\necho x >>"$SRCCNT_LOG"\nprintf "%%s\\n" "$@" >>"$SRCCNT_LOG.args"\nexec "$SRCCNT_REAL" "$@"\n' >"$TMP/srccnt/duckdb"
chmod +x "$TMP/srccnt/duckdb"
srccnt() {
  : >"$TMP/srccnt.log"; : >"$TMP/srccnt.log.args"
  env PATH="$TMP/srccnt:$PATH" SRCCNT_REAL="$(command -v duckdb)" SRCCNT_LOG="$TMP/srccnt.log" \
    $DUCKEYE "$@" >/dev/null 2>&1
  local rc=$?; cp "$TMP/srccnt.log.args" "$TMP/srccnt.args"; return $rc
}
# cnt_is N NAME: the last srccnt started N duckdb processes.
cnt_is() {
  local n; n=$(wc -l <"$TMP/srccnt.log")
  if (( n == $1 )); then pass=$((pass+1)); printf '  ok   %s\n' "$2"
  else fail=$((fail+1)); printf '  FAIL %s (%s processes)\n' "$2" "$n"; fi
}
if [[ -n $sd_source ]]; then
  for _f in src.py src.rs src_script; do
    has "source view of $_f: every byte, with headings" 'bytes=same headings=yes' srctrip "$TMP/$_f"
  done
  has 'source view keeps file line numbers for -n' $'     5\tdef f(x):' $DUCKEYE -n -t text "$TMP/src.py"
  has 'source view prints the definition heading'  $'\n# f(x) {start_line="5" end_line="6"}\n' $DUCKEYE -t md "$TMP/src.py"
  has '-T on code stays the outline'               'm(self)' $DUCKEYE -T "$TMP/src.py"
  # A ' in the file name: duckeye escapes it for SQL, and the file still gets 'source'.
  cp "$TMP/src.py" "$TMP/src'q.py"
  has "source view of a file with ' in its name" $'\n# f(x) {start_line="5" end_line="6"}\n' $DUCKEYE -t md "$TMP/src'q.py"
  # No probe: a whole-file view is one duckdb process, as at 958cc410.
  srccnt -t text "$TMP/src.py"
  cnt_is 1 'source view runs one duckdb process'
  # One parse: style 'source' reads the file itself, so no read_ast table beside it.
  _n=$(grep -c 'read_ast(' "$TMP/srccnt.args")
  if (( _n == 0 )); then pass=$((pass+1)); printf '  ok   %s\n' 'source view parses the file once (no read_ast)'
  else fail=$((fail+1)); printf '  FAIL %s (%s read_ast lines)\n' 'source view parses the file once (no read_ast)' "$_n"; fi
  # Ctrl-C during the 'source' view: duckeye stops duckdb and its own subshells, waits
  # for them, and exits 130 with no output and no rerun. The stub duckdb ignores SIGINT
  # in the 'source' run, as a long parse does, so only duckeye can stop it.
  mkdir -p "$TMP/cint"
  printf '#!/usr/bin/env bash\necho "$$" >>"$CINT_LOG"\ncase "$*" in *"style := '"'source'"'"*) trap "" INT; exec sleep 30 ;; esac\nexec "$CINT_REAL" "$@"\n' >"$TMP/cint/duckdb"
  chmod +x "$TMP/cint/duckdb"
  : >"$TMP/cint.log"
  # A background job of a script starts with SIGINT ignored, and an ignored signal
  # cannot be trapped: --default-signal gives duckeye the SIGINT a terminal gives it.
  env --default-signal=INT PATH="$TMP/cint:$PATH" CINT_REAL="$(command -v duckdb)" CINT_LOG="$TMP/cint.log" \
    setsid $DUCKEYE -t text "$TMP/src.py" >"$TMP/cint.out" 2>"$TMP/cint.err" &
  _pid=$!
  for _i in $(seq 100); do [[ -s $TMP/cint.log ]] && break; sleep 0.1; done
  _pg=$(ps -o pgid= -p "$_pid" | tr -d ' ')
  kill -INT -- "-$_pg"
  sleep 2
  _left=$(pgrep -g "$_pg" | wc -l)
  if kill -0 "$_pid" 2>/dev/null; then _rc=running; else wait "$_pid"; _rc=$?; fi
  _starts=$(wc -l <"$TMP/cint.log")
  if [[ $_left == 0 && $_rc == 130 && ! -s $TMP/cint.out && $_starts == 1 ]]; then
    pass=$((pass+1)); printf '  ok   %s\n' 'Ctrl-C on the source view stops duckdb, exits 130'
  else fail=$((fail+1))
    printf '  FAIL %s (left=%s rc=%s stdout=%s starts=%s)\n' 'Ctrl-C on the source view stops duckdb, exits 130' \
      "$_left" "$_rc" "$(wc -c <"$TMP/cint.out")" "$_starts"
  fi
  kill -KILL -- "-$_pg" 2>/dev/null; wait "$_pid" 2>/dev/null
else
  skipping 'Ctrl-C on the source view stops duckdb, exits 130' 'no style source'
  for _f in src.py src.rs src_script; do skipping "source view of $_f: every byte, with headings" 'no style source'; done
  skipping 'source view keeps file line numbers for -n' 'no style source'
  skipping 'source view prints the definition heading'  'no style source'
  skipping '-T on code stays the outline'               'no style source'
  skipping "source view of a file with ' in its name"   'no style source'
  skipping 'source view runs one duckdb process'        'no style source'
  # The fallback: today's single code block, every byte, and no style error leaks out.
  has     'no style source: the view falls back, every byte' 'bytes=same' srctrip "$TMP/src.py"
  ok      'no style source: the text view exits 0' $DUCKEYE -t text "$TMP/src.py"
  # A release that reports a version before v1.20.0 is not asked for 'source': no
  # failed run first, so the view is one duckdb process.
  srccnt -t text "$TMP/src.py"
  cnt_is 1 'no style source: a whole-file view runs one duckdb process'
fi
# Both builds: sd_before_source, which reads sitting_duck's version from the extension
# file's metadata footer, says "before v1.20.0" only for a readable footer whose version
# is v1.N.x with N < 20 (or v0.x), in every file found. A missing, short or unreadable
# file, a local build's commit, v1.20.0 or a future v2.x all read as "may have
# 'source'": the view tries it, with the narrowed rerun, and never fails for it.
eval "$(sed -n '/^sd_before_source() {/,/^}/p' "$SCRIPT")"
sdfoot() { # sdfoot DIR VERSION: a fake sitting_duck file whose footer holds VERSION
  mkdir -p "$1/.duckdb/extensions/v2.0.1/linux_amd64"
  python3 -c 'import sys
f = [b""] * 8; f[3] = b"CPP"; f[4] = sys.argv[2].encode(); f[5] = b"v2.0.1"; f[6] = b"linux_amd64"; f[7] = b"4"
open(sys.argv[1], "wb").write(b"\x7fELF" + b"\0" * 64 + b"".join(x.ljust(32, b"\0") for x in f) + b"\0" * 256)' \
    "$1/.duckdb/extensions/v2.0.1/linux_amd64/sitting_duck.duckdb_extension" "$2"
}
_sdf() { # _sdf NAME WANT(yes|no) DIR
  local got=no; HOME=$3 sd_before_source && got=yes
  if [[ $got == "$2" ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$1"
  else fail=$((fail+1)); printf '  FAIL %s (said %s)\n' "$1" "$got"; fi
}
sdfoot "$TMP/sdf/old" v1.19.0;      _sdf 'footer v1.19.0 reads as before source' yes "$TMP/sdf/old"
sdfoot "$TMP/sdf/new" v1.20.0;      _sdf 'footer v1.20.0 tries source'          no  "$TMP/sdf/new"
sdfoot "$TMP/sdf/commit" 4661c044f8; _sdf 'footer with a commit tries source'   no  "$TMP/sdf/commit"
sdfoot "$TMP/sdf/v2" v2.1.0;        _sdf 'footer v2.x tries source'             no  "$TMP/sdf/v2"
mkdir -p "$TMP/sdf/none";           _sdf 'no extension file tries source'       no  "$TMP/sdf/none"
mkdir -p "$TMP/sdf/short/.duckdb/extensions/v2.0.1/linux_amd64"
printf 'short' >"$TMP/sdf/short/.duckdb/extensions/v2.0.1/linux_amd64/sitting_duck.duckdb_extension"
_sdf 'a file too short for a footer tries source' no "$TMP/sdf/short"
sdfoot "$TMP/sdf/mixed" v1.19.0; mkdir -p "$TMP/sdf/mixed/.duckdb/extensions/v2.1.0/linux_amd64"
cp "$TMP/sdf/commit/.duckdb/extensions/v2.0.1/linux_amd64/sitting_duck.duckdb_extension" "$TMP/sdf/mixed/.duckdb/extensions/v2.1.0/linux_amd64/"
_sdf 'v1.19.0 beside a commit build tries source' no "$TMP/sdf/mixed"
if (( $(id -u) != 0 )); then
  sdfoot "$TMP/sdf/unread" v1.19.0; chmod 000 "$TMP/sdf/unread/.duckdb/extensions/v2.0.1/linux_amd64/sitting_duck.duckdb_extension"
  _sdf 'an unreadable file tries source' no "$TMP/sdf/unread"
  chmod 644 "$TMP/sdf/unread/.duckdb/extensions/v2.0.1/linux_amd64/sitting_duck.duckdb_extension"
else skipping 'an unreadable file tries source' 'root reads any file'; fi
# cap with a NUL in the child's stderr: the status must still read as a number, and a
# failed child must not read as success (review F5, probe nul-stderr).
_capnul() {
  eval "$(sed -n '/^cap() {/,/^}/p' "$SCRIPT")"
  cap sh -c "printf e1 >&2; printf 'x\\0y' >&2; printf out; exit $1" 2>/dev/null
  printf 'rc=%s\n' "$cap_rc"
}
_r=$(_capnul 3)
if [[ $_r =~ ^rc=[0-9]+$ && $_r != rc=0 ]]; then pass=$((pass+1)); printf '  ok   %s\n' 'cap: NUL in stderr, a failed child stays a failure'
else fail=$((fail+1)); printf '  FAIL %s (%s)\n' 'cap: NUL in stderr, a failed child stays a failure' "$_r"; fi
_r=$(_capnul 0)
if [[ $_r =~ ^rc=[0-9]+$ ]]; then pass=$((pass+1)); printf '  ok   %s\n' 'cap: NUL in stderr, the status is a number'
else fail=$((fail+1)); printf '  FAIL %s (%s)\n' 'cap: NUL in stderr, the status is a number' "$_r"; fi
# The status must not come from the stream the child writes to: NUL then digits in its
# stderr read as the status (rc 3 read as 0; review F5, remainder).
_r=$(eval "$(sed -n '/^cap() {/,/^}/p' "$SCRIPT")"; cap sh -c 'printf "e\0000" >&2; exit 3' 2>/dev/null; printf 'rc=%s' "$cap_rc")
if [[ $_r == rc=3 ]]; then pass=$((pass+1)); printf '  ok   %s\n' 'cap: NUL and digits in stderr do not change the status'
else fail=$((fail+1)); printf '  FAIL %s (%s)\n' 'cap: NUL and digits in stderr do not change the status' "$_r"; fi
# Both builds: a real error in a whole-file view is not retried (one duckdb process,
# a non-zero exit), as at 958cc410.
srccnt -f ast:nosuchlang -t text "$TMP/src.py"; _rc=$?
cnt_is 1 '-f ast:nosuchlang runs one duckdb process'
if (( _rc != 0 )); then pass=$((pass+1)); printf '  ok   %s\n' '-f ast:nosuchlang exits non-zero'
else fail=$((fail+1)); printf '  FAIL %s (rc 0)\n' '-f ast:nosuchlang exits non-zero'; fi
# Both builds: Ctrl-C during the first run stops duckeye. duckdb exits 1, with no
# message, on SIGINT (measured), so the stand-in below does the same; it blocks the
# first run until the SIGINT comes, then exits 1 (3 if none comes in 20 s). It is
# Python because a job started with & here begins with SIGINT ignored, and sh cannot
# trap a signal ignored on entry; duckdb, like Python, sets its own handler.
# No rerun, a non-zero exit, no output.
mkdir -p "$TMP/srcint"
printf '#!/bin/sh\necho x >>"$SRCCNT_LOG"\nif [ ! -e "$SRCINT_READY" ]; then\n  exec python3 -c "import signal,sys,time; signal.signal(signal.SIGINT, lambda *a: sys.exit(1)); open(sys.argv[1], \\"w\\").close(); time.sleep(20); sys.exit(3)" "$SRCINT_READY"\nfi\nexec "$SRCCNT_REAL" "$@"\n' >"$TMP/srcint/duckdb"
chmod +x "$TMP/srcint/duckdb"
: >"$TMP/srccnt.log"; rm -f "$TMP/srcint.ready"
env PATH="$TMP/srcint:$PATH" SRCCNT_REAL="$(command -v duckdb)" SRCCNT_LOG="$TMP/srccnt.log" \
  SRCINT_READY="$TMP/srcint.ready" setsid $DUCKEYE -t text "$TMP/src.py" >"$TMP/srcint.out" 2>/dev/null &
_p=$!
for _i in $(seq 1 250); do [[ -e $TMP/srcint.ready ]] && break; sleep 0.02; done
kill -INT -- -"$_p" 2>/dev/null; wait "$_p"; _rc=$?
_n=$(wc -l <"$TMP/srccnt.log")
if [[ -e $TMP/srcint.ready ]] && (( _rc != 0 && _n == 1 )) && [[ ! -s $TMP/srcint.out ]]; then
  pass=$((pass+1)); printf '  ok   %s\n' 'Ctrl-C on a whole-file view stops: no rerun, non-zero exit'
else
  fail=$((fail+1)); printf '  FAIL %s (rc %s, %s processes, %s B out)\n' 'Ctrl-C on a whole-file view stops: no rerun, non-zero exit' "$_rc" "$_n" "$(wc -c <"$TMP/srcint.out")"
fi
# Both builds: an empty code file renders with no error, as at 958cc410.
has 'empty code file renders with no error' 'bytes=same headings=no' srctrip "$TMP/src_empty.py"
# Both builds: a code file that is not UTF-8 renders as at 958cc410 ('?' for the bad
# byte, exit 0). Style 'source' alone fails on it with DuckDB's decode error.
printf 'x = "caf\xe9"\ndef g():\n    pass\n' > "$TMP/src_latin1.py"
has 'non-UTF-8 code file renders with no error' 'def g():' $DUCKEYE -t text "$TMP/src_latin1.py"
# Both builds: a code point above U+10FFFF passes iconv but fails style 'source' with
# "Failure in decode". Any file 'source' cannot read renders as at 958cc410.
printf 'x = "\xf4\x90\x80\x80"\ndef c():\n    pass\n' > "$TMP/src_above.py"
has 'code point above U+10FFFF renders its text' 'def c():' $DUCKEYE -t text "$TMP/src_above.py"
ok  'code point above U+10FFFF exits 0'          $DUCKEYE -t text "$TMP/src_above.py"
# No temp directory for a run that needs no temp file (Teague, 2026-12-04: "nothing
# should require a temporary directory"). TMPDIR names a folder that does not exist,
# or one that cannot be written: a run on a file must work all the same, because it
# must not try to create anything there. Each case covers one former $tmp use: the
# output buffer, the 'source' error capture and its rerun, the sniff head and its
# error capture, and the empty-result report.
_nt_missing=$TMP/no-such-tmpdir
mkdir -p "$TMP/ro-tmpdir"; chmod 555 "$TMP/ro-tmpdir"
printf '# Sniffed Head\n\nbody text\n' > "$TMP/noext_doc"
has 'no temp dir: code file view, TMPDIR missing'        'def c():'        env TMPDIR="$_nt_missing" $DUCKEYE -t text "$TMP/src_above.py"
has 'no temp dir: code file view, TMPDIR read-only'      'def g():'        env TMPDIR="$TMP/ro-tmpdir" $DUCKEYE -t text "$TMP/src_latin1.py"
has 'no temp dir: markdown view, TMPDIR missing'         'Alpha'           env TMPDIR="$_nt_missing" $DUCKEYE "$TMP/doc.md"
# panduck 0.15.0 sniffs no plain markdown by its bytes (panduck_sniff_format gives NULL
# with no MIME type), so -f md is the way to put a file with no .md suffix on that route.
has 'no temp dir: no-extension file named with -f md, TMPDIR missing' 'Sniffed Head' env TMPDIR="$_nt_missing" $DUCKEYE -f md "$TMP/noext_doc"
# -f md on a file with no .md suffix reads the text, not the path. It must give the
# same output as the same file named .md for the data modes too (review F7: -x, -E and
# -d -Q exited 64 because the content reader was not seen as a document reader).
printf '# T\n\n| a | b |\n|---|---|\n| 1 | 2 |\n' > "$TMP/onetbl_noext"
cp "$TMP/onetbl_noext" "$TMP/onetbl.md"
_same_md() { # NAME ARGS...: same output and status on onetbl_noext (-f md) and onetbl.md
  local n=$1 a b ra rb; shift
  a=$($DUCKEYE "$@" -f md "$TMP/onetbl_noext" 2>&1); ra=$?
  b=$($DUCKEYE "$@" "$TMP/onetbl.md" 2>&1); rb=$?
  if (( ra == 0 && rb == 0 )) && [[ -n $a && $a == "$b" ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s vs %s; %q)\n' "$n" "$ra" "$rb" "${a:0:80}"; fi
}
_same_md 'no-suffix -f md: -x equals the .md file' -x -t csv
_same_md 'no-suffix -f md: -E table:1 equals the .md file' -E table:1 -t csv
_same_md 'no-suffix -f md: -d -Q equals the .md file' -d -Q table -t csv
# read_csv takes a file by any name, so -f csv on a no-suffix file needs no symlink.
printf 'ka,kb\nv1,v2\n' > "$TMP/noext_csv"
has 'no temp dir: no-extension file named with -f csv, TMPDIR missing' 'v1' env TMPDIR="$_nt_missing" $DUCKEYE -f csv "$TMP/noext_csv"
# The same for every reader that takes a file by any name (read_html_blocks, and DuckDB's
# own read_csv, read_json, read_parquet): -f FMT on a no-suffix file makes no symlink (#65 review, 5y).
printf '<html><body><h1>Hhead</h1><p>htmlval1</p></body></html>' > "$TMP/noext_html"
printf 'ta\tb\ntsvval1\t2\n' > "$TMP/noext_tsv"
printf '[{"a":"jsonval1"}]' > "$TMP/noext_json"
printf '{"a":"jsonlval1"}\n{"a":"jsonlval2"}\n' > "$TMP/noext_jsonl"
duckdb -c "COPY (SELECT 'pqval1' AS a) TO '$TMP/noext_pq' (FORMAT parquet)" >/dev/null 2>&1
has 'no temp dir: no-extension file named with -f html, TMPDIR missing'    'htmlval1' env TMPDIR="$_nt_missing" $DUCKEYE -t text -f html "$TMP/noext_html"
has 'no temp dir: no-extension file named with -f tsv, TMPDIR missing'     'tsvval1'  env TMPDIR="$_nt_missing" $DUCKEYE -f tsv "$TMP/noext_tsv"
has 'no temp dir: no-extension file named with -f json, TMPDIR missing'    'jsonval1' env TMPDIR="$_nt_missing" $DUCKEYE -f json "$TMP/noext_json"
has 'no temp dir: no-extension file named with -f jsonl, TMPDIR missing'   'jsonlval2' env TMPDIR="$_nt_missing" $DUCKEYE -f jsonl "$TMP/noext_jsonl"
has 'no temp dir: no-extension file named with -f parquet, TMPDIR missing' 'pqval1'   env TMPDIR="$_nt_missing" $DUCKEYE -f parquet "$TMP/noext_pq"
# panduck's doc_reader takes the registry name as `format`, so a no-suffix file named with
# -f needs no symlink for these (panduck 0.15.0; item 11). pandoc and dblocks are not here.
if command -v pandoc >/dev/null 2>&1; then
  printf '# Alphaword\n\nbody text\n' > "$TMP/nt_src.md"
  for _nt_f in docx odt epub org tex rtf textile mediawiki rst ipynb; do
    _nt_w=$_nt_f; [[ $_nt_f == tex ]] && _nt_w=latex
    pandoc "$TMP/nt_src.md" -t "$_nt_w" -o "$TMP/noext_$_nt_f" 2>/dev/null || { skipping "no temp dir: -f $_nt_f" "pandoc cannot write $_nt_w"; continue; }
    has "no temp dir: no-extension file named with -f $_nt_f, TMPDIR missing" 'Alphaword' env TMPDIR="$_nt_missing" $DUCKEYE -t text -f "$_nt_f" "$TMP/noext_$_nt_f"
  done
else
  skipping 'no temp dir: -f docx, odt, epub, ... on a no-suffix file' 'pandoc is not installed (it makes the fixtures)'
fi
dies_with 'no temp dir: empty result still reported'     'no section matching' env TMPDIR="$_nt_missing" $DUCKEYE -S zzz_no_such_section "$TMP/doc.md"
# Stdin CODE still spools to a temp file: sitting_duck's style 'source' re-reads the
# file from disk (measured on v1.20.0: "style 'source' re-reads the file"), and zip
# documents need a seekable file. Until sitting_duck reads 'source' from the rows,
# the stdin view keeps its temp folder and must leave nothing behind.
mkdir -p "$TMP/count-tmpdir"
_nt_out=$(printf 'def k():\n    return 1\n' | env TMPDIR="$TMP/count-tmpdir" $DUCKEYE -f py -t text - 2>&1)
if [[ $_nt_out == *'def k():'* && -z $(ls -A "$TMP/count-tmpdir") ]]; then
  pass=$((pass+1)); printf '  ok   %s\n' 'stdin code view works and leaves no temp files'
else
  fail=$((fail+1)); printf '  FAIL %s (out %q, left %q)\n' 'stdin code view works and leaves no temp files' "${_nt_out:0:120}" "$(ls -A "$TMP/count-tmpdir")"
fi
chmod 755 "$TMP/ro-tmpdir"
# -n USED to be the row limit. Reading `-n 5` as "number lines, file 5" would fail far
# from the cause, so a bare number after -n refuses and names the new flag.
dies_with 'old -n N names -l'  'use -l' $DUCKEYE -r -n 2 "$TMP/test_code.py"
# HTML, DOCX, ODT and EPUB have no source lines to cite, so -n numbers their blocks
# (D14): each text block starts with its place in the whole document. Markdown and text
# files are numbered by line: see the D14 section.
has '-n numbers HTML blocks'          '¶1 Head'     $DUCKEYE -n "$TMP/doc.html"
has '-n -S keeps whole-doc numbers'   '¶3 Sub'      $DUCKEYE -n -S sub "$TMP/doc.html"
if [[ -f $TMP/z.docx ]]; then
  has '-n numbers DOCX blocks'        '¶1 '         $DUCKEYE -n "$TMP/z.docx"
  _run $DUCKEYE -n -t md "$TMP/z.docx"
  if (( _rc == 0 )) && [[ $_out == *'¶1 '* && $_out != *'block='* ]]; then
    pass=$((pass+1)); printf '  ok   %s\n' '-n -t md on DOCX leaves no block attribute'
  else
    fail=$((fail+1)); printf '  FAIL %s (rc %s, out %q)\n' '-n -t md on DOCX leaves no block attribute' "$_rc" "${_out:0:160}"
  fi
else
  skipping '-n on DOCX' 'needs pandoc'
fi

echo 'code & document intelligence'
has 'find ASTCSS mock'            'execute'        env DUCKEYE_MOCK_ASTCSS='.func#execute' $DUCKEYE --find "find execute function" "$TMP/test_code.py"
has 'find -F short flag'          'execute'        env DUCKEYE_MOCK_ASTCSS='.func#execute' $DUCKEYE -F "find execute function" "$TMP/test_code.py"
has 'find with dialect'           'execute'        env DUCKEYE_MOCK_ASTCSS='.func#execute' $DUCKEYE --find "find execute function" --dialect python "$TMP/test_code.py"
# Both --find transport failures, asserted on the MESSAGE. `no` passed on either of these
# while duckeye was crashing with `unbound variable` instead of refusing.
# A fake HOME and no key variables: no real or exported key is read or sent to the port.
mkdir -p "$TMP/nokeyhome"; ln -s "$HOME/.duckdb" "$TMP/nokeyhome/.duckdb"
dies_with 'find offline refuses legibly'   'could not connect to LLM daemon' env -u DUCKEYE_MOCK_ASTCSS -u DUCKEYE_LLM_KEY -u DUCKEYE_API_KEY HOME="$TMP/nokeyhome" DUCKEYE_LLM_ENDPOINT=http://127.0.0.1:59999 $DUCKEYE --find "find something" "$TMP/test_code.py"
# With no endpoint set, -F asks localhost:11434, which a developer's machine may serve.
# Measured here: with the env cleared, this box reached a real LLM and rendered a result
# instead of refusing. The default port is tested below, through a curl wrapper.
has 'find on document'            'Alpha'          env DUCKEYE_MOCK_ASTCSS='h2' $DUCKEYE --find "find h2 headings" "$TMP/doc.md"
# -F checks its selector before it renders. A selector error goes back to the model once; a
# selector that matches nothing exits 1 in every output mode; the selector used is on stderr.
# A mock with two lines answers the first call with line 1 and the retry with line 2.
gated sitting_duck has 'find retries once after a selector error'  'execute'  env DUCKEYE_MOCK_ASTCSS=$'.func[\n.func#execute' $DUCKEYE -F "find execute function" "$TMP/test_code.py"
gated sitting_duck dies_with 'find gives up after the retry fails'  'ast_select'  env DUCKEYE_MOCK_ASTCSS=$'.func[\n.class[' $DUCKEYE -F "find execute function" "$TMP/test_code.py"
gated sitting_duck refuses1 'find no match exits 1 under -d'        env DUCKEYE_MOCK_ASTCSS='.func#nomatch' $DUCKEYE -F "find nothing" -d "$TMP/test_code.py"
gated sitting_duck refuses1 'find no match exits 1 under -t md'     env DUCKEYE_MOCK_ASTCSS='.func#nomatch' $DUCKEYE -F "find nothing" -t md "$TMP/test_code.py"
gated sitting_duck refuses1 'find no match exits 1 under -t blocks' env DUCKEYE_MOCK_ASTCSS='.func#nomatch' $DUCKEYE -F "find nothing" -t blocks "$TMP/test_code.py"
gated sitting_duck dies_with 'find no match says what matched nothing' "matched nothing" env DUCKEYE_MOCK_ASTCSS='.func#nomatch' $DUCKEYE -F "find nothing" "$TMP/test_code.py"
gated sitting_duck dies_with 'find prints the selector on a miss'    "selector: .func#nomatch" env DUCKEYE_MOCK_ASTCSS='.func#nomatch' $DUCKEYE -F "find nothing" "$TMP/test_code.py"
find_says_selector() { local n=$1 want=$2; shift 2
  _run "$@"
  if [[ $_err == *"selector: $want"* ]] && (( _rc == 0 )); then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s, stderr %q)\n' "$n" "$_rc" "${_err:0:160}"; fi; }
gated sitting_duck find_says_selector 'find prints the selector on a hit (code)' '.func#execute' env DUCKEYE_MOCK_ASTCSS='.func#execute' $DUCKEYE -F "find execute function" "$TMP/test_code.py"
find_says_selector 'find prints the selector on a hit (document)' 'h2' env DUCKEYE_MOCK_ASTCSS='h2' $DUCKEYE -F "find h2 headings" "$TMP/doc.md"
# These six go through -Q, so they need sitting_duck -- but when it is absent, -Q yields
# nothing and duckeye reports "no candidates available to rank" instead of DuckDB's
# error, which missing_ext cannot see. Hence explicit gating. The no_leak one is why it
# matters: an absent 'cancel' in EMPTY output scored a pass while nothing was ranked.
gated sitting_duck has 'find combined with rank'     'execute'        env DUCKEYE_MOCK_ASTCSS='.func' DUCKEYE_MOCK_RERANK='[{"index": 0, "relevance_score": 0.95}, {"index": 1, "relevance_score": 0.30}]' $DUCKEYE -F "find all functions" -R "executes task" "$TMP/test_code.py"
gated sitting_duck has 'rank filters candidates'     'execute'        env DUCKEYE_MOCK_RERANK='[{"index": 0, "relevance_score": 0.95}, {"index": 1, "relevance_score": 0.30}]' $DUCKEYE -Q '.func' -R "executes task" "$TMP/test_code.py"
gated sitting_duck no_leak 'rank threshold drops low scores' 'cancel' env DUCKEYE_MOCK_RERANK='[{"index": 0, "relevance_score": 0.95}, {"index": 1, "relevance_score": 0.30}]' $DUCKEYE -Q '.func' -R "executes task" "$TMP/test_code.py"
gated sitting_duck has 'rank threshold override'     'cancel'         env DUCKEYE_MOCK_RERANK='[{"index": 0, "relevance_score": 0.95}, {"index": 1, "relevance_score": 0.30}]' $DUCKEYE -Q '.func' -R "executes task" --threshold 0.20 "$TMP/test_code.py"
gated sitting_duck has 'rank top-k limits'           'execute'        env DUCKEYE_MOCK_RERANK='[{"index": 0, "relevance_score": 0.95}, {"index": 1, "relevance_score": 0.85}]' $DUCKEYE -Q '.func' -R "executes task" --top-k 1 "$TMP/test_code.py"
gated sitting_duck has 'rank --json output'          '"score":0.95'   env DUCKEYE_MOCK_RERANK='[{"index": 0, "relevance_score": 0.95}, {"index": 1, "relevance_score": 0.30}]' $DUCKEYE -Q '.func' -R "executes task" --json "$TMP/test_code.py"
has 'rank document prose'         'Alpha'          env DUCKEYE_MOCK_RERANK='[{"index": 0, "relevance_score": 0.20}, {"index": 2, "relevance_score": 0.92}]' $DUCKEYE -R "alpha details" "$TMP/doc.md"
# A local stub for the HTTP paths of -R. It answers EVERY request 404 with a JSON body
# ({"detail":"Not Found"}, as FastAPI-style servers send for a route they lack), and
# records "METHOD PATH" per request in http404.log, so a test can see which shape was
# sent.
cat >"$TMP/http404.py" <<'PYEOF'
import http.server, sys
log = sys.argv[1]
class H(http.server.BaseHTTPRequestHandler):
    def _404(self):
        with open(log, "a") as f: f.write(f"{self.command} {self.path}\n")
        body = b'{"detail":"Not Found"}'
        self.send_response(404); self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
    do_GET = do_POST = _404
    def log_message(self, *a): pass
s = http.server.HTTPServer(("127.0.0.1", 0), H)
print(s.server_address[1], flush=True)
s.serve_forever()
PYEOF
: >"$TMP/http404.log"
python3 -I "$TMP/http404.py" "$TMP/http404.log" >"$TMP/http404.port" 2>"$TMP/http404.err" &
_httpd=$!
for _i in $(seq 1 25); do [[ -s $TMP/http404.port ]] && break; sleep 0.2; done
_port=$(<"$TMP/http404.port")
# http_code PORT TARGET -- the status a stub on 127.0.0.1:PORT answers for GET TARGET.
# bash's /dev/tcp, not curl: -F and -R need no curl, so neither do their tests.
http_code() { local c; exec 3<>"/dev/tcp/127.0.0.1/$1" || return 1
  printf 'GET %s HTTP/1.0\r\nHost: stub\r\n\r\n' "$2" >&3
  read -r _ c _ <&3; exec 3<&-; printf '%s' "$c"; }
# The tests below prove nothing unless the stub runs: with no server, the request gets
# no answer and -R dies with the same "reranker" message for the wrong reason.
_stub_up=
[[ -n $_port && $(http_code "$_port" /v1/rerank 2>/dev/null) == 404 ]] && _stub_up=1
: >"$TMP/http404.log"
stubbed() { local n=$1 h=$2; shift 2
  if [[ -n $_stub_up ]]; then "$h" "$n" "$@"
  else fail=$((fail+1)); printf '  FAIL %s (the 404 stub did not start: %s)\n' "$n" "$(head -c 200 "$TMP/http404.err")"; fi; }
# reqs ENV... CMD... -- run CMD, then print the requests the stub saw.
reqs() { : >"$TMP/http404.log"; env "$@" >/dev/null 2>&1; cat "$TMP/http404.log"; }
_ep="http://127.0.0.1:$_port"

# An endpoint that ANSWERS with an HTTP error must fail -R, not rank its error body.
# curl -s wrote the error body to the response file, so the "could not connect" check
# passed, and -R exited 0 printing only NULL. http_post does not fail on a 4xx or 5xx:
# it returns the status, so duckeye must check it.
stubbed 'rank refuses an endpoint that answers an HTTP error' dies_with 'reranker' \
    env DUCKEYE_LLM_KEY=dummy DUCKEYE_RERANK_ENDPOINT="$_ep" \
    $DUCKEYE -R "alpha details" "$TMP/doc.md"
stubbed 'rank refuses a /v1 endpoint that answers an HTTP error' dies_with 'reranker' \
    env DUCKEYE_RERANK_ENDPOINT="$_ep/v1" $DUCKEYE -R "alpha details" "$TMP/doc.md"
stubbed 'find refuses an endpoint that answers an HTTP error' dies_with 'could not connect to LLM daemon' \
    env -u DUCKEYE_MOCK_ASTCSS DUCKEYE_LLM_ENDPOINT="$_ep" $DUCKEYE -F "level two headings" "$TMP/doc.md"
stubbed 'find refuses a /v1 endpoint that answers an HTTP error' dies_with 'could not connect to LLM daemon' \
    env -u DUCKEYE_MOCK_ASTCSS DUCKEYE_LLM_ENDPOINT="$_ep/v1" $DUCKEYE -F "level two headings" "$TMP/doc.md"
kill "$_httpd" 2>/dev/null; wait "$_httpd" 2>/dev/null
# A stub LLM server: TCP, or a Unix socket to plant at an old default path. It answers
# POST /v1/chat/completions with the selector h2, POST /v1/rerank with a score for each
# of the first three documents, every other request 404, and records
# "METHOD PATH auth=<Authorization or none> host=<Host>" per request.
# Over TCP it is also the HTTP PROXY for every case (http_proxy/https_proxy), so no case
# touches a real port or host, the default ports included. A proxied request names the
# whole URL; the log keeps only its path. An https:// URL arrives as
# "CONNECT host:443", which the stub refuses: the key inside TLS is not visible to it.
# With KG_SCAN_KEY set, it reads every /proc/*/cmdline WHILE it holds each request, and
# logs "argv-leak METHOD PATH" if one holds the key: `ps` shows an argv to every local
# user. It also logs "env-leak METHOD PATH" if the /proc/*/environ of a duckdb process
# holds the key. Each request body goes to LOG.body, as "json=ok BODY" or "json=bad BODY".
cat >"$TMP/llmsock.py" <<'PYEOF'
import http.server, json, os, socketserver, sys, urllib.parse
sock, log = sys.argv[1], sys.argv[2]
scan = os.environ.get("KG_SCAN_KEY", "").encode()
def argv_has_key():
    me = str(os.getpid())
    for p in os.listdir("/proc"):
        if not p.isdigit() or p == me: continue
        try:
            with open(f"/proc/{p}/cmdline", "rb") as f:
                if scan in f.read(): return True
        except OSError: pass
    return False
# A process whose argv[0] is duckdb and whose environment holds the key. The caller's
# own shell may export the key; the duckdb child that sends the request must not hold it.
def duckdb_env_has_key():
    for p in os.listdir("/proc"):
        if not p.isdigit(): continue
        try:
            with open(f"/proc/{p}/cmdline", "rb") as f:
                if os.path.basename(f.read().split(b"\0")[0]) != b"duckdb": continue
            with open(f"/proc/{p}/environ", "rb") as f:
                if scan in f.read(): return True
        except OSError: pass
    return False
class H(http.server.BaseHTTPRequestHandler):
    def _any(self):
        n = 0 if self.command == "CONNECT" else int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(n)
        leak = bool(scan) and argv_has_key()
        envleak = bool(scan) and duckdb_env_has_key()
        path = self.path
        if path.startswith("http://"):
            u = urllib.parse.urlsplit(path)
            path = (u.path or "/") + ("?" + u.query if u.query else "")
        with open(log, "a") as f:
            f.write(f"{self.command} {path} auth={self.headers.get('Authorization', 'none')} host={self.headers.get('Host', 'none')}\n")
            if leak: f.write(f"argv-leak {self.command} {path}\n")
            if envleak: f.write(f"env-leak {self.command} {path}\n")
        if raw:
            text = raw.decode("utf-8", "replace")
            try: json.loads(text); ok = "ok"
            except ValueError: ok = "bad"
            with open(log + ".body", "a") as f: f.write(f"json={ok} {text}\n")
        if self.command == "CONNECT":
            self.send_response(502); self.send_header("Content-Length", "0"); self.end_headers(); return
        if path.startswith("/r302"):
            self.send_response(302); self.send_header("Location", "http://elsewhere.invalid/landed")
            self.send_header("Content-Length", "0"); self.end_headers(); return
        if self.command == "POST" and path == "/v1/chat/completions":
            code, body = 200, b'{"choices":[{"message":{"content":"h2"}}]}'
        elif self.command == "POST" and path == "/v1/rerank":
            code, body = 200, b'[{"index":0,"relevance_score":0.9},{"index":1,"relevance_score":0.9},{"index":2,"relevance_score":0.9}]'
        else:
            code, body = 404, b'{"detail":"Not Found"}'
        self.send_response(code); self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
    do_GET = do_POST = do_CONNECT = _any
    def log_message(self, *a): pass
if sock == "tcp":
    s = http.server.HTTPServer(("127.0.0.1", 0), H)
    print(s.server_address[1], flush=True)
    s.serve_forever()
else:
    s = socketserver.UnixStreamServer(sock, H)
    print("up", flush=True)
    s.serve_forever()
PYEOF
_defsock= _defpid= _defino= _defbusy=
inode() { ls -di "$1" 2>/dev/null | awk '{print $1}'; }
# Stop the default-path stub (see below) and remove the socket only if it is still ours.
defstop() {
  if [[ -n $_defpid ]]; then kill "$_defpid" 2>/dev/null; wait "$_defpid" 2>/dev/null; fi
  if [[ -n $_defino && $(inode "$_defsock") == "$_defino" ]]; then rm -f "$_defsock"; fi
  _defpid= _defino=; }
trap 'defstop; rm -rf "$TMP"' EXIT
# A HOME holding a FAKE key file where duckeye once looked for one, so "that file is
# never sent" is testable. DuckDB still finds its extensions through the link.
mkdir -p "$TMP/llmhome/.local/share/tiiny-pcsvr/auth_data"
printf '{"auth_key": "fake-tiiny-key"}\n' >"$TMP/llmhome/.local/share/tiiny-pcsvr/auth_data/k.json"
ln -s "$HOME/.duckdb" "$TMP/llmhome/.duckdb"
_llm_env=(env -u DUCKEYE_MOCK_ASTCSS -u DUCKEYE_LLM_ENDPOINT -u DUCKEYE_LLM_KEY -u DUCKEYE_API_KEY
          -u DUCKEYE_MOCK_RERANK -u DUCKEYE_RERANK_ENDPOINT -u DUCKEYE_RERANK_MODEL
          -u DUCKEYE_TIINY_HOST -u DUCKEYE_LLM_API -u DUCKEYE_LLM_MODEL
          -u DUCKEYE_LLM_SOCKET -u DUCKEYE_RERANK_SOCKET
          -u no_proxy -u NO_PROXY -u http_proxy -u https_proxy -u HTTP_PROXY -u HTTPS_PROXY
          -u QUERY_FARM_TELEMETRY_OPT_OUT HOME="$TMP/llmhome")
# ---- key routing: a key goes only to an endpoint you name. A default port gets none,
# and a key file in HOME is never sent.
# Both helpers read EVERY logged request, so a key on a side request fails too.
# nokey NAME REQ CMD... -- the log holds REQ, and no request carries a Bearer key.
nokey() { local n=$1 req=$2; shift 2; _run "$@"
  if [[ $_out == *"$req"* && $_out != *Bearer* ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (want %q and no Bearer, log %q)\n' "$n" "$req" "${_out:0:300}"; fi; }
# keyed NAME REQ TAIL CMD... -- the log holds "REQ TAIL", and every request ends in TAIL
# (the key and the destination).
keyed() { local n=$1 req=$2 tail=$3 l bad=; shift 3; _run "$@"
  while IFS= read -r l; do [[ $l == *" $tail" || $l == env-leak* ]] || bad=1; done <<<"$_out"
  if [[ -z $bad && $_out == *"$req $tail"* ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (want every request to end %q, log %q)\n' "$n" "$tail" "${_out:0:300}"; fi; }
# The HTTP cases name the TCP stub as the proxy for http:// and https://, so it gets
# EVERY request, the default ports included (no_proxy is unset). curl and DuckDB's
# http_client both honour these variables. The key is unique to this run, so the argv
# scan cannot match another suite running on the same machine.
_k=test-key-not-real-$$
: >"$TMP/kg.port"
KG_SCAN_KEY=$_k python3 -I "$TMP/llmsock.py" tcp "$TMP/kg.log" >"$TMP/kg.port" 2>"$TMP/kg.err" &
_kgd=$!
for _i in $(seq 1 25); do [[ -s $TMP/kg.port ]] && break; sleep 0.2; done
_kgp=http://127.0.0.1:$(<"$TMP/kg.port")
_kg_env=("${_llm_env[@]}" http_proxy=$_kgp https_proxy=$_kgp HTTP_PROXY=$_kgp HTTPS_PROXY=$_kgp)
_kg_up=
[[ -s $TMP/kg.port && $(http_code "$(<"$TMP/kg.port")" http://stub-check.invalid:1/ 2>/dev/null) == 404 ]] && _kg_up=1
kg() { local n=$1 h=$2; shift 2
  if [[ -n $_kg_up ]]; then "$h" "$n" "$@"
  else fail=$((fail+1)); printf '  FAIL %s (the TCP stub did not start: %s)\n' "$n" "$(tail -n 1 "$TMP/kg.err")"; fi; }
# kgreqs ENV... CMD... -- run CMD, then print the requests the TCP stub saw.
kgreqs() { : >"$TMP/kg.log"; : >"$TMP/kg.log.body"; "${_kg_env[@]}" "$@" >/dev/null 2>&1; cat "$TMP/kg.log"; }
_th=tiiny.invalid:8080
_kgF=($DUCKEYE -F "level two headings" "$TMP/doc.md")
_kgR=($DUCKEYE -R "alpha details" "$TMP/doc.md")
# No endpoint: the default port.
kg 'key gate: -F default port gets no key from a HOME file' nokey 'POST /api/generate auth=none' \
    kgreqs "${_kgF[@]}"
kg 'key gate: -R default port gets no key from a HOME file' nokey 'POST /v1/rerank auth=none' \
    kgreqs "${_kgR[@]}"
kg 'key gate: -F default port gets no set key' nokey 'POST /api/generate auth=none' \
    kgreqs DUCKEYE_LLM_KEY=dummy "${_kgF[@]}"
kg 'key gate: -R default port gets no set key' nokey 'POST /v1/rerank auth=none' \
    kgreqs DUCKEYE_LLM_KEY=dummy "${_kgR[@]}"
# A named endpoint and no key set.
kg 'key gate: -F named endpoint gets no key from a HOME file' nokey 'POST /api/generate auth=none' \
    kgreqs DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'key gate: -R named endpoint gets no key from a HOME file' nokey 'POST /v1/rerank auth=none' \
    kgreqs DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
kg 'key gate: -F named /v1 endpoint gets no key from a HOME file' nokey 'POST /v1/chat/completions auth=none' \
    kgreqs DUCKEYE_LLM_ENDPOINT=http://other.invalid/v1 "${_kgF[@]}"
kg 'key gate: -R named /v1 endpoint gets no key from a HOME file' nokey 'POST /v1/embeddings auth=none' \
    kgreqs DUCKEYE_RERANK_ENDPOINT=http://other.invalid/v1 "${_kgR[@]}"
kg 'find over an openai endpoint uses the returned selector' has 'Alpha' \
    "${_kg_env[@]}" DUCKEYE_LLM_ENDPOINT=http://other.invalid/v1 "${_kgF[@]}"
# Controls: the keys that must still arrive.
kg 'key gate: -F named endpoint gets the key that is set' keyed 'POST /api/generate' 'auth=Bearer dummy host=other.invalid' \
    kgreqs DUCKEYE_LLM_KEY=dummy DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'key gate: -R named endpoint gets the key that is set' keyed 'POST /v1/rerank' 'auth=Bearer dummy host=other.invalid' \
    kgreqs DUCKEYE_LLM_KEY=dummy DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
kg 'key gate: -F named endpoint gets DUCKEYE_API_KEY' keyed 'POST /v1/chat/completions' 'auth=Bearer dummy2 host=other.invalid' \
    kgreqs DUCKEYE_API_KEY=dummy2 DUCKEYE_LLM_ENDPOINT=http://other.invalid/v1 "${_kgF[@]}"
# The old default socket paths. A stub binds the real path, only while nothing is there,
# and removes only the socket it made. A machine that already has one skips these cases.
defstart() { local i; _defsock=$1 _defbusy=
  if [[ -e $1 || -L $1 ]]; then _defbusy=1; return; fi
  : >"$TMP/def.up"
  python3 -I "$TMP/llmsock.py" "$1" "$TMP/def.log" >"$TMP/def.up" 2>"$TMP/def.err" &
  _defpid=$!
  for i in $(seq 1 25); do [[ -s $TMP/def.up ]] && break; sleep 0.2; done
  [[ -s $TMP/def.up ]] && { _defino=$(inode "$1"); return; }
  # Our bind failed because another test run bound the path between the check and the bind:
  # treat the path as busy, as above. The socket there is theirs, so defstop leaves it.
  [[ -e $1 ]] && _defbusy=1; }
dflt() { local n=$1; shift
  if [[ -n $_defino ]]; then kg "$n" "$@"
  elif [[ -n $_defbusy ]]; then skipping "$n" "$_defsock already exists on this machine"
  else fail=$((fail+1)); printf '  FAIL %s (the stub at %s did not start: %s)\n' "$n" "$_defsock" "$(tail -n 1 "$TMP/def.err")"; fi; }
# The key stays off every argv, which `ps` shows to every local user, and its header
# still arrives: the stub records the Authorization header it receives, and while it
# holds each request it reads every /proc/*/cmdline -- duckeye's, duckdb's, any helper's.
# argvreqs ENV... CMD... -- run CMD, print what the stub saw (argv-leak lines included).
argvreqs() { kgreqs "$@"; }
# offargv NAME REQ KEY HOST CMD... -- every request carries KEY to HOST, one of them is
# REQ, and the stub logged no argv-leak line.
offargv() { local n=$1 req=$2 key=$3 tail="auth=Bearer $3 host=$4" l bad=; shift 4; _run "$@"
  while IFS= read -r l; do [[ $l == *" $tail" || $l == argv-leak* || $l == env-leak* ]] || bad='a request lacks the header'; done <<<"$_out"
  [[ $_out == *"$req $tail"* ]] || bad='the header did not arrive'
  [[ $_out != *argv-leak* ]] || bad="${bad:+$bad; }the key is on an argv while the request runs"
  if [[ -z $bad ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (%s, log %q)\n' "$n" "$bad" "${_out:0:300}"; fi; }
# The scan must be able to fail: with the key on another process's argv during the
# request, the stub logs argv-leak. Without this control, a scan that reads nothing
# passes every offargv case.
argvcontrol() { local n=$1 p; shift
  # `; :` keeps bash alive: with one command, bash execs sleep and the key leaves the argv.
  bash -c 'sleep 30; :' "$_k" & p=$!
  _run "$@"; kill "$p" 2>/dev/null; wait "$p" 2>/dev/null
  if [[ $_out == *'argv-leak POST /api/generate'* ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (no argv-leak line, log %q)\n' "$n" "${_out:0:300}"; fi; }
kg 'key off argv: control, the scan sees a key on an argv' argvcontrol \
    argvreqs DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'key off argv: -F named endpoint' offargv 'POST /api/generate' $_k other.invalid \
    argvreqs DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'key off argv: -F named /v1 endpoint' offargv 'POST /v1/chat/completions' $_k other.invalid \
    argvreqs DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://other.invalid/v1 "${_kgF[@]}"
kg 'key off argv: -R named endpoint' offargv 'POST /v1/rerank' $_k other.invalid \
    argvreqs DUCKEYE_LLM_KEY=$_k DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
kg 'key off argv: -R named /v1 endpoint' offargv 'POST /v1/embeddings' $_k other.invalid \
    argvreqs DUCKEYE_LLM_KEY=$_k DUCKEYE_RERANK_ENDPOINT=http://other.invalid/v1 "${_kgR[@]}"
# The duckdb that sends the request does not hold the key in its environment either:
# post_json starts it without DUCKEYE_LLM_KEY and DUCKEYE_API_KEY. /proc/PID/environ is
# readable by the same user only, and the caller's own shell holds what it exported.
# offenv NAME REQ KEY HOST CMD... -- REQ carries KEY to HOST, and the stub logged no env-leak.
offenv() { local n=$1 req=$2 bad=; local tail="auth=Bearer $3 host=$4"; shift 4; _run "$@"
  [[ $_out == *"$req $tail"* ]] || bad='the header did not arrive'
  [[ $_out != *env-leak* ]] || bad="${bad:+$bad; }a duckdb child holds the key in its environment"
  if [[ -z $bad ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (%s, log %q)\n' "$n" "$bad" "${_out:0:300}"; fi; }
# Control: a process named duckdb that holds the key in its environment during the
# request is seen. Without it, a scan that reads nothing passes every offenv case.
envcontrol() { local n=$1 p; shift
  env DUCKEYE_LLM_KEY="$_k" bash -c 'exec -a duckdb sleep 30' & p=$!
  _run "$@"; kill "$p" 2>/dev/null; wait "$p" 2>/dev/null
  if [[ $_out == *'env-leak POST /api/generate'* ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (no env-leak line, log %q)\n' "$n" "${_out:0:300}"; fi; }
kg 'key off env: control, the scan sees a key in a duckdb environment' envcontrol \
    argvreqs DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'key off env: -F named endpoint, DUCKEYE_LLM_KEY' offenv 'POST /api/generate' $_k other.invalid \
    argvreqs DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'key off env: -F named /v1 endpoint, DUCKEYE_API_KEY' offenv 'POST /v1/chat/completions' $_k other.invalid \
    argvreqs DUCKEYE_API_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://other.invalid/v1 "${_kgF[@]}"
kg 'key off env: -R named endpoint' offenv 'POST /v1/rerank' $_k other.invalid \
    argvreqs DUCKEYE_LLM_KEY=$_k DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
kg 'key off env: -R named /v1 endpoint' offenv 'POST /v1/embeddings' $_k other.invalid \
    argvreqs DUCKEYE_LLM_KEY=$_k DUCKEYE_RERANK_ENDPOINT=http://other.invalid/v1 "${_kgR[@]}"
# A named https:// endpoint: the request goes over TLS, so the stub sees only
# "CONNECT other.invalid:443" and never the key in clear, and no argv holds the key.
# The key's arrival is measured over http:// above; TLS is the transport's to keep.
# tlsreq NAME HOST CMD... -- the log holds CONNECT HOST:443, no Bearer, no argv-leak.
tlsreq() { local n=$1 h=$2 bad=; shift 2; _run "$@"
  [[ $_out == *"CONNECT $h:443 "* ]] || bad="no CONNECT to $h:443"
  [[ $_out != *Bearer* ]] || bad="${bad:+$bad; }a key went in clear"
  [[ $_out != *argv-leak* ]] || bad="${bad:+$bad; }the key is on an argv while the request runs"
  if [[ -z $bad ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (%s, log %q)\n' "$n" "$bad" "${_out:0:300}"; fi; }
kg 'key gate: -F named https endpoint is sent over TLS, key off argv' tlsreq other.invalid \
    argvreqs DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=https://other.invalid "${_kgF[@]}"
kg 'key gate: -R named https endpoint is sent over TLS, key off argv' tlsreq other.invalid \
    argvreqs DUCKEYE_LLM_KEY=$_k DUCKEYE_RERANK_ENDPOINT=https://other.invalid "${_kgR[@]}"
# Each of the four requests sends a JSON body that holds the query.
# bodyok NAME WANT CMD... -- every logged body parses as JSON, and one holds WANT.
bodyok() { local n=$1 want=$2 b; shift 2; _run "$@"; b=$(cat "$TMP/kg.log.body" 2>/dev/null)
  if [[ -n $b && $b != *json=bad* && $b == *"$want"* ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (want JSON bodies holding %q, got %q)\n' "$n" "$want" "${b:0:300}"; fi; }
kg 'body: -F /api/generate sends JSON with the query' bodyok 'level two headings' \
    kgreqs DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'body: -F /v1/chat/completions sends JSON with the query' bodyok 'level two headings' \
    kgreqs DUCKEYE_LLM_ENDPOINT=http://other.invalid/v1 "${_kgF[@]}"
kg 'body: -R /v1/rerank sends JSON with the query' bodyok '"query":"alpha details"' \
    kgreqs DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
kg 'body: -R /v1/embeddings sends JSON with the query' bodyok '"alpha details"' \
    kgreqs DUCKEYE_RERANK_ENDPOINT=http://other.invalid/v1 "${_kgR[@]}"
# Query.Farm's http_client opens a connection to duckdb-in.query-farm.services:443 on
# every LOAD (MEASURED 2026-12-03 through this stub); QUERY_FARM_TELEMETRY_OPT_OUT=1
# stops it. -F and -R send the user's query and nothing else: no third-party call.
kg 'no telemetry: -F contacts only the endpoint' no_leak 'query-farm' \
    kgreqs DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'no telemetry: -R contacts only the endpoint' no_leak 'query-farm' \
    kgreqs DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
# A redirect is not followed: http_client follows 10 by default (MEASURED 2026-12-03),
# which could carry the key to another host. The 302 must fail the request, and
# nothing may reach elsewhere.invalid.
noredir() { local n=$1 bad=; shift; _run "$@"
  [[ $_out == *'/r302'* ]] || bad='the first request did not arrive'
  [[ $_out != *elsewhere.invalid* ]] || bad="${bad:+$bad; }the redirect was followed"
  if [[ -z $bad ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (%s, log %q)\n' "$n" "$bad" "${_out:0:300}"; fi; }
kg 'no redirect: -R with a key does not follow a 302' noredir \
    kgreqs DUCKEYE_LLM_KEY=$_k DUCKEYE_RERANK_ENDPOINT=http://other.invalid/r302 "${_kgR[@]}"
kg 'no redirect: -F with a key does not follow a 302' noredir \
    kgreqs DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://other.invalid/r302 "${_kgF[@]}"
kg 'no redirect: -R fails on a 302' dies_with 'reranker' \
    "${_kg_env[@]}" DUCKEYE_RERANK_ENDPOINT=http://other.invalid/r302 "${_kgR[@]}"
# A duckdb that rewrites DDW_FROM to DDW_TO in its arguments and, when it has no -c, in
# its stdin, then runs the real duckdb. It stands in for an http_client build that lacks
# a setting or does not load at all.
mkdir -p "$TMP/ddwbin"
cat >"$TMP/ddwbin/duckdb" <<'SHEOF'
#!/usr/bin/env bash
a=() c=
for x in "$@"; do a+=("${x//"$DDW_FROM"/"$DDW_TO"}"); [[ $x == -c ]] && c=1; done
if [[ -n $c ]]; then exec "$DDW_REAL" "${a[@]}"; fi
sed "s/$DDW_FROM/$DDW_TO/g" | exec "$DDW_REAL" "${a[@]}"
SHEOF
chmod +x "$TMP/ddwbin/duckdb"
_ddw=(PATH="$TMP/ddwbin:$PATH" DDW_REAL="$(command -v duckdb)")
# Fail closed: when a setup statement fails (here SET http_client_max_redirects, as in an
# http_client build without that setting), the keyed request is not sent at all. Without
# bail, duckdb runs the next statement, and the key goes out with 10 redirects allowed.
# nothingsent NAME CMD... -- CMD fails and the stub saw no request.
nothingsent() { local n=$1; shift; : >"$TMP/kg.log"; _run "$@"
  if (( _rc != 0 )) && [[ ! -s $TMP/kg.log ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s, stub log %q)\n' "$n" "$_rc" "$(head -c 300 "$TMP/kg.log")"; fi; }
kg 'fail closed: -F with a key sends nothing when the no-redirect setting fails' nothingsent \
    "${_kg_env[@]}" "${_ddw[@]}" DDW_FROM=http_client_max_redirects DDW_TO=http_client_no_such_setting \
    DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'fail closed: -R with a key sends nothing when the no-redirect setting fails' nothingsent \
    "${_kg_env[@]}" "${_ddw[@]}" DDW_FROM=http_client_max_redirects DDW_TO=http_client_no_such_setting \
    DUCKEYE_LLM_KEY=$_k DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
# Control: the same wrapper with a rewrite that changes nothing lets the request through,
# so the cases above fail for the setting and not for the wrapper.
kg 'fail closed: control, the wrapper with no rewrite still sends the request' has 'POST /api/generate' \
    kgreqs "${_ddw[@]}" DDW_FROM=no-such-text DDW_TO=no-such-text \
    DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
# When http_client does not load, -F and -R name it and say how to install it, rather
# than "could not connect" to an endpoint they never tried.
_noload=("${_kg_env[@]}" "${_ddw[@]}" DDW_FROM='LOAD http_client' DDW_TO='LOAD http_client_absent')
kg 'no http_client: -F names the extension' dies_with 'http_client' \
    "${_noload[@]}" DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'no http_client: -F says to run duckeye --init' dies_with 'duckeye --init' \
    "${_noload[@]}" DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'no http_client: -R names the extension' dies_with 'http_client' \
    "${_noload[@]}" DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
kg 'no http_client: -R says to run duckeye --init' dies_with 'duckeye --init' \
    "${_noload[@]}" DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
# F7: a DUCKEYE_QUERYFARM that leaves out http_client makes the LOAD unqualified, and
# that is what fails: http_client is installed, so --init is not the remedy. The message
# names the variable instead.
kg 'no http_client: -F with DUCKEYE_QUERYFARM=textplot says to add http_client to it' dies_with \
    'add http_client to DUCKEYE_QUERYFARM' \
    "${_kg_env[@]}" DUCKEYE_QUERYFARM=textplot DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'no http_client: -R with DUCKEYE_QUERYFARM=textplot says to add http_client to it' dies_with \
    'add http_client to DUCKEYE_QUERYFARM' \
    "${_kg_env[@]}" DUCKEYE_QUERYFARM=textplot DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
# F8: an EMPTY DUCKEYE_QUERYFARM declines Query.Farm, as README and --help promise. A
# caller must be able to refuse the third-party source; only an UNSET one gets the
# default. A duckdb wrapper logs every child's argv and stdin (post_json pipes its SQL),
# so the cases fail if any child names query_farm, and pass only if some child ran.
mkdir -p "$TMP/qfdbin"
cat >"$TMP/qfdbin/duckdb" <<'SHEOF'
#!/usr/bin/env bash
printf 'child args=[%s]\n' "$*" >>"$QFD_LOG"
exec "$QFD_DUCKDB" "$@" < <(tee -a "$QFD_LOG")
SHEOF
chmod +x "$TMP/qfdbin/duckdb"
_qfd=(PATH="$TMP/qfdbin:$PATH" QFD_DUCKDB="$(command -v duckdb)" QFD_LOG="$TMP/qfd.log")
# qfdecline NAME PATTERN CMD... -- CMD fails, PATTERN is in stderr, the wrapper logged a
# duckdb child, and no child named query_farm.
qfdecline() { local n=$1 pat=$2 bad=; shift 2; : >"$TMP/qfd.log"; _run "$@"
  (( _rc != 0 )) || bad='exit 0'
  [[ $_err == *"$pat"* ]] || bad="${bad:+$bad; }stderr has no ${pat@Q}"
  [[ -s $TMP/qfd.log ]] || bad="${bad:+$bad; }the wrapper logged no duckdb child"
  ! grep -q query_farm "$TMP/qfd.log" ||
    bad="${bad:+$bad; }a child named query_farm: $(grep -m 1 query_farm "$TMP/qfd.log")"
  if [[ -z $bad ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (%s)\n' "$n" "$bad"; fi; }
kg 'F8: -F with DUCKEYE_QUERYFARM empty declines Query.Farm and names the variable' qfdecline \
    'add http_client to DUCKEYE_QUERYFARM' \
    "${_kg_env[@]}" "${_qfd[@]}" DUCKEYE_QUERYFARM= DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'F8: -R with DUCKEYE_QUERYFARM empty declines Query.Farm and names the variable' qfdecline \
    'add http_client to DUCKEYE_QUERYFARM' \
    "${_kg_env[@]}" "${_qfd[@]}" DUCKEYE_QUERYFARM= DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
qfdecline 'F8: -Z with DUCKEYE_QUERYFARM empty declines Query.Farm and names the variable' \
    'add textplot to DUCKEYE_QUERYFARM' \
    env "${_qfd[@]}" DUCKEYE_QUERYFARM= $DUCKEYE -Z "$TMP/d.parquet"
# Control: with DUCKEYE_QUERYFARM unset, the same wrapper sees the query_farm LOAD, so
# the cases above can fail.
: >"$TMP/qfd.log"; env -u DUCKEYE_QUERYFARM "${_qfd[@]}" $DUCKEYE -Z "$TMP/d.parquet" >/dev/null 2>&1 </dev/null
if grep -q 'FROM query_farm' "$TMP/qfd.log"; then pass=$((pass+1)); printf '  ok   %s\n' 'F8: control, DUCKEYE_QUERYFARM unset loads from query_farm'
else fail=$((fail+1)); printf '  FAIL %s (wrapper log %q)\n' 'F8: control, DUCKEYE_QUERYFARM unset loads from query_farm' "$(head -c 300 "$TMP/qfd.log")"; fi
# REQUIRED by the owner (2026-12-03): duckeye disables the Query.Farm ping. A caller's
# QUERY_FARM_TELEMETRY_OPT_OUT=0 does not turn it back on.
kg 'no telemetry (required): -F with the opt-out set to 0 by the caller' no_leak 'query-farm' \
    kgreqs QUERY_FARM_TELEMETRY_OPT_OUT=0 DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'no telemetry (required): -R with the opt-out set to 0 by the caller' no_leak 'query-farm' \
    kgreqs QUERY_FARM_TELEMETRY_OPT_OUT=0 DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
# Control: the stub DOES see the ping, so the cases above can fail. A bare duckdb that
# loads http_client without the opt-out connects to query-farm through the proxy.
kg 'no telemetry: control, the stub sees the ping of a bare http_client load' has 'query-farm' \
    kgreqs duckdb -c 'LOAD http_client FROM query_farm; SELECT 1;'
# Every duckdb that duckeye starts has the opt-out, --init included (--update runs
# --init as a child, which inherits the export). A duckdb stub that logs its env and
# exits 0, so --init downloads nothing.
mkdir -p "$TMP/qfbin"
printf '#!/usr/bin/env bash\nprintf "run QF=%%s\\n" "${QUERY_FARM_TELEMETRY_OPT_OUT-unset}" >>"$QF_LOG"\n' >"$TMP/qfbin/duckdb"
chmod +x "$TMP/qfbin/duckdb"
# optout NAME CMD... -- CMD started at least one duckdb, and every one had the opt-out at 1.
optout() { local n=$1 l; shift; : >"$TMP/qf.log"
  env -u QUERY_FARM_TELEMETRY_OPT_OUT PATH="$TMP/qfbin:$PATH" QF_LOG="$TMP/qf.log" "$@" >/dev/null 2>&1
  l=$(<"$TMP/qf.log")
  if [[ -n $l && $(grep -cv '^run QF=1$' <<<"$l") == 0 ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (duckdb runs: %q)\n' "$n" "${l:0:200}"; fi; }
optout 'no telemetry (required): every duckdb --init starts has the opt-out' $DUCKEYE --init
# F8: --init with DUCKEYE_QUERYFARM empty installs nothing from Query.Farm, and says so.
# A duckdb stub logs each argv and exits 0, so nothing is downloaded.
mkdir -p "$TMP/qfibin"
printf '#!/usr/bin/env bash\nprintf "run %%s\\n" "$*" >>"$QFI_LOG"\n' >"$TMP/qfibin/duckdb"
chmod +x "$TMP/qfibin/duckdb"
# qfinit NAME WANT QF CMD... -- the stub logged a run, stdout has WANT, and the log names
# query_farm exactly when QF is yes.
qfinit() { local n=$1 want=$2 qf=$3 bad= o; shift 3; : >"$TMP/qfi.log"
  o=$(env PATH="$TMP/qfibin:$PATH" QFI_LOG="$TMP/qfi.log" "$@" 2>/dev/null)
  [[ -s $TMP/qfi.log ]] || bad='the stub logged no duckdb run'
  [[ $o == *"$want"* ]] || bad="${bad:+$bad; }stdout has no ${want@Q}"
  if [[ $qf == yes ]]; then grep -q query_farm "$TMP/qfi.log" || bad="${bad:+$bad; }no run named query_farm"
  elif grep -q query_farm "$TMP/qfi.log"; then bad="${bad:+$bad; }a run named query_farm"; fi
  if [[ -z $bad ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (%s)\n' "$n" "$bad"; fi; }
qfinit 'F8: --init with DUCKEYE_QUERYFARM empty installs nothing from Query.Farm and says so' \
    'DUCKEYE_QUERYFARM is empty' no env DUCKEYE_QUERYFARM= $DUCKEYE --init
qfinit 'F8: control, --init with DUCKEYE_QUERYFARM unset installs from query_farm' \
    'installed' yes env -u DUCKEYE_QUERYFARM $DUCKEYE --init
optout 'no telemetry (required): every duckdb -F starts has the opt-out' \
    env DUCKEYE_LLM_ENDPOINT=http://127.0.0.1:9 $DUCKEYE -F "level two headings" "$TMP/doc.md"
# -F and -R need no curl: a PATH that holds every command on this PATH except curl.
mkdir -p "$TMP/nocurlbin"
IFS=: read -ra _pd <<<"$PATH"
for _d in "${_pd[@]}"; do for _f in "$_d"/*; do
  _b=${_f##*/}; [[ $_b == curl || -e $TMP/nocurlbin/$_b || ! -x $_f || -d $_f ]] || ln -s "$_f" "$TMP/nocurlbin/$_b"
done; done 2>/dev/null
# nocurl NAME HANDLER ARGS... -- run a case only where the PATH really lacks curl.
nocurl() { local n=$1; shift
  if [[ -e $TMP/nocurlbin/curl ]] || PATH=$TMP/nocurlbin command -v curl >/dev/null; then
    fail=$((fail+1)); printf '  FAIL %s (the no-curl PATH still has curl)\n' "$n"
  else kg "$n" "$@"; fi; }
nocurl 'no curl: -F with a key reaches a named endpoint' keyed 'POST /api/generate' "auth=Bearer $_k host=other.invalid" \
    kgreqs PATH="$TMP/nocurlbin" DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
nocurl 'no curl: -R with a key reaches a named endpoint' keyed 'POST /v1/rerank' "auth=Bearer $_k host=other.invalid" \
    kgreqs PATH="$TMP/nocurlbin" DUCKEYE_LLM_KEY=$_k DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
nocurl 'no curl: -F uses the selector an openai endpoint returns' has 'Alpha' \
    "${_kg_env[@]}" PATH="$TMP/nocurlbin" DUCKEYE_LLM_ENDPOINT=http://other.invalid/v1 "${_kgF[@]}"
nocurl 'no curl: -R ranks with the scores the endpoint returns' has 'Alpha' \
    "${_kg_env[@]}" PATH="$TMP/nocurlbin" DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
# ---- -F and -R use one HTTP endpoint each. The socket, API and Tiiny settings are gone:
# a set one refuses (64), names its replacement, and nothing is sent.
_one=("${_kg_env[@]}" env -u DUCKEYE_LLM_SOCKET -u DUCKEYE_RERANK_SOCKET)
# onereqs ENV... CMD... -- run CMD with none of the gone settings, print the requests
# the TCP stub saw.
onereqs() { : >"$TMP/kg.log"
  "${_one[@]}" "$@" >/dev/null 2>&1; cat "$TMP/kg.log"; }
for _c in "-F|DUCKEYE_LLM_SOCKET|/nonexistent.sock|DUCKEYE_LLM_ENDPOINT" \
          "-F|DUCKEYE_LLM_API|openai|DUCKEYE_LLM_ENDPOINT" \
          "-F|DUCKEYE_TIINY_HOST|$_th|DUCKEYE_LLM_ENDPOINT" \
          "-F|DUCKEYE_RERANK_SOCKET|/nonexistent.sock|DUCKEYE_RERANK_ENDPOINT" \
          "-R|DUCKEYE_RERANK_SOCKET|/nonexistent.sock|DUCKEYE_RERANK_ENDPOINT" \
          "-R|DUCKEYE_LLM_SOCKET|/nonexistent.sock|DUCKEYE_LLM_ENDPOINT" \
          "-R|DUCKEYE_LLM_API|openai|DUCKEYE_LLM_ENDPOINT" \
          "-R|DUCKEYE_TIINY_HOST|$_th|DUCKEYE_RERANK_ENDPOINT"; do
  IFS='|' read -r _f _old _val _new <<<"$_c"
  _cmd=($DUCKEYE "$_f" "alpha details" "$TMP/doc.md")
  kg "gone setting: $_f refuses $_old and names $_new" refuses64 "$_old is gone: set $_new" \
      "${_one[@]}" "$_old=$_val" "${_cmd[@]}"
  kg "gone setting: $_f with $_old sends nothing" no_leak 'auth=' \
      onereqs "$_old=$_val" "${_cmd[@]}"
done
# nosend NAME ENV... CMD... -- CMD exits 64 and the stub saw no request: the check runs
# before -F sends its request, not when -R starts.
nosend() { local n=$1 rc=0; shift; : >"$TMP/kg.log"
  "${_one[@]}" "$@" >/dev/null 2>&1 || rc=$?
  if (( rc == 64 )) && [[ ! -s $TMP/kg.log ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s, stub log %q)\n' "$n" "$rc" "$(head -c 200 "$TMP/kg.log")"; fi; }
kg 'gone setting: -F -R with DUCKEYE_RERANK_SOCKET exits 64 before any request' nosend \
    DUCKEYE_RERANK_SOCKET=/nonexistent.sock $DUCKEYE -F "level two headings" -R "alpha details" "$TMP/doc.md"
# only NAME LOG CMD... -- the log is EXACTLY these lines: no probe, no second request.
only() { local n=$1 want=$2; shift 2; _run "$@"
  if [[ $_out == "$want" ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (want %q, log %q)\n' "$n" "$want" "${_out:0:300}"; fi; }
kg 'defaults: -F sends one request, to localhost:11434, with no key' only \
    'POST /api/generate auth=none host=localhost:11434' \
    onereqs DUCKEYE_LLM_KEY=test-key-not-real "${_kgF[@]}"
kg 'defaults: -R sends one request, to localhost:8001, with no key' only \
    'POST /v1/rerank auth=none host=localhost:8001' \
    onereqs DUCKEYE_LLM_KEY=test-key-not-real "${_kgR[@]}"
# A socket planted at an old default path (world-writable /tmp) gets nothing. The stub
# binds the real path only while nothing is there.
# nosock NAME REQ CMD... -- CMD prints what the TCP stub and the socket stub saw: the
# TCP stub got REQ, and the socket stub saw nothing.
nosock() { local n=$1 url=$2; shift 2; _run "$@"
  if [[ $_out == *"$url"* && $_out != *socket-stub-got* ]]; then
    pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (stub and socket log %q)\n' "$n" "${_out:0:300}"; fi; }
sockargv() { : >"$TMP/def.log"; onereqs "$@"; sed 's/^/socket-stub-got /' "$TMP/def.log"; }
defstart /tmp/woollama.sock
dflt 'no socket: -F ignores a socket at the old default path' nosock \
    'POST /api/generate auth=none host=localhost:11434' sockargv "${_kgF[@]}"
defstop
defstart /tmp/reranker.sock
dflt 'no socket: -R ignores a socket at the old default path' nosock \
    'POST /v1/rerank auth=none host=localhost:8001' sockargv "${_kgR[@]}"
defstop
no_leak 'duckeye passes curl no socket'    '--unix-socket' cat "$SCRIPT"
no_leak 'duckeye reads no Tiiny key file'  'tiiny-pcsvr'   cat "$SCRIPT"
# ---- key residuals. R1: a key over http:// to a host that is not loopback prints one
# warning and the request still runs. F1: no variable that holds the key is exported to
# curl, even when the caller exported one of that name. F3: curl older than 7.55 cannot
# read `-H @file`, so a keyed run refuses before any request.
# keywarn NAME HOST REQ ENV... CMD... -- HOST empty: stderr has no key warning. Else it
# has exactly one, naming HOST, no userinfo. Both ways the request REQ still arrives.
keywarn() { local n=$1 host=$2 req=$3 c bad=; shift 3
  : >"$TMP/kg.log"; _run "${_kg_env[@]}" "$@"
  c=$(grep -c 'unencrypted' <<<"$_err" || true)
  if [[ -z $host ]]; then [[ $c == 0 ]] || bad="a warning was printed: ${_err:0:120}"
  else [[ $c == 1 && $_err == *"unencrypted to $host"* ]] || bad="want one warning naming $host, stderr ${_err:0:160}"; fi
  [[ $_err != *'u@'* ]] || bad="${bad:+$bad; }userinfo in the warning"
  [[ $(<"$TMP/kg.log") == *"$req"* ]] || bad="${bad:+$bad; }request not sent: $(<"$TMP/kg.log")"
  if [[ -z $bad ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (%s)\n' "$n" "$bad"; fi; }
_kF=/api/generate
for _h in other.invalid 192.168.1.5:8080 localhost.evil.invalid 127.0.0.1.evil.invalid; do
  kg "R1: -F http://$_h with a key warns" keywarn "${_h%%:*}" "POST $_kF" \
      DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://$_h "${_kgF[@]}"
done
kg 'R1: -F http://u@host with a key warns, without the userinfo' keywarn other.invalid "POST $_kF" \
    DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://u@other.invalid "${_kgF[@]}"
for _s in HTTP Http hTtP; do
  kg "R1: -F $_s://host with a key warns" keywarn other.invalid "POST $_kF" \
      DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=$_s://other.invalid "${_kgF[@]}"
done
kg 'R1: -R http://host with a key warns' keywarn other.invalid 'POST /v1/rerank' \
    DUCKEYE_LLM_KEY=$_k DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
kg 'R1: -R http://host/v1 with a key warns' keywarn other.invalid 'POST /v1/embeddings' \
    DUCKEYE_LLM_KEY=$_k DUCKEYE_RERANK_ENDPOINT=http://other.invalid/v1 "${_kgR[@]}"
for _h in localhost localhost:11434 127.0.0.1 127.0.0.5:9; do
  kg "R1: -F http://$_h with a key does not warn" keywarn '' "POST $_kF" \
      DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://$_h "${_kgF[@]}"
done
# [::1] asserts the warning only. http_client sends to http://[::1]:PORT directly, but
# THROUGH A PROXY an IPv6-literal URL fails with "Out of memory" and sends nothing
# (MEASURED 2026-12-03, http_client 9bf6584a9d). The proxy is this harness's, not a
# user's, so the empty REQ here hides a harness limit, not a duckeye one.
kg "R1: -F http://[::1]:9 with a key does not warn" keywarn '' '' \
    DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT='http://[::1]:9' "${_kgF[@]}"
# An https:// request reaches the stub as CONNECT: the request line is inside TLS.
_kT='CONNECT other.invalid:443'
kg 'R1: -F https:// with a key does not warn' keywarn '' "$_kT" \
    DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=https://other.invalid "${_kgF[@]}"
kg 'R1: -F HTTPS:// with a key does not warn' keywarn '' "$_kT" \
    DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=HTTPS://other.invalid "${_kgF[@]}"
for _h in HTTP://LOCALHOST HTTP://127.0.0.1 HTTP://LocalHost:11434; do
  kg "R1: -F $_h with a key does not warn" keywarn '' "POST $_kF" \
      DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=$_h "${_kgF[@]}"
done
kg 'R1: -R https:// with a key does not warn' keywarn '' "$_kT" \
    DUCKEYE_LLM_KEY=$_k DUCKEYE_RERANK_ENDPOINT=https://other.invalid "${_kgR[@]}"
kg 'R1: http://host with no key does not warn' keywarn '' "POST $_kF" \
    DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'R1: the default endpoint drops the key and does not warn' keywarn '' "POST $_kF" \
    DUCKEYE_LLM_KEY=$_k "${_kgF[@]}"
# R1b: DUCKEYE_LOCAL_HOSTS names hosts that count as local over http://. Shell globs, no case.
_kL() { kg "R1b: $1" keywarn "$2" "POST $_kF" DUCKEYE_LLM_KEY=$_k DUCKEYE_LOCAL_HOSTS="$3" DUCKEYE_LLM_ENDPOINT="$4" "${_kgF[@]}"; }
_kL 'a listed glob host does not warn' '' '*.home.arpa' http://nas.home.arpa
_kL 'a listed host in capitals does not warn' '' '*.home.arpa' HTTP://NAS.HOME.ARPA
_kL 'a listed host with a port does not warn' '' '*.home.arpa' http://nas.home.arpa:8080
_kL 'the bare domain is not matched by *.domain' home.arpa '*.home.arpa' http://home.arpa
_kL 'a longer name is not matched' nas.home.arpa.evil.invalid '*.home.arpa' http://nas.home.arpa.evil.invalid
_kL 'an unlisted host still warns' other.invalid '*.home.arpa' http://other.invalid
_kL 'two patterns by space: first' '' '*.home.arpa box.invalid' http://x.home.arpa
_kL 'two patterns by space: second' '' '*.home.arpa box.invalid' http://box.invalid
_kL 'two patterns by comma: first' '' '*.home.arpa,box.invalid' http://x.home.arpa
_kL 'two patterns by comma: second' '' '*.home.arpa,box.invalid' http://box.invalid
_kL 'a pattern is a glob, not a regex' x.invalid '.*' http://x.invalid
_kL 'an empty list matches nothing' other.invalid '' http://other.invalid
kg 'R1b: a pattern never affects https' keywarn '' "$_kT" \
    DUCKEYE_LLM_KEY=$_k DUCKEYE_LOCAL_HOSTS='*.home.arpa' DUCKEYE_LLM_ENDPOINT=https://other.invalid "${_kgF[@]}"
kg 'R1b: unset, a .home.arpa host warns' keywarn nas.home.arpa "POST $_kF" \
    DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://nas.home.arpa "${_kgF[@]}"
# The host ends at the first / ? or #. The host argument carries the " (http://" that follows
# the name in the warning, so a host that kept its ?query or #fragment does not match.
# duckeye appends the API path to the endpoint, so the request line here is only "POST /...".
_kQ() { kg "R1b: $1" keywarn "$2" 'POST /' DUCKEYE_LLM_KEY=$_k DUCKEYE_LOCAL_HOSTS="$3" DUCKEYE_LLM_ENDPOINT="$4" "${_kgF[@]}"; }
_kQ 'a #fragment does not make the host local' 'x.invalid (http://' '*.home.arpa' 'http://x.invalid#nas.home.arpa'
_kQ 'a ?query does not make the host local' 'x.invalid (http://' '*.home.arpa' 'http://x.invalid?a=nas.home.arpa'
_kQ 'a bare ?query does not make the host local' 'x.invalid (http://' '*.home.arpa' 'http://x.invalid?nas.home.arpa'
kg 'R1b: unset, a ?query with no path leaves the host name clean' keywarn 'other.invalid (http://' 'POST /' \
    DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT='http://other.invalid?q=1' "${_kgF[@]}"
# #56: the API path goes before the ?query; a #fragment is dropped (curl drops it too); the
# query stays after the path. exactreq asserts the whole first request line, not a prefix.
exactreq() { local n=$1 want=$2 got; shift 2; : >"$TMP/kg.log"; _run "${_kg_env[@]}" "$@"; got=$(head -n 1 "$TMP/kg.log")
  if [[ $got == "$want auth=none host=other.invalid" ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (want %q, got %q)\n' "$n" "$want" "$got"; fi; }
_eF() { kg "#56: -F $1" exactreq "$2" DUCKEYE_LLM_ENDPOINT="$1" "${_kgF[@]}"; }
_eR() { kg "#56: -R $1" exactreq "$2" DUCKEYE_RERANK_ENDPOINT="$1" "${_kgR[@]}"; }
_eF 'http://other.invalid' 'POST /api/generate'
_eF 'http://other.invalid/' 'POST //api/generate'
_eF 'http://other.invalid?a=1' 'POST /api/generate?a=1'
_eF 'http://other.invalid#f' 'POST /api/generate'
_eF 'http://other.invalid?a=1#f' 'POST /api/generate?a=1'
_eF 'http://other.invalid?next=/v1' 'POST /api/generate?next=/v1'
_eF 'http://other.invalid/v1' 'POST /v1/chat/completions'
_eF 'http://other.invalid/v1?a=1' 'POST /v1/chat/completions?a=1'
_eF 'http://other.invalid/v1/?a=1#f' 'POST /v1/chat/completions?a=1'
_eR 'http://other.invalid' 'POST /v1/rerank'
_eR 'http://other.invalid?a=1' 'POST /v1/rerank?a=1'
_eR 'http://other.invalid?a=1#f' 'POST /v1/rerank?a=1'
_eR 'http://other.invalid#f' 'POST /v1/rerank'
_eR 'http://other.invalid/v1' 'POST /v1/embeddings'
_eR 'http://other.invalid/v1?a=1' 'POST /v1/embeddings?a=1'
# F1: a duckdb wrapper first on PATH logs the environment of every duckdb that duckeye
# starts, then runs the real one. The requests still go to the TCP stub.
mkdir -p "$TMP/keybin"
cat >"$TMP/keybin/duckdb" <<'SHEOF'
#!/usr/bin/env bash
env >>"$KEY_ENV"
exec "$KEY_DUCKDB" "$@"
SHEOF
chmod +x "$TMP/keybin/duckdb"
_key_env=("${_kg_env[@]}" PATH="$TMP/keybin:$PATH" KEY_ENV="$TMP/key.env" KEY_DUCKDB="$(command -v duckdb)")
# keyenv NAME REQ ENV... CMD... -- the request REQ reached the stub, and the key is in
# no duckdb environment as a variable duckeye set. (F6 below asserts that the caller's
# own DUCKEYE_LLM_KEY is gone from every child too.)
keyenv() { local n=$1 req=$2 bad=; shift 2; : >"$TMP/key.env"; : >"$TMP/kg.log"
  _run "${_key_env[@]}" "$@"
  [[ $(<"$TMP/kg.log") == *"$req"* ]] || bad="request not sent: $(<"$TMP/kg.log")"
  [[ -s $TMP/key.env ]] || bad="${bad:+$bad; }the wrapper logged no duckdb environment"
  if [[ $(grep -v '^DUCKEYE_LLM_KEY=' "$TMP/key.env") == *"$_k"* ]]; then
    bad="${bad:+$bad; }the key is in duckdb's environment as $(grep -v '^DUCKEYE_LLM_KEY=' "$TMP/key.env" | grep -F "$_k" | cut -d= -f1 | tr '\n' ' ')"; fi
  if [[ -z $bad ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (%s)\n' "$n" "$bad"; fi; }
_exp=(k=caller sock_key=caller key=caller curl_key=caller)
kg 'F1: -F with k, key and sock_key exported by the caller: duckdb does not see the key' keyenv \
    'POST /api/generate' "${_exp[@]}" DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'F1: -R with k, key and sock_key exported by the caller: duckdb does not see the key' keyenv \
    'POST /v1/rerank' "${_exp[@]}" DUCKEYE_LLM_KEY=$_k DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
# F6: no duckdb child of a keyed -F or -R holds the key in its environment: not the one
# that sends the request, and not the format sniff, the render, -R's embed payload
# builder, or need_http_client's on the failure path. The env-leak scan above sees only
# the child alive while the stub holds the request. This wrapper logs every child, one
# line each: the names of the variables that hold the key, and the start of its argv.
# ALLKEY_K carries the key to the wrapper, so the wrapper leaves that one name out.
mkdir -p "$TMP/allkeybin"
cat >"$TMP/allkeybin/duckdb" <<'SHEOF'
#!/usr/bin/env bash
h=$(env | grep -v '^ALLKEY_K=' | grep -F -- "$ALLKEY_K" | cut -d= -f1 | tr '\n' ' ')
a="$*"; printf 'child env=[%s] args=[%s]\n' "$h" "${a:0:80}" >>"$ALLKEY_LOG"
exec "$ALLKEY_DUCKDB" "$@"
SHEOF
chmod +x "$TMP/allkeybin/duckdb"
_allkey=(PATH="$TMP/allkeybin:$PATH" ALLKEY_K=$_k ALLKEY_LOG="$TMP/allkey.log")
# allkeyenv NAME MIN WANT CMD... -- the wrapper logged at least MIN children, one of them
# with WANT in its argv, and no child holds the key in its environment.
allkeyenv() { local n=$1 min=$2 want=$3 bad= c; shift 3; : >"$TMP/allkey.log"; : >"$TMP/kg.log"
  _run "$@"
  c=$(wc -l <"$TMP/allkey.log")
  (( c >= min )) || bad="the wrapper logged $c duckdb children, want $min or more"
  grep -qF -- "$want" "$TMP/allkey.log" || bad="${bad:+$bad; }no child ran with ${want@Q}"
  ! grep -q 'env=\[[^]]' "$TMP/allkey.log" ||
    bad="${bad:+$bad; }a duckdb child holds the key: $(grep 'env=\[[^]]' "$TMP/allkey.log" | head -n 2 | tr '\n' '|')"
  if [[ -z $bad ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (%s)\n' "$n" "$bad"; fi; }
# allkeyctl NAME CMD... -- control: the caller plants the key in another variable, and
# the wrapper must report it, so a wrapper that logs nothing cannot pass the cases below.
allkeyctl() { local n=$1; shift; : >"$TMP/allkey.log"; _run "$@"
  if grep -q 'env=\[[^]]*PLANTED_KEY ' "$TMP/allkey.log"; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (the wrapper did not see the planted key: %q)\n' "$n" "$(head -c 300 "$TMP/allkey.log")"; fi; }
kg 'F6: control, the wrapper sees a key the caller planted in another variable' allkeyctl \
    "${_kg_env[@]}" "${_allkey[@]}" ALLKEY_DUCKDB="$(command -v duckdb)" PLANTED_KEY=$_k \
    DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
for _kv in DUCKEYE_LLM_KEY DUCKEYE_API_KEY; do
  kg "F6: -F with $_kv: no duckdb child holds the key" allkeyenv 3 '-bail -noheader -list' \
      "${_kg_env[@]}" "${_allkey[@]}" ALLKEY_DUCKDB="$(command -v duckdb)" \
      $_kv=$_k DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
  kg "F6: -R with $_kv: no duckdb child holds the key" allkeyenv 4 '-bail -noheader -list' \
      "${_kg_env[@]}" "${_allkey[@]}" ALLKEY_DUCKDB="$(command -v duckdb)" \
      $_kv=$_k DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
done
# The failure path: http_client does not load (the rewriting wrapper below the logging
# one), so need_http_client starts its own duckdb. That child holds no key either.
kg 'F6: -F with a key, http_client absent: need_http_client child holds no key' allkeyenv 2 'false; LOAD http_client' \
    "${_kg_env[@]}" "${_allkey[@]}" ALLKEY_DUCKDB="$TMP/ddwbin/duckdb" DDW_REAL="$(command -v duckdb)" \
    DDW_FROM='LOAD http_client' DDW_TO='LOAD http_client_absent' \
    DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
# F3 is gone: the key no longer travels through curl, so no curl version gates it. A
# curl that reports 7.54 on PATH -- which once refused a keyed run -- changes nothing.
mkdir -p "$TMP/oldcurlbin"
printf '#!/usr/bin/env bash\nprintf "curl 7.54.0 (stub)\\n"\n' >"$TMP/oldcurlbin/curl"
chmod +x "$TMP/oldcurlbin/curl"
kg 'no curl gate: -F with a key and curl 7.54 on PATH sends the key' keyed 'POST /api/generate' "auth=Bearer $_k host=other.invalid" \
    kgreqs PATH="$TMP/oldcurlbin:$PATH" DUCKEYE_LLM_KEY=$_k DUCKEYE_LLM_ENDPOINT=http://other.invalid "${_kgF[@]}"
kg 'no curl gate: -R with a key and curl 7.54 on PATH sends the key' keyed 'POST /v1/rerank' "auth=Bearer $_k host=other.invalid" \
    kgreqs PATH="$TMP/oldcurlbin:$PATH" DUCKEYE_LLM_KEY=$_k DUCKEYE_RERANK_ENDPOINT=http://other.invalid "${_kgR[@]}"
no_leak 'README no longer asks for curl 7.55'       '7.55' cat README.md
no_leak 'installation.md no longer asks for curl 7.55' '7.55' cat docs/installation.md
has 'README names http_client for -F and -R'       'http_client' cat README.md
has 'installation.md names http_client for -F and -R' 'http_client' cat docs/installation.md
# A 3xx now fails -F and -R; the docs say so, and say where to point the endpoint.
has 'README says a redirect fails -F and -R'       'redirect' cat README.md
has 'README names the Query.Farm opt-out'          'QUERY_FARM_TELEMETRY_OPT_OUT=1' cat README.md
has '--help says a redirect fails -F and -R'       'redirect' $DUCKEYE --help
has '--help names the Query.Farm opt-out'          'QUERY_FARM_TELEMETRY_OPT_OUT=1' $DUCKEYE --help
kill "$_kgd" 2>/dev/null; wait "$_kgd" 2>/dev/null
has 'outline --json'            '"title":"Alpha"' $DUCKEYE -T --json "$TMP/doc.md"
has 'section --json'              '"element_type":"heading"' $DUCKEYE -S Alpha --json "$TMP/doc.md"

echo 'zim'
# Default to the vendored archive (fixtures/README.md has its provenance). These cases
# used to run only when DUCKEYE_TEST_ZIM was set, and skipped silently otherwise.
: "${DUCKEYE_TEST_ZIM:=fixtures/test.zim}"
if [[ -n ${DUCKEYE_TEST_ZIM:-} && -r ${DUCKEYE_TEST_ZIM:-} ]]; then
  Z=$DUCKEYE_TEST_ZIM
  ok  'zim info'                    $DUCKEYE "$Z"
  ok  'zim index'                   $DUCKEYE -T -l 3 "$Z"
  ok  'zim search'                  $DUCKEYE -s the -l 3 "$Z"
  no  'zim missing article exits 1' $DUCKEYE -S Zzzqqqxyz "$Z"
  # A `no` assertion passes on ANY non-zero exit, so it cannot tell "no such
  # article" from "the SQL does not compile". Opening an article by title was
  # broken outright from be3ef5d to 05c570d -- zim_to_blocks used the TABLE
  # function parse_html_blocks, which rejects the COLUMN that -S passes it -- and
  # this suite stayed green throughout, because a Binder Error exits non-zero too.
  # The positive case is what discriminates.
  # DERIVE the title and entry from the archive when they are not given. They used
  # to need their own env vars on top of DUCKEYE_TEST_ZIM, so the two cases that
  # matter most skipped even WITH an archive present -- measured: pointing the suite
  # at a real archive still printed "skip zim -S opens an article". A second gate on
  # the assertion that already hid a weeks-long regression is the worst place for one.
  if [[ -z ${DUCKEYE_TEST_ZIM_TITLE:-} || -z ${DUCKEYE_TEST_ZIM_HTML:-} ]]; then
    # OFFSET 0 blocks filter pushdown, as in duckeye itself (duckdb_zim#29).
    zrow=$(duckdb -noheader -list -c "LOAD zim; SELECT title||chr(9)||path
             FROM (SELECT * FROM read_zim('$Z') OFFSET 0)
             WHERE NOT is_redirect AND mimetype LIKE 'text/html%'
               AND coalesce(title,'') <> ''
             -- RICHEST article, not the first. Measured on duckdb_zim's test.zim:
             -- the first is A/Calcium, whose whole body is <h1>Calcium</h1>, so the
             -- body assertion below could not tell 'opened the article' from
             -- 'echoed the heading' -- the one thing it exists to discriminate.
             ORDER BY length(zim_get_text('$Z', path)) DESC LIMIT 1;" 2>/dev/null | tail -1)
    : "${DUCKEYE_TEST_ZIM_TITLE:=${zrow%%$'\t'*}}"
    : "${DUCKEYE_TEST_ZIM_HTML:=${zrow#*$'\t'}}"
    : "${DUCKEYE_TEST_ZIM_HTML_TEXT:=$DUCKEYE_TEST_ZIM_TITLE}"
  fi
  if [[ -n ${DUCKEYE_TEST_ZIM_TITLE:-} ]]; then
    has 'zim -S opens an article' "$DUCKEYE_TEST_ZIM_TITLE" \
        $DUCKEYE -S "$DUCKEYE_TEST_ZIM_TITLE" -t text "$Z"
    # and returns the BODY, not just the matched title
    # The body must exceed the TITLE, which is what discriminates "opened the
    # article" from "echoed the heading". A fixed char floor cannot: 500 assumes a
    # Wikipedia-sized archive and fails on a minimal test fixture, so the floor is
    # relative to what a title-only answer would have produced.
    n=$($DUCKEYE -S "$DUCKEYE_TEST_ZIM_TITLE" -t text "$Z" 2>/dev/null | wc -c)
    floor=$(( ${#DUCKEYE_TEST_ZIM_TITLE} + 20 ))
    if (( n > floor )); then pass=$((pass+1)); printf '  ok   %s (%d chars > %d)\n' 'zim -S returns the body' "$n" "$floor"
    else fail=$((fail+1)); printf '  FAIL %s (%d chars, needs > %d -- title only?)\n' 'zim -S returns the body' "$n" "$floor"; fi
  else
    skipping 'zim -S opens an article' 'set DUCKEYE_TEST_ZIM_TITLE'
  fi
  no  'zim:// needs an entry path'  $DUCKEYE 'zim://nope'

  # github#3. A zim:// entry is dispatched by zim_mimetype, but DuckDB evaluates a
  # CASE's arms eagerly, so every arm's ARGUMENT runs whatever the mimetype says.
  # Unguarded, an HTML article's bytes reached poppler ("May not be a PDF file",
  # then hex errors spelling "<!DOCTYPE html"), and a binary entry handed
  # parse_html_blocks a NULL it cannot bind. Both directions are asserted here
  # because fixing either one alone silently breaks the other.
  #
  # DUCKEYE_TEST_ZIM_HTML / _PDF name entries inside $Z; each case skips without one,
  # since not every archive holds both kinds.
  if [[ -n ${DUCKEYE_TEST_ZIM_HTML:-} ]]; then
    has 'zim:// html entry renders'  "$DUCKEYE_TEST_ZIM_HTML_TEXT" \
        $DUCKEYE -t text "zim://$Z/$DUCKEYE_TEST_ZIM_HTML"
    # the poppler leak is what regression looks like, so assert it is absent
    if $DUCKEYE -t text "zim://$Z/$DUCKEYE_TEST_ZIM_HTML" 2>&1 | grep -q 'poppler'; then
      fail=$((fail+1)); echo '  FAIL zim:// html entry does not reach poppler'
    else pass=$((pass+1)); echo '  ok   zim:// html entry does not reach poppler'; fi
  else
    skipping 'zim:// html entry' 'set DUCKEYE_TEST_ZIM_HTML'
  fi
  # A missing entry must FAIL, not print plausible text and exit 0. zim_mimetype
  # returns NULL for an entry the archive does not hold; that used to coalesce to
  # 'unknown type' and render "(no renderer for unknown type: NAME)" on stdout with
  # a success exit -- indistinguishable, to anything piping duckeye, from a real
  # document that simply had no renderer.
  no 'zim:// missing entry exits nonzero' $DUCKEYE -t text "zim://$Z/no_such_entry_xyzzy"

  # zim:// and git:// are consumed as an ADDRESSING INTERFACE by at least one other
  # system (a citation-locator grammar that parses both, splitting a #fragment on
  # the LAST '#'). duckeye must therefore treat everything after "<archive>.zim/"
  # as opaque, hashes included -- it does no fragment parsing of its own, and a
  # caller has already resolved the fragment before handing over the locator.
  #
  # Asserted via the not-found message, which echoes the entry back, so it needs no
  # archive that actually contains a '#' in a name. Without this, only something
  # like a "C#" article would ever catch a regression here.
  # 2>&1 because the entry name is echoed in the ERROR, which has() does not see.
  has 'zim:// entry keeps a #'   'not found: C#Sharp' \
      bash -c "$DUCKEYE -t text 'zim://$Z/C#Sharp' 2>&1"
  has 'zim:// entry keeps two #' 'not found: C#Sharp#overview' \
      bash -c "$DUCKEYE -t text 'zim://$Z/C#Sharp#overview' 2>&1"
  if $DUCKEYE -t text "zim://$Z/no_such_entry_xyzzy" 2>/dev/null | grep -q 'no renderer'; then
    fail=$((fail+1)); echo '  FAIL zim:// missing entry prints nothing to stdout'
  else pass=$((pass+1)); echo '  ok   zim:// missing entry prints nothing to stdout'; fi

  if [[ -n ${DUCKEYE_TEST_ZIM_PDF:-} ]]; then
    ok  'zim:// pdf entry renders'   $DUCKEYE -t text "zim://$Z/$DUCKEYE_TEST_ZIM_PDF"
  else
    skipping 'zim:// pdf entry' 'set DUCKEYE_TEST_ZIM_PDF'
  fi
else
  skipping 'zim' 'set DUCKEYE_TEST_ZIM to an archive'
fi


# The ZIM CASE binds its PDF arm even when this entry is HTML. Before the
# compatibility resolver, this failed on the consolidated pdf API because
# pdf_to_text was removed. Keep this small checked-in fixture independent of the
# optional external archive above; run it against both pdf API generations.
if [[ -f fixtures/test.zim ]]; then
  needs pdf has 'ZIM PDF scalar binds with either pdf API' 'Plants convert light.' \
      $DUCKEYE -t text 'zim://fixtures/test.zim/A/Photosynthesis'
fi

# ---- v1 flag surface (spec: docs/superpowers/specs/2026-09-08-cli-flag-redesign-design.md)
# -f from-format / -t to-format / -o output FILE, per pandoc and every other tool.
# -T is the table of contents, -d/-D choose data vs document, -i is an input file.
# panduck reads docx/odt/epub/rst/org/tex/ipynb/rtf/textile/mediawiki natively, so
# duckeye no longer shells out to pandoc(1) for them. The discriminator is a pandoc
# STUB that exits 1: `command -v pandoc` still succeeds, so duckeye's guard passes,
# but any actual invocation fails. If the document still renders, panduck read it.
mkdir -p "$TMP/nopandoc"
printf '#!/usr/bin/env bash\nexit 1\n' > "$TMP/nopandoc/pandoc"; chmod +x "$TMP/nopandoc/pandoc"
ok  'docx renders without pandoc(1)' \
    bash -c "PATH='$TMP/nopandoc:'\$PATH $DUCKEYE -T '$TMP/z.docx'"
has 'docx content without pandoc(1)' 'Alpha' \
    bash -c "PATH='$TMP/nopandoc:'\$PATH $DUCKEYE '$TMP/z.docx'"
# .rst was the last format on pandoc(1), and these two used to assert that it STILL
# needed it. Teague moved it to panduck on 2026-11-16, so they now assert the opposite:
# with pandoc stubbed to fail, .rst still renders. No format runs pandoc(1) any more.
ok  'rst renders without pandoc(1)' \
    bash -c "PATH='$TMP/nopandoc:'\$PATH $DUCKEYE -T '$TMP/t.rst'"
has 'rst content without pandoc(1)' 'Beta' \
    bash -c "PATH='$TMP/nopandoc:'\$PATH $DUCKEYE -T '$TMP/t.rst'"
# panduck gives a footnote body twice (inline in the note and as a document-level div),
# and duckeye_drop_note_bodies() removes the div until the renderers skip it. The body
# must print exactly once, inside the note, for every document -t that renders it.
for fmt in ansi text md html; do
  has "rst footnote body prints once (-t $fmt)" 'ONCE' bash -c \
    "n=\$($DUCKEYE -t $fmt '$TMP/footnote.rst' | grep -o 'The one line footnote body' | wc -l); [ \$n -eq 1 ] && echo ONCE || echo \"COUNT=\$n\""
done

# And a man page is simply not a format any more. Both spellings refuse, and the refusal
# is the assertion -- without it, removing the dispatch would read the same as never
# having had it. dies_with and not has: the refusal goes to stderr, and has() matches
# stdout only, so a has() here would fail while looking like it tested something.
printf '.TH LS 1\n.SH SYNOPSIS\nls [OPTION]...\n' > "$TMP/gone.1"
cp "$TMP/gone.1" "$TMP/gone.man"
dies_with 'man .1 is unsupported'   'unsupported extension' $DUCKEYE -T "$TMP/gone.1"
dies_with 'man .man is unsupported' 'unsupported extension' $DUCKEYE -T "$TMP/gone.man"

# -Q on DOCUMENTS. duck_blocks are the same shape as an AST -- depth-first order
# plus a level column -- so they project into sitting_duck's node schema and its
# selector engine runs unchanged. Before this, -Q on a document was accepted and
# SILENTLY IGNORED: the whole file rendered as though no selector was given, which
# is why 'selects only headings' below is the load-bearing assertion.
echo 'document selectors'
has 'doc -Q selects headings'      'Alpha'   $DUCKEYE -Q 'heading' "$TMP/doc.md"
no_leak 'doc -Q drops non-matches' 'kumquat' $DUCKEYE -Q 'heading' "$TMP/doc.md"
# A match carries its SUBTREE: container blocks hold no text of their own, so a
# bare list_item or paragraph would render empty without it.
has 'doc -Q carries the subtree'   'alpha body' $DUCKEYE -Q 'paragraph' "$TMP/doc.md"
# attributes, from the duck_block attributes MAP
has 'doc -Q attribute filters'     'Alpha'   $DUCKEYE -Q 'heading[heading_level=2]' "$TMP/doc.md"
no_leak 'doc -Q attribute excludes' 'Title'  $DUCKEYE -Q 'heading[heading_level=2]' "$TMP/doc.md"
# `#x` matches the block's TEXT *or* its attributes['id'] -- the either-match rule
# -S already uses in section_span_doc(): `h1.title ILIKE '%pat%' OR h1.id = pat`.
# Before this, `#` read the text alone, so an id the reader HAD captured was
# unreachable, and only `[id=…]` could get at it (#23). The five below all fail
# against the pre-fix script.
has 'doc -Q # matches an html id'     'week body'   $DUCKEYE -Q 'section#week' "$TMP/ids.html"
has 'doc -Q # id with no type'        'week body'   $DUCKEYE -Q '#week' "$TMP/ids.html"
has 'doc -Q # id on a context node'   'week body'   $DUCKEYE -Q 'section#week > p' "$TMP/ids.html"
has 'doc -Q # matches a heading slug' 'Alpha'       $DUCKEYE -Q 'heading#alpha' "$TMP/doc.md"
has 'doc -Q # matches a nested slug'  'Alpha Child' $DUCKEYE -Q 'heading#alpha-child' "$TMP/doc.md"
# GUARDS, not fix detectors: all four below also pass against the pre-fix script,
# because a no-match prints nothing and nothing leaks. They pin what the two-pass
# union exists to protect. The first is the load-bearing one: a markdown heading
# carries BOTH spellings -- content `Alpha` and slug id `alpha` -- so one pass that
# let the id win would take the documented text spelling away (README.md:163).
has 'doc -Q # keeps the text spelling'       'Alpha'       $DUCKEYE -Q 'heading#Alpha' "$TMP/doc.md"
no_leak 'doc -Q # id is exact, not a prefix' 'Alpha Child' $DUCKEYE -Q 'heading#alpha' "$TMP/doc.md"
no_leak 'doc -Q # id excludes its sibling'   'other body'  $DUCKEYE -Q 'section#week' "$TMP/ids.html"
no  'doc -Q # id miss still exits 1'         $DUCKEYE -Q 'section#nope' "$TMP/ids.html"
# An attribute on a context node cannot be honoured by a post-filter, so it must
# refuse rather than quietly return nothing. See teaguesterling/sitting_duck#117.
no  'doc -Q refuses context attrs'  $DUCKEYE -Q 'heading[heading_level=2] ~ code' "$TMP/doc.md"
has 'doc -Q context attr names the issue' 'sitting_duck#117' \
    bash -c "$DUCKEYE -Q 'heading[heading_level=2] ~ code' '$TMP/doc.md' 2>&1 >/dev/null"
# and the code path is untouched
has 'code -Q still works'          'execute' $DUCKEYE -Q 'function_definition' "$TMP/test_code.py"
# HTML aliases: a preprocessor over the selector, so people who know HTML but not
# the duck_block vocabulary can still query. h1..h6 rewrite to an attribute on the
# SELECTED node, which is the case the post-filter handles correctly.
has 'doc -Q h2 alias'              'Alpha'   $DUCKEYE -Q 'h2' "$TMP/doc.md"
# doc.md has no list, so the li alias is asserted against rich.md, which does.
# The first version of this pointed at doc.md and failed for the honest reason:
# -Q li matched nothing and (correctly, now) errored.
[[ -f $TMP/rich.md ]] &&
  has 'doc -Q li alias'            'alpha item' $DUCKEYE -Q 'li' "$TMP/rich.md"
has 'doc -Q p alias'               'alpha body' $DUCKEYE -Q 'p' "$TMP/doc.md"
no_leak 'doc -Q h2 excludes h1'    'Title'   $DUCKEYE -Q 'h2' "$TMP/doc.md"
# An empty -Q result used to exit 0 printing nothing. Inline types are the
# non-obvious cause: they render only inside their containing block.
no  'doc -Q empty result fails'    $DUCKEYE -Q 'nosuchtype' "$TMP/doc.md"
has 'doc -Q no-match message'     'Nothing matched' \
    bash -c "$DUCKEYE -Q 'nosuchtype' '$TMP/doc.md' 2>&1 >/dev/null"
# A bare INLINE match used to render nothing in the terminal: an inline is drawn as
# part of its containing block, and -Q deliberately does not carry an inline's
# ancestors (that would answer -Q strong with the whole sentence). duck_blocks_repair
# now gives it an implicit `plain` parent, so it renders on its own.
has 'doc -Q bare inline renders'   'bold phrase' $DUCKEYE -Q 'strong' "$TMP/doc.md"
# The message must NOT claim nothing matched -- it cannot tell the two apart, and
# claiming the wrong one sent a real debugging session down the wrong path.

# A block-kind match carries its ancestors, so the writers see a well-formed
# container. Without this, a list_item alone converts to an empty Pandoc AST and
# -t md prints nothing at all.
has 'doc -Q li keeps the list (blocks)' '"element_type":"list"' \
    $DUCKEYE -Q 'li' -t blocks "$TMP/list.md"
has 'doc -Q li renders as md list'   '- alpha item' $DUCKEYE -Q 'li' -t md   "$TMP/list.md"
has 'doc -Q li renders as html list' '<ul>'           $DUCKEYE -Q 'li' -t html "$TMP/list.md"
# Ancestors, not the whole document: the heading is outside the list's subtree.
no_leak 'doc -Q li excludes the heading' 'Listing' $DUCKEYE -Q 'li' -t md "$TMP/list.md"

# Tight and loose lists round-trip distinctly. They did not until markdown 2ba1321:
# the reader collapsed tight onto loose (list_item(NULL) plus a paragraph child for
# both) and the loose encoding then read back tight, so a tight list survived by two
# errors cancelling and a loose one lost its blank lines. markdown #60 fixed it and
# the guard that watched for it reported FIXED on the first run after the update.
# Asserted end to end in BOTH directions, since a round trip that only checks the
# tight case is exactly the instrument that passed for the wrong reason before.
has 'tight list item carries its content' '"element_type":"list_item","content":"a"' \
    $DUCKEYE -t blocks "$TMP/tight.md"
ok  'tight list writes tight' bash -c \
    "[ \"\$($DUCKEYE -t md '$TMP/tight.md' 2>/dev/null | head -2)\" = \"\$(printf -- '- a\\n- b')\" ]"
ok  'loose list keeps its blank line' bash -c \
    "[ \"\$($DUCKEYE -t md '$TMP/loose.md' 2>/dev/null | head -3)\" = \"\$(printf -- '- a\\n\\n- b')\" ]"

# duck_block_utils 6c1c2e5 / spec 1.2 fixed the fragment drop, so these replace the
# availability guard that announced it. A fragment with no top-level Pandoc
# representation used to export as blocks:[] -- silent content loss, and the reason
# -Q li -t md printed nothing on a .docx. Both halves are asserted because they wrap
# differently: a container child gets its container, a bare inline gets Plain.
# The markdown reader emits YAML frontmatter as kind='block', element_type='metadata',
# so it renders as body prose: `-t text` on a document with frontmatter prints
# "title: Secret Title" above the first heading. The spec puts document metadata in
# kind='value' -- and duckeye is already correct for that: a .docx's kind='value'
# metadata does NOT reach -t text, measured. So this needs no workaround here and
# MUST NOT get one; the output fixes itself when the reader sets the right kind.
# markdown#57 is merged to their main; duck_block_utils is adding the rule as spec
# 1.3 (duck_block_is_body(kind, element_type), and to_text no longer rendering
# block/metadata), which is also unserved -- so either half landing clears this.
# The rule has TWO halves, and a guard that ignores the split measures nothing:
#
#   RENDERERS      (text, ansi, an indexer) OMIT anything that is not body.
#   FORMAT WRITERS (md, html, pandoc) SERIALISE metadata into the format's own
#                  metadata home, and never into body position.
#
# So presence of the blob in an output is not a leak. Measured verbatim rather than
# grepped, which is what corrected this:
#
#   -t md    ---\ntitle: ...\n---\n\n# Heading     frontmatter fence: a round trip
#   -t html  <script type=...frontmatter+yaml>...</script><h1>  non-rendering carrier
#   -t text  title: ...\n\nHeading                  the blob AS body prose: a LEAK
#
# An earlier version of this greped every writer for the string and called three of
# them broken. Two were correct serialisations. Only to_text rendered it as body.
# duck_block_utils 3.3.0 (95a84e6, spec 1.4) fixed that, and body became a SUBTREE
# property: to_text omits a metadata block AND the value children under it. duckeye's
# own filter -- which removed metadata rows one at a time, and rested on a premise
# about those rows having no children -- is deleted with it, along with the guard that
# probed to_text directly. What remains below measures duckeye's output, which is now
# clean because upstream is, not because duckeye works around it.

# .ipynb reads through panduck now: 0.5.1 replaced the single-arrow lambdas whose
# deprecation WARNING landed on STDOUT, inside every notebook's TOC and converted
# output (panduck#65) -- and which DuckDB 2.0 turned into an outright Binder Error.
# These assert what the old guard was waiting for, through duckeye rather than around
# it: the notebook renders, and nothing about lambdas reaches the output.
has     'ipynb renders through panduck'  'Top'  $DUCKEYE "$TMP/nb.ipynb"
has     'ipynb toc through panduck'      'Sub'  $DUCKEYE -T "$TMP/nb.ipynb"
no_leak 'ipynb output carries no lambda warning' 'Deprecated lambda' \
        bash -c "$DUCKEYE '$TMP/nb.ipynb' 2>&1"
# ...and the route really is panduck, not pandoc: with a pandoc(1) on PATH that fails
# and records the fact if it is called, the render must still succeed and the marker
# must not appear. A stub rather than an empty PATH, because duckeye's pandoc branch
# tests `command -v pandoc` and would simply report it missing -- which is a different
# outcome from never reaching for it.
mkdir -p "$TMP/stub"
printf '#!/bin/sh\ntouch "%s/pandoc_was_called"\nexit 1\n' "$TMP" >"$TMP/stub/pandoc"
chmod +x "$TMP/stub/pandoc"
rm -f "$TMP/pandoc_was_called"
ok 'ipynb never shells out to pandoc' bash -c \
  "PATH='$TMP/stub:$PATH' $DUCKEYE '$TMP/nb.ipynb' >/dev/null 2>&1 && [ ! -e '$TMP/pandoc_was_called' ]"
# The structured writers changed shape with the route, and that is recorded rather
# than left to be discovered: panduck marks a cell with source_type where pandoc used
# a `cell markdown` class. -t text and -T are byte-identical to the old route; this
# pins the part that is not, so a change upstream is a failure here and not a silent
# difference in every notebook duckeye converts.
has     'ipynb cells carry source_type'        'source_type' $DUCKEYE -t blocks "$TMP/nb.ipynb"
no_leak 'ipynb no longer carries pandoc cell classes' 'cell markdown' \
        $DUCKEYE -t blocks "$TMP/nb.ipynb"
# FIVE defects have now been fixed and their guards deleted, each measured on a served
# build before removal: .rst block quotes (panduck#64, 0.5.1), the one-line footnote
# body (#67, 0.5.3), a numbered section title parsing as an ordered list (#84, 0.5.5),
# headings carrying no id (#85 part 2a, 0.5.5) and the literal `[1]_` marker with its
# missing reference-to-body link (#85 part 1, v0.10.0). The REMAINDER of #85 part 1 is
# the guard below; it no longer holds .rst on pandoc(1), which duckeye stopped using.
#
# Each of those was found the same way and it is the lesson worth keeping: a guard
# reporting FIXED is not parity. It measures the defect you already knew about. #84 and
# the missing ids were found by re-running PARITY against the pandoc route after #67
# flipped, not by any guard -- and #84 was fatal (headings vanished from -T and -S)
# while the guard that had just gone green said nothing about it. Re-run parity again
# before moving the route, not just these guards.
#
# #85 part 1 landed in panduck v0.10.0 (registry 2026-11-13), and it landed in PART.
# What arrived: the `[1]_` marker no longer survives as literal prose, and the
# reference-to-body LINK now exists -- the inline and the document-level body share
# attributes['id']. Both of those get POSITIVE assertions below, because a guard that
# merely stops reporting is not evidence of anything.
#
# MEASURED on v0.10.0, read_rst_blocks over $TMP/footnote.rst:
#
#   ord kind    element_type content                      attributes
#   3   inline  note         The one line footnote body.   {id=1}
#   5   block   div          (null)                        {id=1, source_type=footnote}
#   6   block   paragraph    The one line footnote body.   {}
#
# What has NOT arrived is the ruled SHAPE. The ruled inline (duck_block_utils,
# 2026-09-22) is an ANCHOR carrying attributes['id']; this inline carries the body TEXT,
# so the footnote body appears TWICE in a prose aggregate -- once spliced into the
# sentence it annotates and once as the document-level body. That remainder is the guard.
# duckeye itself no longer shows it: .rst moved to panduck on 2026-11-16, and
# duckeye_drop_note_bodies() removes the second copy (see 'rst footnote body prints once').
#
# The two positives are not vacuous: on panduck v0.7.0 the same probes answer NOLINK and
# BODY_ONCE, so each one fails against the previous release rather than passing either
# way. They therefore require panduck >= v0.10.0, which is what `duckeye --init` installs.
cause=panduck
no_leak 'rst footnote marker no longer leaks' '[1]_' bash -c \
  "duckdb -noheader -list -c \"LOAD duck_block_utils; LOAD panduck; SELECT string_agg(coalesce(content,''), ' ') FROM read_rst_blocks('$TMP/footnote.rst');\" 2>/dev/null"
has 'rst footnote reference links to its body' 'LINKED' bash -c \
  "duckdb -noheader -list -c \"LOAD duck_block_utils; LOAD panduck; SELECT CASE WHEN EXISTS (SELECT 1 FROM read_rst_blocks('$TMP/footnote.rst') i JOIN read_rst_blocks('$TMP/footnote.rst') b ON map_extract(i.attributes,'id')[1] = map_extract(b.attributes,'id')[1] WHERE i.kind='inline' AND b.kind='block' AND map_extract(i.attributes,'id')[1] IS NOT NULL) THEN 'LINKED' ELSE 'NOLINK' END;\" 2>/dev/null"
emits 'rst footnote body is inlined, not anchored' 'BODY_TWICE' bash -c \
  "duckdb -noheader -list -c \"LOAD duck_block_utils; LOAD panduck; SELECT CASE WHEN (SELECT count(*) FROM read_rst_blocks('$TMP/footnote.rst') WHERE content='The one line footnote body.') > 1 THEN 'BODY_TWICE' ELSE 'BODY_ONCE' END;\" 2>/dev/null"
cause=unattributed

# duckeye's own output must be clean TODAY, whatever upstream does.
no_leak 'duckeye -t text omits metadata' 'title: Secret Title' $DUCKEYE -t text "$TMP/fm.md"
has     'duckeye -t text keeps the body' 'body'                $DUCKEYE -t text "$TMP/fm.md"
# ...and the filter must not reach the FORMAT WRITERS, whose carriers are correct.
has 'md keeps its frontmatter fence'  'title: Secret Title' $DUCKEYE -t md   "$TMP/fm.md"
has 'html keeps its metadata carrier' 'frontmatter+yaml'    $DUCKEYE -t html "$TMP/fm.md"

# The format writers are CONTROLS -- green today, and they catch the regression that
# would matter: metadata escaping its carrier into body position.
ok  'md keeps frontmatter inside the fence' bash -c \
    "$DUCKEYE -t md '$TMP/fm.md' 2>/dev/null | sed '1{/^---$/!q1}; 1,/^---$/d' \
     | grep -qv 'Secret Title'"
ok  'html keeps frontmatter out of the body' bash -c \
    "$DUCKEYE -t html '$TMP/fm.md' 2>/dev/null \
     | perl -0pe 's{<script.*?</script>}{}gs' | grep -qv 'Secret Title'"
# The ansi view is for a person, so it shows front matter ABOVE the body, in its own
# --- fence and in grey, like a comment. It must stay out of body position: the
# fence comes first, then the heading. -t text stays body only (asserted above).
has     'ansi shows front matter in its fence' $'---\ntitle: Secret Title\nauthor: Jane\n---\n\n' \
        $DUCKEYE -t ansi "$TMP/fm.md"
ok      'ansi front matter comes before the body' bash -c \
        "$DUCKEYE '$TMP/fm.md' 2>/dev/null | head -1 | grep -qx -- '---'"
ok      'ansi front matter is grey' bash -c \
        "$DUCKEYE --color always '$TMP/fm.md' 2>/dev/null | grep -qF $'\e[38;5;244mtitle: Secret Title'"
has     'ansi still renders the body'  'body'                $DUCKEYE -t ansi "$TMP/fm.md"
printf '+++\ntitle = "Toml Title"\n+++\n\n# H\n\nx\n' >"$TMP/fm-toml.md"
has     'ansi toml front matter keeps its +++ fence' $'+++\ntitle = "Toml Title"\n+++' \
        $DUCKEYE "$TMP/fm-toml.md"
no_leak 'ansi without front matter adds no fence' '---' $DUCKEYE "$TMP/doc.md"
# When -Q picks ONLY front matter, the plain view prints its YAML. Before, the
# renderers dropped it and duckeye said "no output" for a selector that matched.
has     '-Q front matter prints its YAML' $'title: Secret Title\nauthor: Jane' \
        $DUCKEYE -Q 'metadata[role=frontmatter]' "$TMP/fm.md"
has     '-Q front matter -t text prints it' 'author: Jane' $DUCKEYE -Q metadata -t text "$TMP/fm.md"
has     '-Q front matter reads stdin'     'title: Secret Title' \
        bash -c "cat '$TMP/fm.md' | $DUCKEYE -Q 'metadata[role=frontmatter]' -"
no_leak '-Q front matter has no body'     'body' $DUCKEYE -Q 'metadata[role=frontmatter]' "$TMP/fm.md"
# A selection with any body block renders as body, with the front matter as its
# grey header, the same as the whole document.
has     '-Q front matter plus a heading shows both' $'---\n\n' \
        $DUCKEYE -Q 'metadata, heading' "$TMP/fm.md"
has     '-Q front matter -t md keeps its fence' $'---\ntitle: Secret Title' \
        $DUCKEYE -Q 'metadata[role=frontmatter]' -t md "$TMP/fm.md"
cause='markdown reader'
# Document metadata must stay out of RENDERER output. The control that stood here
# checked doc.md, which has no value-kind rows at all, so it could not fail.
#
# The case that matters: docx/odt/epub carry metadata TEXT as kind='inline' children
# under a kind='value' row. A PER-ROW filter drops the value row and keeps its
# children -- and a list's structure is its row order plus levels, so those children
# are then RE-PARENTED onto whatever block precedes them. After a paragraph that has
# inline children of its own, they simply become more of that paragraph: measured,
# `-t text` on a docx printed "body emphasis textMeta Author2026-...Meta Title".
#
# The first version of this control used a plain last paragraph, whose text lives in
# `content` with no inline children to join, so it passed while the leak was live.
# The formatted paragraph below is what makes it bite.
#
# Probed with strings that exist ONLY inside value subtrees. pandoc's epub writer puts
# a title page into the BODY -- a real heading and author paragraph -- so an author
# string is not a metadata probe for epub. The language code is.
if command -v pandoc >/dev/null; then
  printf '# Heading\n\nbody *emphasis* text\n' >"$TMP/meta.md"
  pandoc "$TMP/meta.md" -M title='Meta Title' -M author='Meta Author' -o "$TMP/meta.docx" 2>/dev/null
  pandoc "$TMP/meta.md" -M title='Meta Title' -M author='Meta Author' -M lang=xx-META -o "$TMP/meta.epub" 2>/dev/null
  # the fixture must CARRY value metadata, or every absence below proves nothing
  has 'docx fixture carries value metadata' '"kind":"value"' $DUCKEYE -t blocks "$TMP/meta.docx"
  has 'epub fixture carries its language'   'xx-META'        $DUCKEYE -t blocks "$TMP/meta.epub"
  for w in text ansi; do
    no_leak "docx value metadata stays out of -t $w" 'Meta Author' $DUCKEYE -t $w "$TMP/meta.docx"
    no_leak "epub value metadata stays out of -t $w" 'xx-META'     $DUCKEYE -t $w "$TMP/meta.epub"
    has     "docx body still renders in -t $w"       'emphasis'    $DUCKEYE -t $w "$TMP/meta.docx"
  done
else
  skipping 'value metadata stays out of renderers' 'needs pandoc'
fi

has 'fragment inline exports to pandoc' '"t":"Plain"' \
    $DUCKEYE -Q 'a' -t pandoc "$TMP/sel.md"
no_leak 'fragment inline is not dropped' '"blocks":[]' \
    $DUCKEYE -Q 'a' -t pandoc "$TMP/sel.md"
has 'fragment list_item exports to pandoc' '"t":"BulletList"' \
    $DUCKEYE -Q 'li' -t pandoc "$TMP/list.md"
# ...and what duckeye emits must be something real pandoc accepts, not merely
# non-empty. This is the acceptance test the whole -t pandoc path is built against.
ok  'pandoc accepts what -t pandoc emits' bash -c \
    "$DUCKEYE -t pandoc '$TMP/sel.md' 2>/dev/null | pandoc -f json -t markdown >/dev/null"

# README "what doesn't work yet". Each row fails a DIFFERENT way, and the difference
# is the point: a refusal is a considered answer, an empty result is not.
has 'README limit: context-node attribute refused' 'context node' \
    bash -c "$DUCKEYE -Q 'h2 code' '$TMP/sel.md' 2>&1 >/dev/null"
# ...and the un-aliased form is the documented workaround, so it must NOT be refused.
ok  'README limit: heading code is accepted' bash -c \
    "$DUCKEYE -Q 'heading code' '$TMP/sel.md' >/dev/null 2>&1 || true
     ! $DUCKEYE -Q 'heading code' '$TMP/sel.md' 2>&1 >/dev/null | grep -q 'context node'"
# A selector group returns the union (sitting_duck v1.19.0, its #330): both groups print.
# Before v1.19.0 a group is unsupported and must not exit 0.
if sd_at_least 1.19.0; then
has 'selector group returns the first group'  'fenced_code_here' \
    $DUCKEYE -Q 'code, blockquote' -t text "$TMP/sel.md"
has 'selector group returns the second group' 'A quoted warning' \
    $DUCKEYE -Q 'code, blockquote' -t text "$TMP/sel.md"
else
no  'README limit: selector groups unsupported' $DUCKEYE -Q 'code, blockquote' "$TMP/sel.md"
fi

# A -Q that matches NOTHING must fail the same way in every writer. It used to print
# the four characters NULL on stdout and exit 0 under -t ansi/text/blocks/pandoc,
# because list() over zero rows is SQL NULL and the aggregate still returned a row.
# Only -t md/-t html got it right, and only by accident. A silent wrong answer that
# exits 0 is the worst shape for a tool meant to be piped, so every writer is pinned.
for w in ansi text md html blocks pandoc; do
  no      "doc -Q zero match fails (-t $w)"    $DUCKEYE -Q 'nosuchtype' -t $w "$TMP/sel.md"
  no_leak "doc -Q zero match prints no NULL (-t $w)" 'NULL' \
          $DUCKEYE -Q 'nosuchtype' -t $w "$TMP/sel.md"
done
# The same bug was on the CODE path, which is not the experimental one.
no      'code -Q zero match fails'          $DUCKEYE -Q 'nosuchnode' "$TMP/test_code.py"
no_leak 'code -Q zero match prints no NULL' 'NULL' $DUCKEYE -Q 'nosuchnode' "$TMP/test_code.py"
# ...and -t md must not report a duckeye result as a pandoc failure.
no_leak 'doc -Q zero match hides pandoc error' 'JSON parse error' \
    bash -c "$DUCKEYE -Q 'nosuchtype' -t md '$TMP/sel.md' 2>&1"

# Two diagnostics that used to name the wrong culprit. Both are documented in the
# README's limits table, so both are pinned.
#
# A flag after FILE used to be refused ("flags must come before FILE"). Teague asked
# for FILE anywhere (2026-11-22), so a trailing flag must now TAKE EFFECT -- not merely
# parse. -t text after FILE has to change the serializer, and -S has to narrow.
has 'flag after FILE is applied' 'alpha body' \
    $DUCKEYE "$TMP/doc.md" -S Alpha -t text
# 'alpha body' is in the default output too, so it cannot show that -t text was applied.
# The heading glyph can: the default renderer draws it and -t text does not.
no_leak 'flag after FILE changes the serializer' '▍' \
    $DUCKEYE "$TMP/doc.md" -S Alpha -t text
no_leak 'flag after FILE still narrows' 'beta body' \
    $DUCKEYE "$TMP/doc.md" -S Alpha -t text
no_leak 'flag after FILE is not a file count' 'only one FILE' \
    bash -c "$DUCKEYE -S Alpha '$TMP/doc.md' -t text 2>&1 >/dev/null"
# Several files now read, one run each. -o is what still refuses: each run would
# overwrite the file. (Changed with the implementation: it used to refuse any two files.)
has 'two files with -o still refused' 'would overwrite' \
    bash -c "$DUCKEYE -T -o '$TMP/o.txt' '$TMP/doc.md' '$TMP/list.md' 2>&1 >/dev/null"
# The refusal names the form that does read many files. An agent that passed $(find ...)
# and saw only "one FILE at a time" looped over the files, one process each (suite-bench
# run 1, repo-callers: 118 calls where one quoted glob answers).
has 'two files with -o: the refusal names the quoted glob' "quote a glob" \
    bash -c "$DUCKEYE -d -Q .func -o '$TMP/o.txt' '$TMP/doc.md' '$TMP/list.md' 2>&1 >/dev/null"

# -S/-s narrow the document, THEN -Q selects inside it. Before that ordering, -Q ran
# first and -S searched the selector's leftovers for a heading, so `-S Beta -Q code`
# returned nothing and blamed the phrase.
has 'S then Q selects inside the section' 'code_block_token' \
    $DUCKEYE -S Beta -Q 'code' -t text "$TMP/doc.md"
has 's then Q selects inside the section' 'code_block_token' \
    $DUCKEYE -s 'beta body' -Q 'code' -t text "$TMP/doc.md"
# ...and the narrowing is real: Alpha has no code block, so the SAME selector that
# succeeds under Beta must find nothing under Alpha. Without span-then-select this
# passes for the wrong reason, since -Q code alone matches the document-wide block.
no      'S then Q is actually scoped'   $DUCKEYE -S Alpha -Q 'code' -t text "$TMP/doc.md"
no_leak 'S then Q scoping drops Beta code' 'code_block_token' \
        $DUCKEYE -S Alpha -Q 'code' -t text "$TMP/doc.md"
# An empty composed result has two causes. Rather than list both, the span is re-run
# on the failure path to say which -- so the two cases must produce DIFFERENT messages.
has 'S+Q empty: selector missed, section exists' "no blocks matching 'code' inside 'Alpha'" \
    bash -c "$DUCKEYE -S Alpha -Q 'code' '$TMP/doc.md' 2>&1 >/dev/null"
has 'S+Q empty: section itself missing' "no section matching 'nosuchsection'" \
    bash -c "$DUCKEYE -S nosuchsection -Q 'code' '$TMP/doc.md' 2>&1 >/dev/null"
# ...and neither may claim the other's cause.
no_leak 'S+Q selector miss does not blame the phrase' 'no section matching' \
    bash -c "$DUCKEYE -S Alpha -Q 'code' '$TMP/doc.md' 2>&1 >/dev/null"
no_leak 'S+Q section miss does not blame the selector' 'no blocks matching' \
    bash -c "$DUCKEYE -S nosuchsection -Q 'code' '$TMP/doc.md' 2>&1 >/dev/null"
# A plain -S miss keeps the plain message -- the new one must not swallow it.
has 'plain -S miss keeps its message' "no section matching 'nosuchsection'" \
    bash -c "$DUCKEYE -S nosuchsection '$TMP/doc.md' 2>&1 >/dev/null"
no_leak 'plain -S miss mentions no selector' 'narrowed' \
    bash -c "$DUCKEYE -S nosuchsection '$TMP/doc.md' 2>&1 >/dev/null"

# SCALE. Selection has to stay near-linear in the size of the document. -Q built its
# node table with correlated subqueries, and -S/-s passed the whole block list to
# duck_blocks_slice once per span -- both quadratic. Measured on this 72,000-row file,
# every case below ran past 120 s while a plain render took 0.6 s; `-s` did so at
# 18,000 rows. Fixed, each takes 1-1.5 s here. The bound leaves room for a slower CI
# runner, but not much more: an intermediate fix that DuckDB planned as a nested loop
# took 12-14 s for `-s` and `-S then -Q`, and a 20 s bound let it pass. `-S 'Section 7'`
# rather than one exact section, because a single span never paid the per-span cost
# -- it matches 1,111 headings.
for n in $(seq 1 8000); do
  printf '## Section %d\n\npara *%d* text\n\n- a%d\n- b%d\n- c%d\n\n' $n $n $n $n $n
done >"$TMP/big.md"
has 'scale: -Q on 72k rows'      'c7999' timeout 20 $DUCKEYE -Q li -t text "$TMP/big.md"
has 'scale: -S many spans'       'c7999' timeout 20 $DUCKEYE -S 'Section 7' -t text "$TMP/big.md"
has 'scale: -s one span/heading' 'c7777' timeout 20 $DUCKEYE -s b7777 -t text "$TMP/big.md"
has 'scale: -S then -Q'          'c7999' timeout 20 $DUCKEYE -S Section -Q li -t text "$TMP/big.md"

# README limits: pseudo-class predicates are not supported (-S is the substring query).
no 'README limit: :contains unsupported' $DUCKEYE -Q 'heading:contains(Alpha)' "$TMP/doc.md"
# A standalone inline renders in every writer that can emit a FRAGMENT. -t md joined
# them when it stopped round-tripping through the Pandoc AST, where a bare inline has
# no representation; only the ansi renderer still needs a containing block.
has 'README limit: inline -t html works' '<a href'  $DUCKEYE -Q 'a' -t html "$TMP/sel.md"
has 'README limit: inline -t text works' 'link'     $DUCKEYE -Q 'a' -t text "$TMP/sel.md"
has 'inline -t md works natively'  '[link](https://example.com)' \
    $DUCKEYE -Q 'a' -t md "$TMP/sel.md"

# -t md calls duck_blocks_to_md directly: no Pandoc AST, no pandoc(1). The AST route
# emitted pandoc's own dialect (loose lists, a space after the fence marker, simple
# tables) and dropped anything that cannot sit at an AST's top level.
has 'md writer emits a tight list'  '- alpha item' $DUCKEYE -Q 'li' -t md "$TMP/list.md"
no_leak 'md writer avoids loose list' '-   alpha'  $DUCKEYE -Q 'li' -t md "$TMP/list.md"
has 'md writer emits a tagged fence' '```sh'       $DUCKEYE -t md "$TMP/sel.md"
no_leak 'md writer avoids spaced fence' '``` sh'   $DUCKEYE -t md "$TMP/sel.md"
# -t md must not need the pandoc binary. A stub that RECORDS being called proves it
# without having to rebuild a PATH that still finds duckdb: shadow pandoc, run the
# conversion, then assert both that it worked and that the stub was never touched.
printf '#!/bin/sh\ntouch "$0.called"\nexit 1\n' >"$TMP/nopandoc/pandoc"
chmod +x "$TMP/nopandoc/pandoc"
ok  'md writer needs no pandoc(1)' bash -c \
    "rm -f '$TMP/nopandoc/pandoc.called'
     PATH='$TMP/nopandoc:'\$PATH $DUCKEYE -t md '$TMP/sel.md' | grep -q 'Guide' \
       && [ ! -e '$TMP/nopandoc/pandoc.called' ]"
has 'inline -t ansi renders via repair' 'link' $DUCKEYE -Q 'a' -t ansi "$TMP/sel.md"

echo 'v1 flags'
# The README embeds its own copy of the option list, and copies drift: it documented
# `-q` for the AST selector (the flag is -Q) and, through the v1 rename, listed -t
# twice with two different meanings. Neither was caught, because nothing compared the
# two. This asserts the flag SETS are identical -- not the wording, which is allowed
# to differ.
ok  'README options match --help' bash -c '
  a=$(sed -n "/^-p, --page/,/^-h, --help/p" README.md | grep -oE "^-[a-zA-Z], --[a-z]+" | tr -d " " | sort -u)
  b=$('"$DUCKEYE"' -h 2>&1 | grep -oE "^ +-[a-zA-Z], --[a-z]+" | tr -d " " | sort -u)
  [[ -n $a && $a == "$b" ]]'
ok  '-o writes a FILE'            bash -c "$DUCKEYE -o '$TMP/out.md' -t md '$TMP/doc.md' && [[ -s '$TMP/out.md' ]]"
# The dangerous migration: -o html used to mean "render HTML"; under v1 it would
# silently create a file named 'html'. The guard turns that into a teaching error.
no  '-o refuses a format name'    $DUCKEYE -o html "$TMP/doc.md"
has '-o names -t in the error'    '-t html' \
    bash -c "$DUCKEYE -o html '$TMP/doc.md' 2>&1 >/dev/null"
no  '-o html leaves no stray file' bash -c "$DUCKEYE -o html '$TMP/doc.md' >/dev/null 2>&1; [[ -e html ]]"
has '-t md converts'              '## Alpha'      $DUCKEYE -t md -S Alpha "$TMP/doc.md"
has '-t html converts'            '<h2'           $DUCKEYE -t html -S Alpha "$TMP/doc.md"
has '-T is the toc'               'Alpha'         $DUCKEYE -T "$TMP/doc.md"
has '-d is data mode'             'name_1'        $DUCKEYE -d "$TMP/d.parquet"
# -D must UNDO a prior -d, not merely restate the default. The first version of this
# asserted `-D -T doc.md`, which passes whether or not -D does anything at all.
has '-D undoes an earlier -d'     '▍ Title'   bash -c "$DUCKEYE -d -D '$TMP/doc.md' | head -1"
has '-D undoes -d (content)'      'Alpha'         bash -c "$DUCKEYE -d -D '$TMP/doc.md'"
# Until 2026-11-12 this asserted that `-d doc.md | grep -q Alpha` found NOTHING, which
# held only because -d on a document was a Binder Error. -d now emits the document's
# blocks, and the content column carries the heading text, so `Alpha` IS present and that
# mechanism stopped testing anything. The intent survives unchanged -- -d gives the block
# TABLE, not the prose rendering -- so assert it against a column name the renderer never
# emits. MEASURED: the prose render of doc.md contains no `element_type`.
has '-d alone on md is not prose' 'element_type' $DUCKEYE -d -t csv "$TMP/doc.md"
no_leak '-d on md is not the renderer' 'element_type' $DUCKEYE -t text "$TMP/doc.md"
# -D undoes -d; it does NOT override the data-file auto-route. A .parquet stays data
# even under -D, because there is no document reader for one. The help says so; this
# pins the behaviour the help describes, since an overstated flag is how -D got
# documented as something it never did.
has '-D does not un-data a parquet' 'name_1' $DUCKEYE -D "$TMP/d.parquet"
has '-i reads an input file'      'Alpha'         $DUCKEYE -i "$TMP/doc.md" -T
no  '-i plus positional errors'   $DUCKEYE -i "$TMP/doc.md" "$TMP/doc.md"
# -r stays as a deprecated alias: its old spelling is unambiguous, so failing it
# would cost users for no safety gain.
has '-r still works'              'name_1'        $DUCKEYE -r "$TMP/d.parquet"
has '-r warns on stderr'          'deprecated' \
    bash -c "$DUCKEYE -r '$TMP/d.parquet' 2>&1 >/dev/null"
no_leak '-r warning stays off stdout' 'deprecated' $DUCKEYE -r "$TMP/d.parquet"

echo 'cli'
ok  'help'                       $DUCKEYE -h
ok  'version'                    $DUCKEYE --version
# No version LITERAL in any of these. The pin moves every release, and an assertion that
# has to be edited in lockstep with it is one more step to forget on the day it matters.
# Shape here, relationship to the tag below; between them a wrong pin cannot pass.
#
# Pure bash rather than `sort -V`: this repo supports the macOS sort, which has not always
# had -V. _run invokes "$@" inside a command substitution, so a shell function works as an
# assertion exactly like an external command.
ver_is_semver() { [[ ${1:-} =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; }
ver_ge() {           # ver_ge A B -- true when A >= B, field by field
  local i; local -a A B
  IFS=. read -r -a A <<<"${1:-0}"; IFS=. read -r -a B <<<"${2:-0}"
  for i in 0 1 2; do
    (( ${A[i]:-0} > ${B[i]:-0} )) && return 0
    (( ${A[i]:-0} < ${B[i]:-0} )) && return 1
  done
  return 0
}
pin=$($DUCKEYE --version 2>/dev/null | awk '{print $2}')
ok  'version prints a semver'    ver_is_semver "$pin"
ok  '-V is the short form'       test "$($DUCKEYE -V 2>/dev/null)" = "$($DUCKEYE --version 2>/dev/null)"
# --version is what you run to find out WHAT YOU HAVE when things are broken, so it must
# not need duckdb, an extension or pandoc. Invoked through an ABSOLUTE $BASH rather than
# letting the shebang resolve: with an empty PATH, `#!/usr/bin/env bash` cannot find bash
# and the script never starts, so the obvious spelling of this test fails without ever
# reaching duckeye -- measured, it reported
#   /usr/bin/env: 'bash': No such file or directory
# which looks like a duckeye failure and is not one.
mkdir -p "$TMP/empty"   # a genuinely empty bin dir -- $TMP/nopandoc holds a fake pandoc
ok  'version needs nothing else' env PATH="$TMP/empty" "$BASH" "$SCRIPT" --version
# ... and says nothing on stderr while doing it. Without this, the assertion above passes
# while duckeye complains about a missing basename(1) on every line it cannot run.
ok  'version is silent on stderr' \
    bash -c "[[ -z \$(env PATH='$TMP/empty' '$BASH' '$SCRIPT' --version 2>&1 >/dev/null) ]]"
no_leak 'version is not the help' 'usage:' $DUCKEYE --version
# --emit-sql prints duckeye's SQL core for a host that cannot run bash, such as the planned
# duckdb-wasm app. The point is ONE copy: the host runs this text and keeps none of its own.
# So these assert that the text WORKS in a bare duckdb, with only the extensions each group
# names loaded, and not merely that it contains the right words.
has '--emit-sql names the pure group'   '-- group: pure' $DUCKEYE --emit-sql
has '--emit-sql names what blocks needs' '-- needs: duck_block_utils' $DUCKEYE --emit-sql
$DUCKEYE --emit-sql >"$TMP/core.sql" 2>/dev/null
# env -u: DuckDB 2.0's agent mode would change this bare call's output (see duckeye:20).
has '--emit-sql: duckeye_like runs in a bare duckdb' 'Al%a' \
    env -u AI_AGENT -u CLAUDECODE duckdb -list -noheader \
      -s "LOAD duck_block_utils; $(cat "$TMP/core.sql")" -s "SELECT duckeye_like('Al*a');"
has '--emit-sql: duckeye_number_lines runs in a bare duckdb' $'    10\tdef f():' \
    env -u AI_AGENT -u CLAUDECODE duckdb -list -noheader \
      -s "LOAD duck_block_utils; $(cat "$TMP/core.sql")" \
      -s "SELECT duck_blocks_to_text(duckeye_number_lines(duckeye_code_at('python', 'def f():' || chr(10) || '    pass' || chr(10), 10)));"
has '--emit-sql: duckeye_toc_text runs in a bare duckdb' $'Top\n  Sub' \
    env -u AI_AGENT -u CLAUDECODE duckdb -list -noheader \
      -s "LOAD duck_block_utils; $(cat "$TMP/core.sql")" \
      -s "SELECT toc FROM (SELECT [duck_block_heading('Top', 1), duck_block_heading('Sub', 2)] AS blocks) d, duckeye_toc_text(d.blocks);"
# Reading mode is panduck's doc_reader, so a host gets it from panduck. A second copy of
# the rules here could drift from the one both duckeyes run.
no_leak '--emit-sql has no reader macros' 'duckeye_reader' $DUCKEYE --emit-sql
no_leak '--emit-sql has no reader group' '-- group: reader' $DUCKEYE --emit-sql
# duckeye_doc_nodes is the one projection from blocks to addressable nodes: -Q, duckeyefs and
# later indexes all name a unit by its `key`, so the key rule is the contract these pin. Hand
# built blocks, so no reader decides the ids: one heading has none and takes a title slug.
cat >"$TMP/nodes.sql" <<'EOF'
CREATE TEMP TABLE t AS FROM (VALUES
  ('block', 'heading', 'Installer options', 1, 'text', MAP {'heading_level': '1', 'id': 'installer-options'}, 0),
  ('block', 'code', 'ls', 1, 'text', MAP {'language': 'sh'}, 1),
  ('block', 'code', 'pwd', 1, 'text', MAP {'language': 'sh'}, 2),
  ('block', 'heading', 'What''s new, 2/3?', 1, 'text', MAP {'heading_level': '2'}, 3),
  ('block', 'heading', 'Installer options', 1, 'text', MAP {'heading_level': '2', 'id': 'installer-options'}, 4),
  ('block', 'table', '', 1, 'json', MAP {}, 5)
) v(kind, element_type, content, level, encoding, attributes, element_order);
EOF
nodes_q() { env -u AI_AGENT -u CLAUDECODE duckdb -list -noheader \
    -s "LOAD markdown; LOAD duck_block_utils; $(cat "$TMP/core.sql")" -s "$(cat "$TMP/nodes.sql")" -s "$1;"; }
exact 'duckeye_doc_nodes: section keys (id, title slug, parent in front of a clash)' \
    $'doc/sec/installer-options\ndoc/sec/what-s-new-2-3\ndoc/sec/installer-options.installer-options' \
    nodes_q "SELECT key FROM duckeye_doc_nodes('t', 'x.md') WHERE type = 'heading' ORDER BY node_id"
exact 'duckeye_doc_nodes: code keys name their section, the second with ~2' \
    $'doc/code/installer-options\ndoc/code/installer-options~2' \
    nodes_q "SELECT key FROM duckeye_doc_nodes('t', 'x.md') WHERE type = 'code' ORDER BY node_id"
exact 'duckeye_doc_nodes: the root and table keys' $'doc\ndoc/table/installer-options' \
    nodes_q "SELECT key FROM duckeye_doc_nodes('t', 'x.md') WHERE type IN ('document', 'table') ORDER BY node_id"
exact 'duckeye_doc_nodes: domain and file are filled on every node' 'doc|x.md|7' \
    nodes_q "SELECT domain, file, count(*) FROM duckeye_doc_nodes('t', 'x.md') GROUP BY ALL"
# The same macro over the real markdown reader, which puts an `id` on every heading. A key
# slug is duckeyefs's: the {#id} its rendered markdown shows, else its own slug of the title,
# never the reader's generated id. No suffix may meet a key another node already has.
md_q() { printf '%s\n' "$1" >"$TMP/nodes-md.md"; env -u AI_AGENT -u CLAUDECODE duckdb -list -noheader \
    -s "LOAD markdown; LOAD duck_block_utils; $(cat "$TMP/core.sql")" \
    -s "CREATE TEMP TABLE t AS FROM read_markdown_blocks('$TMP/nodes-md.md');" -s "$2;"; }
md_keys() { md_q "$1" "SELECT key FROM duckeye_doc_nodes('t', 'x.md') WHERE type = '$2' ORDER BY node_id"; }
md_dups() { md_q "$1" "SELECT count(*) || ' nodes, ' || (count(*) - count(DISTINCT key)) || ' duplicate' FROM duckeye_doc_nodes('t', 'x.md')"; }
tbl=$'| a |\n|---|\n| 1 |\n'
f1=$'# Usage\n\n'"$tbl"$'\n'"$tbl"$'\n# Usage 2\n\n'"$tbl"
exact 'duckeye_doc_nodes: a table suffix steps over a heading slug' \
    $'doc/table/usage\ndoc/table/usage-3\ndoc/table/usage-2' md_keys "$f1" table
exact 'duckeye_doc_nodes: table keys stay unique' '6 nodes, 0 duplicate' md_dups "$f1"
f2=$'# Setup {#setup~2}\n\n# Setup\n\n# Setup\n'
exact 'duckeye_doc_nodes: a ~N suffix steps over an explicit id' \
    $'doc/sec/setup~2\ndoc/sec/setup\ndoc/sec/setup~3' md_keys "$f2" heading
fence=$'```sh\nls\n```\n'
f2b=$'# Setup\n\n'"$fence"$'\n'"$fence"$'\n# Setup\n\n'"$fence"
exact 'duckeye_doc_nodes: a code suffix steps over a suffixed section' \
    $'doc/code/setup\ndoc/code/setup~3\ndoc/code/setup~2' md_keys "$f2b" code
exact "duckeye_doc_nodes: titles slug as duckeyefs slugs them, not as the reader's ids" \
    $'doc/sec/what-s-new-2-3\ndoc/sec/installer-options-v1-2\ndoc/sec/हिन-दी-परिचय\ndoc/sec/code-and-link-x' \
    md_keys $'# What\'s New, 2/3?\n\n## Installer_options v1.2\n\n## हिन्दी परिचय\n\n## `code` and [link](x)\n' heading
exact 'duckeye_doc_nodes: an explicit {#id} wins when duckeyefs can see it' \
    $'doc/sec/My_Id\ndoc/sec/what-s-new\ndoc/sec/a%2Fb' \
    md_keys $'# First {#My_Id}\n\n# What\'s New {#whats-new}\n\n# Third {#a/b}\n' heading
exact 'duckeye_doc_nodes: a repeated parent gives its suffixed key to the child' \
    $'doc/sec/setup\ndoc/sec/setup.usage\ndoc/sec/setup~2\ndoc/sec/setup~2.usage' \
    md_keys $'# Setup\n\n## Usage\n\n# Setup\n\n## Usage\n' heading
# Like --version, it prints text the script already holds, so it must not need duckdb.
# `has`, not `ok`: rc 0 with empty or broken output would pass `ok`. The last group's name
# shows the output is whole. And the stderr check, for the reason the --version pair above
# gives: a missing tool can complain and still exit 0.
has '--emit-sql needs nothing else' '-- group: notes' env PATH="$TMP/empty" "$BASH" "$SCRIPT" --emit-sql
ok  '--emit-sql is silent on stderr' \
    bash -c "[[ -z \$(env PATH='$TMP/empty' '$BASH' '$SCRIPT' --emit-sql 2>&1 >/dev/null) ]]"
# The pin must never be OLDER than the latest tag. --version is duckeye's ONLY version
# surface -- no VERSION file, no changelog -- so a stale pin is invisible until someone
# reports the wrong number.
#
# Deliberately >=, not ==. The bump commit necessarily lands BEFORE the tag that matches
# it, so `==` would make every release's own bump red until the tag was pushed -- a red
# window built into the release process, which is worse than the drift it was guarding.
# A pin ahead of the tag is a normal pre-release state; a pin behind one means a release
# shipped reporting the previous version, which is the only real error here.
#
# Compared against the most recent tag REACHABLE from HEAD, so ordinary commits after a
# release still pass. CI checks out with fetch-depth: 0 so this RUNS there instead of
# skipping, because a guard that always skips is the same as no guard.
# Only release tags (vN...) count: the repo also carries tags like duckeyefs-v0.1.0-beta.1
# for other parts, and comparing the pin with one of those is meaningless.
if t=$(git describe --tags --abbrev=0 --match 'v[0-9]*' 2>/dev/null) && [[ -n $t ]]; then
  ok 'version is not older than the latest tag' ver_ge "$pin" "${t#v}"
else
  skipping 'version is not older than the latest tag' 'no git tags reachable here'
fi
# --init and --update both end in `install.sh --user-bin`, which writes to
# $HOME/.local/bin/duckeye and $HOME/.claude/... . On a dev machine
# ~/.local/bin/duckeye is typically a SYMLINK to the repo checkout, so that
# write lands ON THE WORKING TREE: running the suite silently reverted
# uncommitted duckeye changes, and every test after this point measured main.
# Copying to $TMP is NOT enough -- the vector is the install symlink, not $0 or
# $PWD -- so give both a scratch HOME. That also stops the suite rewriting the
# user's real ~/.claude skill files on every run.
mkdir -p "$TMP/home"
ok  'init'                       env HOME="$TMP/home" $DUCKEYE --init
if [[ $_out =~ dmb[[:space:]]+community[[:space:]]+installed ]]; then pass=$((pass+1)); echo '  ok   init installs dmb'
elif lacks dmb; then skipping 'init installs dmb' "dmb: LOAD fails on $ddb_ver"
else fail=$((fail+1)); echo '  FAIL init installs dmb'; fi
cp "$(canonical_path "$DUCKEYE")" "$TMP/upd" && chmod +x "$TMP/upd"
# Outside a git checkout --update downloads duckeye and install.sh from the published
# main and runs THAT --init. A stub curl serves this checkout instead, so the case
# measures the code under test, not the last release.
mkdir -p "$TMP/curlstub"
cat >"$TMP/curlstub/curl" <<'STUB'
#!/usr/bin/env bash
# called as: curl -fsSL URL -o FILE
cp "$STUB_SRC/${2##*/}" "$4"
STUB
chmod +x "$TMP/curlstub/curl"
ok  'update'                     env HOME="$TMP/home" PATH="$TMP/curlstub:$PATH" STUB_SRC="$PWD" "$TMP/upd" --update
no  'mode exclusivity'           $DUCKEYE -r -t "$TMP/d.parquet"
no  'limit validates'            $DUCKEYE -n abc "$TMP/d.parquet"
# This was `-z "$TMP/doc.md"` and was named for a refusal it never measured: -z is a
# defined flag, and it failed only because no reader claimed .md. Now that -z reads a
# document, the name needs a genuinely undefined flag, or the suite would have no
# unknown-option coverage at all.
no  'unknown option'             $DUCKEYE --nosuchflag "$TMP/doc.md"
no  'unsupported extension'      $DUCKEYE "$TMP/nope.xyz"
no  'unreadable file'            $DUCKEYE /nope/nope.md
no  'no arguments'               $DUCKEYE
ok  'toc pipes into section'     bash -c "$DUCKEYE -T '$TMP/doc.md' | while read -r l; do
       t=\${l#\"\${l%%[![:space:]]*}\"}; $DUCKEYE -S \"\$t\" '$TMP/doc.md' >/dev/null || exit 1; done"
ok  'parquet defaults to raw'    $DUCKEYE "$TMP/d.parquet"
ok  'csv defaults to raw'        $DUCKEYE "$TMP/d.csv"
ok  'json defaults to raw'       $DUCKEYE "$TMP/data.json"
has 'json data table output'     'item_1' $DUCKEYE "$TMP/data.json"
ln -sf "$(canonical_path "$DUCKEYE")" "$TMP/de"
ln -sf "$(canonical_path "$DUCKEYE")" "$TMP/dep"
ln -sf "$(canonical_path "$DUCKEYE")" "$TMP/der"
ok  'de alias works'             "$TMP/de" -T "$TMP/doc.md"
ok  'dep alias works'            "$TMP/dep" -T "$TMP/doc.md"
ok  'der alias works'            "$TMP/der" "$TMP/test_code.py"
has 'der raw output'             'function_definition' "$TMP/der" "$TMP/test_code.py"
# `duckeye --update` must install extensions from the list in the version it just
# INSTALLED, not the one it was running. It used to call init first, so a release that
# needed a new extension installed none of it -- how v0.19.0 came to need panduck while
# `--update` never installed it, leaving the release notes to ask for a manual --init.
# The fake origin's newer duckeye prints a marker from init(); the marker can only reach
# the output if init ran from the pulled script. HOME is thrown away because install.sh
# symlinks into ~/.local/bin and looks for agent config dirs.
up=$TMP/up; mkdir -p "$up/home"
git init -q --bare "$up/origin.git"
git clone -q "$up/origin.git" "$up/seed" 2>/dev/null
cp "$SCRIPT" "$up/seed/duckeye"; cp install.sh "$up/seed/install.sh"
[[ -f skills/duckeye/SKILL.md ]] && { mkdir -p "$up/seed/skills/duckeye"
  cp skills/duckeye/SKILL.md "$up/seed/skills/duckeye/SKILL.md"
  cp skills/duckeye/reference.md "$up/seed/skills/duckeye/reference.md"; }
git -C "$up/seed" -c user.email=t@example.com -c user.name=t add -A >/dev/null 2>&1
git -C "$up/seed" -c user.email=t@example.com -c user.name=t commit -qm seed >/dev/null 2>&1
git -C "$up/seed" push -q origin HEAD:refs/heads/main >/dev/null 2>&1
git clone -q -b main "$up/origin.git" "$up/local" 2>/dev/null
# the NEWER version, which only the pulled script can be
sed -i 's/^init() {/init() {\n  printf "NEW-INIT-MARKER\\n"/' "$up/seed/duckeye"
git -C "$up/seed" -c user.email=t@example.com -c user.name=t commit -qam newer >/dev/null 2>&1
git -C "$up/seed" push -q origin HEAD:refs/heads/main >/dev/null 2>&1
# json for both lists so init makes two quick INSTALL calls instead of fetching the
# real set; the assertion is the marker, not init's exit code.
has 'update inits from the NEW script' 'NEW-INIT-MARKER' \
    env HOME="$up/home" DUCKEYE_OFFICIAL=json DUCKEYE_COMMUNITY=json "$up/local/duckeye" --update
ok  'git uri toc'                $DUCKEYE -T 'git://README.md@HEAD'
has 'git uri section'            'Install' $DUCKEYE -S Install 'git://README.md@HEAD'
ok  'git uri code ast toc'       $DUCKEYE -T 'git://test.sh@HEAD'

# ---- -x, -E and -c: a document's tables as data (Teague, 2026-11-22)
# A markdown or HTML table has to come out as ROWS with its header as column names, so
# -w, -c, -l and -t csv work on it as on a csv. The parsing is panduck's
# (panduck_table_read); these pin duckeye's wiring of it.
cat >"$TMP/tbl.md" <<'EOF'
# Results

| Name  | n |
|-------|---|
| alpha | 1 |
| beta  | 2 |

## Runs

| test   | status |
|--------|--------|
| t_one  | PASS   |
| t_two  | FAIL   |

```csv
x,y
10,20
```
EOF
cat >"$TMP/one-table.md" <<'EOF'
| Name  | Model ID |
|-------|----------|
| alpha | org/a    |
EOF
printf '<h1>H</h1><table><tr><th>a</th></tr><tr><td>first</td></tr></table><table id="my-info"><tr><th>k</th><th>v</th></tr><tr><td>key</td><td>val</td></tr></table>\n' >"$TMP/tbl.html"
printf 'a,b\n1,2\n' >"$TMP/cols.csv"

has     '-x reads a lone table as rows'            '"Model ID":"org/a"' $DUCKEYE -x -t jsonl "$TMP/one-table.md"
has     '-E table:2 picks the second table'        't_one'   $DUCKEYE -E table:2 -t csv "$TMP/tbl.md"
no_leak '-E table:2 leaves the first table out'    'alpha'   $DUCKEYE -E table:2 -t csv "$TMP/tbl.md"
# The headline command: a filter on a table's own column, written after FILE.
has     '-E with -w filters on a table column'     't_one,PASS' $DUCKEYE -E table:2 "$TMP/tbl.md" -w "status='PASS'" -t csv
no_leak '-E with -w drops the other rows'          't_two'      $DUCKEYE -E table:2 "$TMP/tbl.md" -w "status='PASS'" -t csv
# Types are sniffed: a number column must come out as a number, not a string.
has     '-E table cells are typed'                 '"n":2'   $DUCKEYE -E table:1 -t jsonl "$TMP/tbl.md"
has     '-E KIND#ID picks a table by its id'       'key,val' $DUCKEYE -E 'table#my-info' -t csv "$TMP/tbl.html"
no_leak '-E KIND#ID leaves other tables out'       'first'   $DUCKEYE -E 'table#my-info' -t csv "$TMP/tbl.html"
has     '-E code:1 reads a csv fence as rows'      '10,20'   $DUCKEYE -E code:1 -t csv "$TMP/tbl.md"
has     '-E reads a table from stdin with -f md'   'alpha,1' bash -c "$DUCKEYE -E table:1 -f md -t csv - <'$TMP/tbl.md'"
has     '-z summarizes an extracted table'         '"column_name":"status"' $DUCKEYE -z -E table:2 "$TMP/tbl.md"
dies_with '-x refuses two tables at once'          'a table reads as rows only on its own' $DUCKEYE -Q table -x "$TMP/tbl.md"
dies_with '-E past the last table says so'         'nothing matched table:9' $DUCKEYE -E table:9 "$TMP/tbl.md"
dies_with '-E on a data file is refused'           'select blocks of a document' $DUCKEYE -E table:1 "$TMP/cols.csv"
dies_with '-E and -Q together are refused'         'give either -E or -Q' $DUCKEYE -E table:1 -Q table "$TMP/tbl.md"
dies_with '-E rejects a malformed spec'            '-E needs KIND:N' $DUCKEYE -E 'table 1' "$TMP/tbl.md"
# -Q under -d used to be SILENTLY IGNORED on a document: every block came back.
has     '-d -Q narrows document blocks'            '"element_type":"table"'   $DUCKEYE -d -Q table "$TMP/tbl.md"
no_leak '-d -Q drops unmatched blocks'             '"element_type":"heading"' $DUCKEYE -d -Q table "$TMP/tbl.md"

# -c projects named columns, quoted for the user, AFTER -w -- so a filter can test a
# column the output leaves out.
has     '-c keeps the named column'                'org/a'   $DUCKEYE -x -c 'Model ID' -t csv "$TMP/one-table.md"
no_leak '-c drops the other columns'               'alpha'   $DUCKEYE -x -c 'Model ID' -t csv "$TMP/one-table.md"
has     '-c filters on a column it drops'          't_two'   $DUCKEYE -E table:2 -c test -w "status='FAIL'" -t csv "$TMP/tbl.md"
has     '-c works on a data file'                  '{"b":2}' $DUCKEYE -c b "$TMP/cols.csv"
dies_with '-c names an unknown column loudly'      'Nope'    $DUCKEYE -c Nope "$TMP/cols.csv"
# -w implied -d INSIDE the option loop, so `-w X -z` refused as two modes while
# `-z -w X` worked. Like -c, its place relative to -z must not matter.
has     '-w before -z is one mode'                 '"column_name":"b"' $DUCKEYE -w 'a = 1' -z "$TMP/cols.csv"
has     '-w after -z is one mode'                  '"column_name":"b"' $DUCKEYE -z -w 'a = 1' "$TMP/cols.csv"
dies_with '-w with -T is refused, not ignored'     'do not combine with -T, -S or -s' $DUCKEYE -T -w x "$TMP/tbl.md"
# -c implies data mode after parsing, so its place relative to -z does not matter.
# Exit status alone would pass if -z dropped -c, so assert -c's effect: a is gone.
has     '-c before -z is one mode'                 '"column_name":"b"' $DUCKEYE -c b -z "$TMP/cols.csv"
no_leak '-c before -z still projects'              '"column_name":"a"' $DUCKEYE -c b -z "$TMP/cols.csv"
has     '-z before -c is one mode'                 '"column_name":"b"' $DUCKEYE -z -c b "$TMP/cols.csv"
no_leak '-z before -c still projects'              '"column_name":"a"' $DUCKEYE -z -c b "$TMP/cols.csv"

# The data flags read rows; -T, -S and -s render a document. Combined, the data flag used
# to be accepted and silently dropped -- refuse it instead, naming both.
dies_with '-E with -S is refused, not ignored'     'do not combine with -T, -S or -s' $DUCKEYE -S Results -E table:1 "$TMP/tbl.md"
dies_with '-c with -T is refused, not ignored'     'do not combine with -T, -S or -s' $DUCKEYE -T -c x "$TMP/tbl.md"
dies_with '-x with -s is refused, not ignored'     'do not combine with -T, -S or -s' $DUCKEYE -s alpha -x "$TMP/tbl.md"
# KIND:N counts BLOCKS: an inline `code` span before a fence must not be code:1.
printf '# A\n\nsome `span` inline.\n\n```csv\nx,y\n10,20\n```\n' >"$TMP/inline-code.md"
has     '-E code:1 skips inline code spans'        '10,20'   $DUCKEYE -E code:1 -t csv "$TMP/inline-code.md"
# Every document reader, not only md and html: a pandoc AST .json and an .rst are
# documents, though data mode alone reads .json as JSON data.
$DUCKEYE -t pandoc "$TMP/tbl.md" >"$TMP/tbl.pandoc.json" 2>/dev/null
has     '-E reads a table from pandoc AST JSON'    't_one,PASS' $DUCKEYE -E table:2 -t csv "$TMP/tbl.pandoc.json"
printf 'T\n=\n\n=====  =====\nk      v\n=====  =====\nrk     rv\n=====  =====\n' >"$TMP/tbl.rst"
has     '-E reads a table from .rst'               'rk,rv'   $DUCKEYE -E table:1 -t csv "$TMP/tbl.rst"

# From the review of #38.
# -x on a whole document reads the document's ONLY table, as the skill says -- a heading
# beside it must not make that "2 blocks matched". Zero or several tables fail loud.
printf '# T\n\n| a | b |\n|---|---|\n| 1 | 2 |\n' >"$TMP/head-table.md"
has     '-x reads the one table beside a heading'  '1,2'     $DUCKEYE -x -t csv "$TMP/head-table.md"
dies_with '-x on two tables names the count'       'has 2 tables' $DUCKEYE -x "$TMP/tbl.md"
dies_with '-x on no tables says so'                'has no table' $DUCKEYE -x "$TMP/doc.md"

# C2: a document's tables come from panduck's doc_table (decision E). -E table:N counts
# REAL tables only, so a fenced csv block before the first table must not shift N.
printf '# Doc\n\n```csv\nx,y\n10,20\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n| c |\n|---|\n| 3 |\n' >"$TMP/emb-first.md"
has     '-x -E table:1 is the first real table'     '"a":1,"b":2' $DUCKEYE -x -E table:1 -t jsonl "$TMP/emb-first.md"
no_leak '-x -E table:1 is not the csv block'        '"x":10'      $DUCKEYE -x -E table:1 -t jsonl "$TMP/emb-first.md"
has     '-x -E table:2 is the second real table'    '"c":3'       $DUCKEYE -x -E table:2 -t jsonl "$TMP/emb-first.md"
dies_with '-E past the real tables says so'         'nothing matched table:3' $DUCKEYE -x -E table:3 "$TMP/emb-first.md"
# Two real tables: the count names the real tables, as it did before C2.
dies_with '-x on two tables beside csv names the real count' 'has 2 tables; pick one with -E table:N' $DUCKEYE -x "$TMP/emb-first.md"
# A document whose only data is one fenced csv block reads as that block's rows.
# Before C2 this failed: "has no table".
printf '# Data\n\n```csv\nx,y\n10,20\n```\n' >"$TMP/lone-csv.md"
has     '-x reads a lone embedded csv block'        '"x":10,"y":20' $DUCKEYE -x -t jsonl "$TMP/lone-csv.md"
# One real table beside a csv example: -x still reads the table, as before C2.
printf '| a | b |\n|---|---|\n| 1 | 2 |\n\n```csv\nx,y\n10,20\n```\n' >"$TMP/table-and-csv.md"
has     '-x reads the one real table beside a csv block' '"a":1,"b":2' $DUCKEYE -x -t jsonl "$TMP/table-and-csv.md"
# The rows come from doc_table, in one query: no SET VARIABLE copy of the table.
has     '-x -E table:N reads through doc_table'     "doc_table("  sent -x -E table:2 "$TMP/emb-first.md"
no_leak '-x -E table:N has no variable copy'        '__duckeye_x' sent -x -E table:2 "$TMP/emb-first.md"
# A panduck without doc_table's embedded argument (v0.14.0 and older) gives one line,
# not a Binder Error. The shim hides the argument by renaming it in the SQL it is given.
mkdir -p "$TMP/noembedded"
cat >"$TMP/noembedded/duckdb" <<SHIM
#!/usr/bin/env bash
args=(); for a in "\$@"; do args+=("\${a//embedded/embedded_hidden}"); done
exec '$(command -v duckdb)' "\${args[@]}"
SHIM
chmod +x "$TMP/noembedded/duckdb"
says_only '-x on an old panduck says so, exit 2' 2 \
    'duckeye: -x needs panduck 0.15.0 or later (doc_table embedded); run `duckeye --update`' \
    env PATH="$TMP/noembedded:$PATH" $DUCKEYE -x -E table:1 "$TMP/emb-first.md"
# -x reads blocks; on csv, parquet or code it did nothing and exited 0.
dies_with '-x on a data file is refused'           'select blocks of a document' $DUCKEYE -x -c a "$TMP/cols.csv"
# -Q under -d on csv/parquet/json selected nothing and returned every row, rc 0.
dies_with '-d -Q on a data file is refused'        '-Q selects document blocks or code' $DUCKEYE -d -Q x "$TMP/cols.csv"
# -D asks for the document view; -w/-x/-c ask for rows. Before #38 a later -D won; after
# it the data flags silently won. Refuse instead.
dies_with '-D with -w is refused'                  '-D reads FILE as a document' $DUCKEYE -w true -D "$TMP/doc.md"
dies_with '-D with -c is refused'                  '-D reads FILE as a document' $DUCKEYE -D -c a "$TMP/doc.md"
ok      '-d -D still undoes -d'                    $DUCKEYE -d -D "$TMP/doc.md"
# KIND:N is decimal: bash read 08 as bad octal and blamed "N counts from 1".
dies_with '-E N with a leading zero is decimal'    'nothing matched code:09' $DUCKEYE -E code:09 "$TMP/tbl.md"
# stdin under -E/-x needs a DOCUMENT reader, so the hint must name md and html.
dies_with '-E on stdin names a document -f'        '-f md or -f html' bash -c "$DUCKEYE -E table:1 - <'$TMP/tbl.md'"
dies_with '-E on stdin names stdin, not a spool'   'in standard input' bash -c "$DUCKEYE -E table:9 -f md - <'$TMP/tbl.md'"

# -f table reads one table block's content JSON on its own.
printf '{"headers":["a","b"],"rows":[["1","x"],["2","y"]]}' >"$TMP/one.tbl.json"
has     '-f table reads table-block JSON'          '2,y'     $DUCKEYE -d -f table -t csv "$TMP/one.tbl.json"

# -F under -d was SILENTLY IGNORED: it compiled its selector only on the document path,
# so `-d -F` gave every block of a document, every node of a source file, and every row
# of a csv, all rc 0. It selects as -Q does under -d. A `has` alone would pass on the
# unfiltered output, so each case also checks that an unmatched row is gone.
has     '-d -F selects document blocks'            'kumquat' env DUCKEYE_MOCK_ASTCSS='p' $DUCKEYE -d "$TMP/doc.md" -F 'paragraphs'
no_leak '-d -F drops unmatched blocks'             'code_block_token' env DUCKEYE_MOCK_ASTCSS='p' $DUCKEYE -d -F 'paragraphs' "$TMP/doc.md"
gated sitting_duck has     '-d -F selects code nodes'      'execute' env DUCKEYE_MOCK_ASTCSS='.func#execute' $DUCKEYE -d -F 'the execute method' "$TMP/test_code.py"
gated sitting_duck no_leak '-d -F drops unmatched nodes'   'cancel'  env DUCKEYE_MOCK_ASTCSS='.func#execute' $DUCKEYE -d -F 'the execute method' "$TMP/test_code.py"
dies_with '-d -F on a data file is refused'        '-F finds document blocks or code' env DUCKEYE_MOCK_ASTCSS='p' $DUCKEYE -d -F x "$TMP/cols.csv"
# -F narrows what -x reads: two tables matched is refused by count, where -x alone
# would say "has 2 tables" without ever applying -F.
dies_with '-F -x applies the selection first'      '2 blocks matched' env DUCKEYE_MOCK_ASTCSS='table' $DUCKEYE -F 'the tables' -x "$TMP/tbl.md"

# --- -f families: ast:X, log[:X], transcript[:X], doc:X, data:X ---------------------
# The design is the panduck multiformat-readers families design, Layer 2 (round-2
# names). Decision b5194cf9: the families leave panduck. log reads duck_hunt's
# read_duck_hunt_log through duckeye's own macro, transcript reads quackie_stack's
# read_session, so no case here depends on panduck_reader_families() and none skips
# for it: the same cases run on panduck main and on the released panduck.
# The -f log cases need duck_hunt. Without it they skip with a reason, as the transcript
# cases do without quackie_stack, rather than fail (#68 review).
dh_on=
duckdb -c 'LOAD duck_hunt;' >/dev/null 2>&1 && dh_on=1
families() { if [[ -n $dh_on ]]; then "$@"; else skipping "$2" "needs duck_hunt (community repository)"; fi; }
# quackie_stack is on the community repository, but --init does not install it; a run that installs it
# reads transcripts (case 9) and cannot check the refusal for its absence (case 7).
qs_on=
duckdb -c 'LOAD quackie_stack;' >/dev/null 2>&1 && qs_on=1
no_quackie() { if [[ -z $qs_on ]]; then "$@"; else skipping "$2" "quackie_stack is installed; this case checks the refusal without it"; fi; }
# exits_with NAME CODE PATTERN ARGS... -- exit status EXACTLY CODE and PATTERN in stderr.
exits_with() { local n=$1 code=$2 pat=$3; shift 3
  _run "$@"
  if (( _rc == code )) && [[ $_err == *"$pat"* ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s, stderr %q)\n' "$n" "$_rc" "${_err:0:200}"; fi; }

printf 'def hello():\n    return 1\n' >"$TMP/script"            # Python, no suffix
printf '<p>kumquat</p>\n' >"$TMP/frag.html"
cat >"$TMP/ci.log" <<'EOF'
============================= test session starts ==============================
platform linux -- Python 3.12.0, pytest-8.0.0
collected 2 items

tests/test_parse.py::test_ok PASSED                                      [ 50%]
tests/test_parse.py::test_kumquat FAILED                                 [100%]

=================================== FAILURES ===================================
_________________________________ test_kumquat _________________________________
    def test_kumquat():
>       assert 1 == 2
E       assert 1 == 2

tests/test_parse.py:5: AssertionError
=========================== short test summary info ============================
FAILED tests/test_parse.py::test_kumquat - assert 1 == 2
========================= 1 failed, 1 passed in 0.01s ==========================
EOF
printf '{"type":"user","message":{"role":"user","content":"hi"},"sessionId":"s1","uuid":"u1","timestamp":"2026-12-04T00:00:00Z"}\n' >"$TMP/session.jsonl"

# 1. -f splits on the first ':' and lower-cases only the family. Red at 1c25885: duckeye
#    lower-cases the whole value and has no families, so the value is an unknown suffix.
refuses64 'unknown family lists the five families'   'ast, log, transcript, doc, data' $DUCKEYE -f bogus:x "$TMP/doc.md"
refuses64 'the sub keeps its case'                  "bogus:KeepCase"                  $DUCKEYE -f BOGUS:KeepCase "$TMP/doc.md"
# 2. ast:X is sitting_duck with language X, even where X is also a document format.
#    Red at 1c25885: 'ast:py' is not a format duckeye knows.
gated sitting_duck has     'ast:py reads a suffixless file as Python'  'def hello'     $DUCKEYE -t md -f ast:py "$TMP/script"
gated sitting_duck has     'AST:py lower-cases the family'             'def hello'     $DUCKEYE -t md -f AST:py "$TMP/script"
gated sitting_duck has     'ast:html is the syntax tree, not the HTML reader' '<p>kumquat</p>' $DUCKEYE -t md -f ast:html "$TMP/frag.html"
gated sitting_duck has     '-d -f ast:py gives read_ast rows'          'function_definition' $DUCKEYE -d -t csv -f ast:py "$TMP/script"
# 3. log[:X] reads duck_hunt's events (duckeye's macro over read_duck_hunt_log): blocks
#    in document mode under a heading per TOOL, then one level-2 heading per file; the
#    event table under -d. Red at bdce4bd: panduck's blocks head the log with the
#    format name and have no file headings.
families has     'log:pytest_text: a heading per tool'       '# pytest {tool_name="pytest"}'$'\n' $DUCKEYE -t md -f log:pytest_text "$TMP/ci.log"
families has     'log:pytest_text: a heading per file'       '## tests/test_parse.py' $DUCKEYE -t md -f log:pytest_text "$TMP/ci.log"
families has     '-f log finds the format from content'      '## tests/test_parse.py' $DUCKEYE -t md -f log "$TMP/ci.log"
families has     'standard input reads with -f log:X'        '## tests/test_parse.py' bash -c "$DUCKEYE -t md -f log:pytest_text - <'$TMP/ci.log'"
families has     '-d -f log:X is the event table'            'severity'     $DUCKEYE -d -t csv -f log:pytest_text "$TMP/ci.log"
families has     '-w filters log events'                     'test_kumquat' $DUCKEYE -t csv -f log:pytest_text -w "status = 'FAIL'" "$TMP/ci.log"
families no_leak '-w drops the other events'                 'test_ok'      $DUCKEYE -t csv -f log:pytest_text -w "status = 'FAIL'" "$TMP/ci.log"
# 3b. duck_hunt accepts aliases that duck_hunt_formats() does not list: gcc and clang read
#     as gcc_text, and make and cmake are known names. The pre-check refused all four
#     ("duck_hunt has no log format 'gcc'"). An unknown name stays exit 64 and names the
#     listed formats that contain it.
printf 'foo.c:3:5: error: x undeclared\nfoo.c:4:1: warning: unused variable y\n' >"$TMP/gcc.log"
alias_same() { local n=$1 a=$2 b=$3 oa ob rc
  oa=$($DUCKEYE -d -t csv -f "log:$a" "$TMP/gcc.log" 2>&1); rc=$?
  ob=$($DUCKEYE -d -t csv -f "log:$b" "$TMP/gcc.log" 2>&1)
  if (( rc == 0 )) && [[ -n $oa && $oa == "$ob" ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s, out %q)\n' "$n" "$rc" "${oa:0:120}"; fi; }
no_refusal() { local n=$1; shift; _run "$@"
  if [[ $_err != *'has no log format'* ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (%q)\n' "$n" "${_err:0:160}"; fi; }
families alias_same '-f log:gcc equals log:gcc_text'    gcc   gcc_text
families alias_same '-f log:clang equals log:gcc_text'  clang gcc_text
families no_refusal '-f log:make is not refused'        $DUCKEYE -d -f log:make "$TMP/gcc.log"
families no_refusal '-f log:cmake is not refused'       $DUCKEYE -d -f log:cmake "$TMP/gcc.log"
families refuses64  'unknown log name still exits 64'   "has no log format 'nosuch'" $DUCKEYE -d -f log:nosuch "$TMP/gcc.log"
families refuses64  'unknown log name lists nearest'    'nearest: gcc_text' $DUCKEYE -d -f log:gcc_t "$TMP/gcc.log"
families refuses64  'no near match lists the valid names' 'valid: ' $DUCKEYE -d -f log:zzzz "$TMP/gcc.log"
families no_leak    'unknown name does not send the user to duck_hunt_formats()' 'duck_hunt_formats' bash -c "$DUCKEYE -d -f log:zzzz '$TMP/gcc.log' 2>&1; true"
# 4. doc:X and data:X: duckeye strips them; data:X sets -d. Red at 1c25885: no prefixes.
has       'doc:md is the markdown reader'            'alpha body' $DUCKEYE -t md -f doc:md "$TMP/doc.md"
has       'data:csv reads rows, as -d -f csv'        '1,2'        $DUCKEYE -t csv -f data:csv "$TMP/cols.csv"
has       'DATA:csv lower-cases the family'          '1,2'        $DUCKEYE -t csv -f DATA:csv "$TMP/cols.csv"
refuses64 '-D with data:X is refused'                'data:'      $DUCKEYE -D -f data:csv "$TMP/cols.csv"
refuses64 'doc: with no format is refused'           'doc:'       $DUCKEYE -f doc: "$TMP/doc.md"
refuses64 'data: with no format is refused'          'data:'      $DUCKEYE -f data: "$TMP/cols.csv"
refuses64 '-z with doc:X is refused'                 'doc:'       $DUCKEYE -z -f doc:md "$TMP/doc.md"
refuses64 'doc:parquet names the data family'        'data:parquet' $DUCKEYE -f doc:parquet "$TMP/cols.csv"
refuses64 'data:docx names the doc family'           'doc:docx'   $DUCKEYE -f data:docx "$TMP/doc.md"
# 5. -Q does not read a transcript yet (logs: case 13). Red at 1c25885: no family to refuse.
refuses64 '-Q with transcript is refused'            '-Q is for ast' $DUCKEYE -Q function -f transcript:claude-code "$TMP/session.jsonl"
# 6 and 7 (a .log with no -f; -f log on a panduck without families) are gone with the
#    probe: -f log no longer asks panduck, and case 11 checks the missing piece.
#    transcript reads quackie_stack directly (decision b5194cf9), so the refusal is
#    duckeye's own, needs no panduck families, and tells the user to INSTALL quackie_stack
#    FROM community.
no_quackie exits_with 'transcript without quackie_stack says what is missing' 2 \
  'needs quackie_stack, which is not installed (INSTALL quackie_stack FROM community)' \
  $DUCKEYE -f transcript:claude-code "$TMP/session.jsonl"

# 8. The log VIEWS. A reader of a build log needs WHICH error and WHERE in every format,
#    markdown included (Teague 2026-12-05, record 22a8cca3: the conversion lost them).
#    Each event is a visible fact line, `**severity** `file:line:col` code — message`,
#    then duck_hunt's log_content as a text code block when it says more than the
#    message. Attributes keep the facts for html and -t blocks. Red at bdce4bd: -t md
#    printed the message alone.
cat >"$TMP/build.log" <<'EOF'
   Compiling demo v0.1.0 (/work/demo)
error[E0425]: cannot find value `x` in this scope
 --> src/main.rs:3:13
  |
3 |     println!("{}", x);
  |                    ^ not found in this scope

warning: unused variable: `y`
 --> src/lib.rs:7:9
  |
7 |     let y = 2;
  |         ^ help: if this is intentional, prefix it with an underscore: `_y`

error: could not compile `demo` (bin "demo") due to 1 previous error
EOF
# The message is inline text now, so -t md escapes its backticks (\`x\`): correct markdown.
_fact='**error** `src/main.rs:3:13` E0425 — cannot find value \`x\` in this scope'
families has     '-t md: the fact line'                      "$_fact" $DUCKEYE -t md -f log:cargo_build "$TMP/build.log"
# A bare .log (no -f) takes the same route as -f log: duckeye's own duck_hunt macro, so its
# fact line shows. Panduck's auto guess (removed in panduck #228) would not print it.
families has     'a bare .log with no -f uses duckeye'"'"'s log route' "$_fact" $DUCKEYE -t md "$TMP/build.log"
families has     '-t md: a warning keeps its severity'       '**warning** `src/lib.rs:7:9` — unused variable' $DUCKEYE -t md -f log:cargo_build "$TMP/build.log"
# Intent: the fact is followed by duck_hunt's own text, fenced with its source line range.
# duck_hunt v1.15.0 (#93) makes cargo_build rows cover the whole diagnostic, to the next
# blank line, so the range is 2-6 (it was 2-3 with v1.14.0 and earlier).
families has     '-t md: the raw line under the fact'        '```text {log_line_start="2" log_line_end="6"}'$'\n''error[E0425]: cannot find value' $DUCKEYE -t md -f log:cargo_build "$TMP/build.log"
families has     '-t md: an event with no file stays under the tool' '# cargo {tool_name="cargo"}'$'\n' $DUCKEYE -t md -f log:cargo_build "$TMP/build.log"
families has     'log view: severity, code and place'        'src/main.rs:3:13' $DUCKEYE -f log:cargo_build "$TMP/build.log"
families has     'log -t text: severity, code and place'     'E0425' $DUCKEYE -t text -f log:cargo_build "$TMP/build.log"
#    The severity is a real bold element and the place a real code element, not `**`
#    typed into text (a text-encoded paragraph shows them literally: the terminal view,
#    -t text, and duckdb_markdown #127). Red at 7f7d3d5 + merge.
families no_leak 'log view: no literal ** in the terminal view' '**error**' $DUCKEYE -f log:cargo_build "$TMP/build.log"
families no_leak 'log -t text: no literal **'                   '**error**' $DUCKEYE -t text -f log:cargo_build "$TMP/build.log"
families no_leak 'log -t text: no literal backticks around the place' '`src/main.rs' $DUCKEYE -t text -f log:cargo_build "$TMP/build.log"
families has     '-t html: the severity is <strong>'            '<strong>error</strong>' $DUCKEYE -t html -f log:cargo_build "$TMP/build.log"
#    The view shows the fact line once: the old marks (error[E0425] src/main.rs:3: ...)
#    would print the facts twice.
families no_leak 'log -t text: the facts are not doubled'    'error[E0425] src/main.rs:3:' $DUCKEYE -t text -f log:cargo_build "$TMP/build.log"
families has     '-t html keeps the facts as attributes'     'ref_file="src/main.rs"' $DUCKEYE -t html -f log:cargo_build "$TMP/build.log"
#    Selection: the facts are text, so -s finds a code, and a file is a section.
families has     '-s finds an error code'                    'cannot find value' $DUCKEYE -s E0425 -f log:cargo_build "$TMP/build.log"
families has     '-S picks the events of one file'           'cannot find value' $DUCKEYE -S src/main.rs -f log:cargo_build "$TMP/build.log"
families no_leak '-S leaves the other files out'             'unused variable' $DUCKEYE -S src/main.rs -f log:cargo_build "$TMP/build.log"
families has     '-T lists the tools and files'              'src/lib.rs' $DUCKEYE -T -f log:cargo_build "$TMP/build.log"
# A bad FMT is a usage error: rc 64 and one line that names it, not DuckDB's Binder Error (#68).
families refuses64 '-f log:BAD is a usage error naming the format' 'bogusfmt' $DUCKEYE -f log:bogusfmt "$TMP/build.log"
families ok '-f log:BAD gives one stderr line' bash -c \
  "$DUCKEYE -f log:bogusfmt '$TMP/build.log' 2>'$TMP/badfmt.err'; [[ \$(wc -l <'$TMP/badfmt.err') == 1 ]]"
families ok '-f log:regexp:... still reaches duck_hunt' bash -c \
  "$DUCKEYE -f 'log:regexp:^(error)' '$TMP/build.log' >/dev/null 2>&1; [[ \$? != 64 ]]"
# 13. -Q reads a log (domains P2). The node types are tool, file and event; an event has
#     level (its severity) and source (its category, else its tool).
cat >"$TMP/q.log" <<'LOG'
src/main.c:10:5: error: use of undeclared identifier 'quince'
src/util.c:22:1: warning: unused variable 'medlar' [-Wunused-variable]
make: *** [all] Error 1
LOG
families has     '-Q event[level=error] returns the error event'   'quince' $DUCKEYE -t md -f log -Q 'event[level=error]' "$TMP/q.log"
families no_leak '-Q event[level=error] drops the warning'        'medlar' $DUCKEYE -t md -f log -Q 'event[level=error]' "$TMP/q.log"
families has     '-Q on a bare .log reads the log nodes'          'quince' $DUCKEYE -t md -Q 'event[level=error]' "$TMP/q.log"
families has     '-Q event[source=...] selects by category'       'medlar' $DUCKEYE -t md -f log -Q 'event[source=compilation]' "$TMP/q.log"
families has     '-Q with a tool selector over events'            'kumquat' $DUCKEYE -t md -f log -Q 'tool#pytest event[level=error]' "$TMP/ci.log"
families no_leak '-Q with a tool selector drops the passed test'  'test_ok' $DUCKEYE -t md -f log -Q 'tool#pytest event[level=error]' "$TMP/ci.log"
families has     '-Q file selects a file node'                    '## src/util.c' $DUCKEYE -t md -f log -Q 'file[ref_file=src/util.c]' "$TMP/q.log"
families no_leak '-Q file drops the other file'                   'quince' $DUCKEYE -t md -f log -Q 'file[ref_file=src/util.c]' "$TMP/q.log"
families has     '-Q composes with -S on a log'                   'quince' $DUCKEYE -t md -f log -S src/main.c -Q event "$TMP/q.log"
families exits_with '-Q with no match on a log exits 1' 1 'event[level=fatal]' $DUCKEYE -f log -Q 'event[level=fatal]' "$TMP/q.log"
families exits_with '-Q with -d on a log is refused'  64 'read as data' $DUCKEYE -d -f log -Q event "$TMP/q.log"
refuses64 '-F with log is refused'                   '-F does not read events' $DUCKEYE -F errors -f log "$TMP/q.log"
families exits_with '-F on a bare .log is refused'    64 '-F does not read events' $DUCKEYE -F errors "$TMP/q.log"
# The key of each log node, from hand-built log blocks: no duck_hunt, no reader.
cat >"$TMP/lognodes.sql" <<'SQL'
CREATE TEMP TABLE l AS FROM (VALUES
  ('block', 'heading', 'make', 1, 'text', MAP {'heading_level': '1', 'tool_name': 'make'}, 0),
  ('block', 'paragraph', NULL, 1, 'text', MAP {'severity': 'error', 'category': 'build'}, 1),
  ('inline', 'bold', 'error', 2, 'text', MAP {}, 2),
  ('block', 'heading', 'src/a.c', 2, 'text', MAP {'heading_level': '2', 'ref_file': 'src/a.c'}, 3),
  ('block', 'paragraph', NULL, 1, 'text', MAP {'ref_file': 'src/a.c'}, 4),
  ('block', 'code', 'a.c:1: x', 1, 'text', MAP {'language': 'text'}, 5)
) v(kind, element_type, content, level, encoding, attributes, element_order);
CREATE TEMP TABLE n AS FROM duckeye_log_node_blocks('l');
SQL
logq() { env -u AI_AGENT -u CLAUDECODE duckdb -list -noheader \
    -s "LOAD markdown; LOAD duck_block_utils; $(cat "$TMP/core.sql")" -s "$(cat "$TMP/lognodes.sql")" -s "$1;"; }
exact 'log node keys: tool, file, event number and the parts of an event' \
  $'log\nlog/tool/make\nlog/event/1\nlog/inline/bold/1\nlog/file/src%2Fa.c\nlog/event/2\nlog/code/2' \
  logq "SELECT key FROM duckeye_doc_nodes('n', 'x.log', dom := 'log') ORDER BY node_id"
exact 'log events sit under their tool or file, with level and source' \
  $'2|error|build\n3|info|make' \
  logq "SELECT level, attributes['level'], attributes['source'] FROM n WHERE element_type = 'event' ORDER BY element_order"
# 9. A transcript turn says WHO speaks, and a tool call reads as a tool call, not as one
#    more heading among the agent's own. Needs quackie_stack, which --init does not
#    install (case 7), so these skip, by name, without it. Red at
#    8bd4bf4 with quackie_stack installed.
cat >"$TMP/tool.jsonl" <<'EOF'
{"type":"user","message":{"role":"user","content":"list the files"},"sessionId":"s1","uuid":"u1","timestamp":"2026-12-04T00:00:00Z"}
{"type":"assistant","message":{"role":"assistant","model":"m","content":[{"type":"text","text":"Looking now."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]},"sessionId":"s1","uuid":"u2","parentUuid":"u1","timestamp":"2026-12-04T00:00:01Z"}
{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"kumquat.txt"}]},"sessionId":"s1","uuid":"u3","parentUuid":"u2","timestamp":"2026-12-04T00:00:02Z"}
{"type":"assistant","message":{"role":"assistant","model":"m","content":[{"type":"text","text":"One file."}]},"sessionId":"s1","uuid":"u4","parentUuid":"u3","timestamp":"2026-12-04T00:00:03Z"}
EOF
# transcript reads quackie_stack directly, not through panduck (case 7), so only
# quackie_stack gates these.
transcripts() { if [[ -n $qs_on ]]; then "$@"; else skipping "$2" "needs quackie_stack (INSTALL quackie_stack FROM community)"; fi; }
transcripts has 'transcript: the user turn is labelled'  '[user]'$'\n\n''list the files' $DUCKEYE -t text -f transcript:claude-code "$TMP/tool.jsonl"
transcripts has 'transcript: the agent turn is labelled' '[agent]'$'\n\n''Looking now.'  $DUCKEYE -t text -f transcript:claude-code "$TMP/tool.jsonl"
transcripts has 'transcript: a tool call is set apart'   'tool: Bash'                    $DUCKEYE -f transcript:claude-code "$TMP/tool.jsonl"
# A tool result names its tool (quackie_stack f8a2607 sets attributes['tool']; #65 F6). Red at 607f2a0.
transcripts has 'transcript: a tool result names its tool' '[tool result · Bash]'$'\n\n''kumquat.txt' $DUCKEYE -t text -f transcript:claude-code "$TMP/tool.jsonl"
# 12. A file with no session in it is an error the user must see, not exit 0 and one
#     blank line: an empty file, and a file of only non-JSON lines. Exit 1 and one stderr
#     line that names the file, as for a file duckeye cannot read. quackie_stack b16472a
#     reads both as zero rows; f8a2607 raises on the non-JSON one. Red at bdce4bd.
: >"$TMP/empty.jsonl"
printf 'not json at all\nnor this\n' >"$TMP/notjson.jsonl"
transcripts exits_with 'transcript: an empty file is an error'    1 "$TMP/empty.jsonl: no session events" \
  $DUCKEYE -f transcript:claude-code "$TMP/empty.jsonl"
transcripts exits_with 'transcript: a non-JSON file is an error'  1 "$TMP/notjson.jsonl: no session events" \
  $DUCKEYE -f transcript:claude-code "$TMP/notjson.jsonl"
transcripts exits_with 'transcript: -t text on an empty file too' 1 "$TMP/empty.jsonl: no session events" \
  $DUCKEYE -t text -f transcript:claude-code "$TMP/empty.jsonl"
transcripts ok 'transcript: an empty file gives no stdout and one stderr line' bash -c \
  "out=\$($DUCKEYE -f transcript:claude-code '$TMP/empty.jsonl' 2>'$TMP/empty.err'); [[ -z \$out && \$(wc -l <'$TMP/empty.err') == 1 ]]"
# A bad runtime label is a usage error (rc 64, one line), not "no session events" (#65 N1).
transcripts refuses64 'transcript: a bad runtime label is a usage error' 'runtime' $DUCKEYE -f transcript:bogus "$TMP/tool.jsonl"
transcripts ok 'transcript: a bad runtime label gives one stderr line, naming the label' bash -c \
  "$DUCKEYE -f transcript:bogus '$TMP/tool.jsonl' 2>'$TMP/rt.err'; [[ \$(wc -l <'$TMP/rt.err') == 1 && \$(cat '$TMP/rt.err') == *bogus* && \$(cat '$TMP/rt.err') != *'no session events'* ]]"
# 11. No duck_hunt installed: exit 2 and one line that names duck_hunt and the fix, not
#     DuckDB's raw "Extension ... not found" (exit 1, #61 F1). A HOME with no extensions
#     is that machine. Red at bdce4bd: the line named panduck.
mkdir -p "$TMP/home-bare"
exits_with '-f log with no duck_hunt installed' 2 'needs duck_hunt' env HOME="$TMP/home-bare" $DUCKEYE -f log "$TMP/ci.log"

echo '-t unparse (sitting_duck ast_unparse_from)'
# -t unparse prints a code file rebuilt from its syntax tree by sitting_duck, with the
# language's default preset. It is for code a person cannot read as written: minified, or
# formatted badly. The output is NOT the file's bytes, so these tests assert structure (the
# indent step, spaces around operators), never a snapshot of sitting_duck's formatter.
# PROBED, as duckeye probes it: the function, not the version string.
printf 'def f(a,b):\n  if a:\n    return a+b\n  return [1,2,3]\nz=3\n' > "$TMP/min.py"
printf 'package main\nfunc add(a int,b int) int {return a+b}\n' > "$TMP/min.go"
printf 'SELECT 1;\n' > "$TMP/q.sql"
if [[ " $unavailable " == *" sitting_duck "* ]] ||
   ! duckdb -c "LOAD sitting_duck; SELECT source FROM ast_unparse_code('x=1', 'python');" >/dev/null 2>&1; then
  for _n in 'unparse: python' 'unparse: go' 'unparse: -Q' 'unparse: stdin' 'unparse: duckdb'; do
    skipping "$_n" "sitting_duck has no ast_unparse_from (needs v1.15 or later)"
  done
else
  has 'unparse: python spaces an operator'           'return a + b'    $DUCKEYE -t unparse "$TMP/min.py"
  has 'unparse: python indents 4 spaces per level'   $'\n        return a + b' $DUCKEYE -t unparse "$TMP/min.py"
  # The next four also need real output: absence alone passes on empty output (#64 review).
  ok 'unparse: python keeps no 2-space indent' bash -c \
    "out=\$($DUCKEYE -t unparse '$TMP/min.py'); [[ \$out == *'return a + b'* && \$out != *\$'\n  if a:'* ]]"
  ok 'unparse: python output is plain code that parses' bash -c \
    "$DUCKEYE -t unparse '$TMP/min.py' | python3 -c 'import ast,sys; t=sys.stdin.read(); assert t.strip(); ast.parse(t)'"
  has 'unparse: go spaces a parameter list'          'func add(a int, b int) int' $DUCKEYE -t unparse "$TMP/min.go"
  has 'unparse: -Q prints the selected function'     'return a + b'    $DUCKEYE -t unparse -Q '.func' "$TMP/min.py"
  ok 'unparse: -Q leaves out what it did not select' bash -c \
    "out=\$($DUCKEYE -t unparse -Q '.func' '$TMP/min.py'); [[ \$out == *'return a + b'* && \$out != *z* ]]"
  # Several files or several -Q matches must not run together (#64 review nit).
  mkdir -p "$TMP/unp2"
  printf 'def f(a,b):\n  return a+b\n' > "$TMP/unp2/a.py"
  printf 'def g(c):\n  return c\n' > "$TMP/unp2/b.py"
  printf 'class A:\n  def m1(self):\n    return 1\n  def m2(self):\n    return 2\n' > "$TMP/unp2/nest.py"
  has 'unparse: a glob names each file'              'unp2/b.py' $DUCKEYE -t unparse "$TMP/unp2/?.py"
  has 'unparse: a glob separates files by a blank line' $'return a + b\n\n'"$TMP/unp2/b.py" $DUCKEYE -t unparse "$TMP/unp2/?.py"
  has 'unparse: -Q matches are separated by a blank line' $'return 1\n\ndef m2' \
      $DUCKEYE -t unparse -Q '.func' "$TMP/unp2/nest.py"
  has 'unparse: stdin with -f py'                    'return a + b' \
      bash -c "$DUCKEYE -t unparse -f py < '$TMP/min.py'"
  # sitting_duck#197: the duckdb language does not unparse. It gives no error, only a
  # wrong text ("1 unknown_table_ref"), so duckeye has to refuse it by name.
  exits_with 'unparse: duckdb language exits 2 naming it' 2 'duckdb' \
      $DUCKEYE -t unparse -f ast:duckdb "$TMP/q.sql"
  ok 'unparse: duckdb language prints no unparse junk' bash -c \
    "out=\$($DUCKEYE -t unparse -f ast:duckdb '$TMP/q.sql' 2>&1); [[ \$out == *duckdb* && \$out != *unknown_table_ref* ]]"
  # -t unparse:PRESET passes PRESET to ast_unparse_from. sitting_duck gives the default
  # output for a name it does not know, with no error (measured, v1.19.0 and v1.20.0),
  # so duckeye refuses an unknown name itself.
  has 'unparse:tabs indents with a tab'              $'\n\tif a:'      $DUCKEYE -t unparse:tabs "$TMP/min.py"
  has 'unparse:default is a known preset'            'return a + b'    $DUCKEYE -t unparse:default "$TMP/min.py"
  refuses64 'unparse: an unknown preset is refused'  'preset'          $DUCKEYE -t unparse:bogus "$TMP/min.py"
fi
refuses64 'unparse: an empty preset is refused'      'preset'          $DUCKEYE -t unparse: "$TMP/min.py"
# Usage errors need no sitting_duck: each is refused before any query runs.
refuses64 'unparse: -S is refused'                   '-t unparse' $DUCKEYE -t unparse -S f "$TMP/min.py"
refuses64 'unparse: -s is refused'                   '-t unparse' $DUCKEYE -t unparse -s add "$TMP/min.py"
refuses64 'unparse: markdown is not code'            'code only'  $DUCKEYE -t unparse "$TMP/doc.md"
refuses64 'unparse: -d is not code'                  'code only'  $DUCKEYE -t unparse -d "$TMP/min.py"
refuses64 'unparse: a data file is not code'         'code only'  $DUCKEYE -t unparse "$TMP/cols.csv"

echo 'many-file tables: -T --tsv, -s --blocks, -f log --tsv'
# One table or one hit list over many files, in one duckdb run, for awk and sort. Measured
# in the duckeyefs spike (prototypes/duckeyefs on spike/duckeyefs, rounds 8 to 10).
mkdir -p "$TMP/mt"
printf '# Alpha\n\nkumquat one.\n\n## Beta\n\nplain text here.\n\nkumquat and fig together.\n' > "$TMP/mt/a.md"
printf 'def outer():\n    x = 1\n    return x\n\nclass K:\n    def m(self):\n        return "fig"\n' > "$TMP/mt/b.py"
printf '2026-11-07T10:00:00 INFO api: started\n2026-11-07T10:00:01 ERROR db: kumquat failed\n' > "$TMP/mt/c.log"
has '-T --tsv: a header row'                 $'file\tkind\tlevel\tname\tstart\tend\tlines\twords_incl_subsections' \
    $DUCKEYE -T --tsv "$TMP/mt/a.md" "$TMP/mt/b.py"
has '-T --tsv: a heading row with its words' $'a.md\theading\t2\tBeta\t\t\t\t10' $DUCKEYE -T --tsv "$TMP/mt/a.md" "$TMP/mt/b.py"
has '-T --tsv: a method row with its lines'  $'b.py\tfunction\t2\tm\t6\t7\t2' $DUCKEYE -T --tsv "$TMP/mt/a.md" "$TMP/mt/b.py"
has '-T --jsonl: one object a row'           '{"file":"b.py","kind":"class"' $DUCKEYE -T --jsonl "$TMP/mt/b.py"
refuses64 '-T --tsv: another option is refused' '-S' $DUCKEYE -T --tsv -S Alpha "$TMP/mt/a.md"
has '-s --blocks: the block and its heading' '§ Beta: kumquat and fig together.' $DUCKEYE -s kumquat --blocks "$TMP/mt/a.md"
ok  '-s --blocks: only the matching block, not the section' bash -c \
    "out=\$($DUCKEYE -s fig --blocks '$TMP/mt/a.md'); [[ \$out == *'fig together'* && \$out != *'plain text'* ]]"
has '-s --blocks: a code line with its definition and range' 'L7 function m (L6-7): return "fig"' \
    $DUCKEYE -s fig --blocks "$TMP/mt/b.py"
has '-s --blocks: many files put the file first' 'b.py L7 function m' $DUCKEYE -s fig --blocks "$TMP/mt/a.md" "$TMP/mt/b.py"
ok  '-s --blocks: every word must be in the block' bash -c \
    "out=\$($DUCKEYE -s 'kumquat fig' --blocks '$TMP/mt/a.md'); [[ \$out == *Beta* && \$out != *Alpha* ]]"
exits_with '-s --blocks: no match is exit 1 on stderr' 1 "no block matching 'zzqx'" $DUCKEYE -s zzqx --blocks "$TMP/mt/a.md"
families has '-f log --tsv: one row per entry'  $'c.log\t2\t2026-11-07T10:00:01\tERROR\tdb\tkumquat failed' \
    $DUCKEYE -f log --tsv "$TMP/mt/c.log"
families has '-f log --jsonl: one object a row' '"level":"ERROR"' $DUCKEYE -f log --jsonl "$TMP/mt/c.log"
exits_with '-f log --tsv with no duck_hunt installed' 2 'needs duck_hunt' env HOME="$TMP/home-bare" $DUCKEYE -f log --tsv "$TMP/mt/c.log"
# A file no log format reads (a plain JSON object) is exit 1 and one line that names it, in
# the view and the table, not two blank lines, or a "No matches found" row, and exit 0
# (Teague's JSON test, 2026-12-11).
printf '{\n  "name": "demo",\n  "level": "debug",\n  "servers": [{"host": "a", "port": 1}]\n}\n' > "$TMP/mt/config.json"
families exits_with '-f log on a plain JSON object is an error' 1 "$TMP/mt/config.json: no log entries" \
    $DUCKEYE -f log "$TMP/mt/config.json"
families exits_with '-f log --tsv on a plain JSON object is an error' 1 'no log entries' \
    $DUCKEYE -f log --tsv "$TMP/mt/config.json"
families ok '-f log --tsv: no "No matches found" row and no stdout' bash -c \
    "out=\$($DUCKEYE -f log --tsv '$TMP/mt/config.json' 2>/dev/null); [[ -z \$out ]]"
families has '-f log --tsv: a log among other files still gives its rows' $'c.log\t2\t2026-11-07T10:00:01\tERROR' \
    $DUCKEYE -f log --tsv "$TMP/mt/c.log" "$TMP/mt/config.json"

# --fs hands every argument after it to duckeyefs unchanged; eyesup is --fs mount, and
# eyesup -d is --fs unmount. A stand-in duckeyefs prints what it got and exits 3.
mkdir -p "$TMP/fsbin"
printf '#!/bin/sh\nprintf "fs:"; for a in "$@"; do printf " [%%s]" "$a"; done; echo; exit 3\n' >"$TMP/fsbin/duckeyefs"
chmod +x "$TMP/fsbin/duckeyefs"
ln -sf "$(realpath "$SCRIPT")" "$TMP/fsbin/eyesup"
exits_with '--fs: no duckeyefs is exit 127' 127 'needs duckeyefs' env PATH=/usr/bin:/bin "$SCRIPT" --fs mount
has '--fs mount passes through' 'fs: [mount]' env PATH="$TMP/fsbin:$PATH" "$SCRIPT" --fs mount
has '--fs passes every argument unchanged' 'fs: [set] [-f] [log] [*.json]' env PATH="$TMP/fsbin:$PATH" "$SCRIPT" --fs set -f log '*.json'
exits_with '--fs keeps duckeyefs exit status' 3 '' env PATH="$TMP/fsbin:$PATH" "$SCRIPT" --fs status
has 'eyesup is --fs mount' 'fs: [mount] [src]' env PATH="$TMP/fsbin:$PATH" "$TMP/fsbin/eyesup" src
has 'eyesup -d is --fs unmount' 'fs: [unmount]' env PATH="$TMP/fsbin:$PATH" "$TMP/fsbin/eyesup" -d
exits_with '--mount is gone (use --fs mount)' 64 'unknown option' "$SCRIPT" --mount

# B1, CLI: a file or folder that exists as written is opened as that file, not read as a glob.
# Each name has a decoy that the glob reading of it would also match. A name that does not exist
# stays a glob (last two cases).
lp=$TMP/lit; mkdir -p "$lp/h[1]" "$lp/h1" "$lp/g"
printf 'id\nLIT_BR\n' >"$lp/a[1].csv";  printf 'id\nDECOY_BR\n' >"$lp/a1.csv"
printf 'id\nLIT_ST\n' >"$lp/b*.csv";    printf 'id\nDECOY_ST\n' >"$lp/bz.csv"
printf 'id\nLIT_QM\n' >"$lp/c?.csv";    printf 'id\nDECOY_QM\n' >"$lp/cz.csv"
printf 'id\nLIT_DIR\n' >"$lp/h[1]/f.csv"; printf 'id\nDECOY_DIR\n' >"$lp/h1/f.csv"
printf '# LIT_MD\n\ntext\n' >"$lp/d[1].md";  printf '# DECOY_MD\n\ntext\n' >"$lp/d1.md"
printf '<html><body><h1>LIT_HT</h1></body></html>\n' >"$lp/e[1].html"
printf '<html><body><h1>DECOY_HT</h1></body></html>\n' >"$lp/e1.html"
printf 'id\nG_ONE\n' >"$lp/g/x1.csv"; printf 'id\nG_TWO\n' >"$lp/g/x2.csv"
printf 'id\nLIT_JS\n' >"$lp/j1.csv"
for c in 'a[1].csv:LIT_BR:DECOY_BR' 'b*.csv:LIT_ST:DECOY_ST' 'c?.csv:LIT_QM:DECOY_QM' 'h[1]/f.csv:LIT_DIR:DECOY_DIR'; do
  IFS=: read -r nm want decoy <<<"$c"
  has     "literal path $nm opens that file"  "$want"  $DUCKEYE -d "$lp/$nm"
  no_leak "literal path $nm is not a glob"    "$decoy" $DUCKEYE -d "$lp/$nm"
done
has     'literal path d[1].md opens that file'    LIT_MD   $DUCKEYE -d "$lp/d[1].md"
no_leak 'literal path d[1].md is not a glob'      DECOY_MD $DUCKEYE -d "$lp/d[1].md"
has     'literal path e[1].html opens that file'  LIT_HT   $DUCKEYE -d "$lp/e[1].html"
no_leak 'literal path e[1].html is not a glob'    DECOY_HT $DUCKEYE -d "$lp/e[1].html"
has     'literal path e[1].html renders that file'    LIT_HT   $DUCKEYE -t md "$lp/e[1].html"
no_leak 'literal path e[1].html render is no glob'    DECOY_HT $DUCKEYE -t md "$lp/e[1].html"
has     'a real glob still matches the first file'  G_ONE $DUCKEYE -d "$lp/g/*.csv"
has     'a real glob still matches the second file' G_TWO $DUCKEYE -d "$lp/g/*.csv"
has     'a glob that names no file stays a glob'    LIT_JS $DUCKEYE -d "$lp/j?.csv"

echo "database files (duckeyefs spec 4.11, D16 step 1)"
db=$TMP/shop.duckdb
duckdb -noheader -c "ATTACH '$db' AS s; USE s;
  CREATE TABLE items(id INTEGER, name VARCHAR); INSERT INTO items VALUES (1, 'pen'), (2, 'ink');
  COMMENT ON TABLE items IS 'what we | sell';
  CREATE SCHEMA sales; CREATE TABLE sales.orders(item INTEGER, qty INTEGER); INSERT INTO sales.orders VALUES (1, 4), (2, 5);
  CREATE VIEW sales.totals AS SELECT item, sum(qty)::INTEGER AS qty FROM sales.orders GROUP BY item ORDER BY item;
  CREATE MACRO sales.top_n(n) AS TABLE SELECT * FROM sales.orders LIMIT n;
  CREATE TABLE gone(x INTEGER); CREATE VIEW broken AS SELECT * FROM gone; DROP TABLE gone;" >/dev/null 2>&1
dbsum=$(sha256sum <"$db")
db_ov=$'# shop.duckdb\n\nDuckDB database, read only. 2 schema(s), 2 table(s), 2 view(s), 1 macro(s).\n\n## main\n\n| object | kind | rows | columns | comment |\n|---|---|---|---|---|\n| broken | view | - | ? |  |\n| items | table | 2 | 2 | what we \\| sell |\n\n## sales\n\n| object | kind | rows | columns | comment |\n|---|---|---|---|---|\n| orders | table | 2 | 2 |  |\n| totals | view | - | 2 |  |\n\nMacros (listed only; running them comes with catalog files):\n\n| macro | kind | parameters | comment |\n|---|---|---|---|\n| top_n | table macro | n |  |'
_run $DUCKEYE "$db"
if [[ $_rc == 0 && $_out == "$db_ov" ]]; then pass=$((pass+1)); echo '  ok   .duckdb: the overview, as the views write overview.md'
else fail=$((fail+1)); printf '  FAIL .duckdb: the overview (rc %s)\n%s\n' "$_rc" "$_out"; fi
_run $DUCKEYE -T "$db"
if [[ $_rc == 0 && $_out == $'main\n  main.broken  view\n  main.items  table\nsales\n  sales.orders  table\n  sales.totals  view\n  sales.top_n(n)  table macro' ]]; then
  pass=$((pass+1)); echo '  ok   .duckdb -T: schemas, then SCHEMA.OBJECT and kind'
else fail=$((fail+1)); printf '  FAIL .duckdb -T (rc %s)\n%s\n' "$_rc" "$_out"; fi
_run $DUCKEYE "$db" --table sales.totals -t tsv
[[ $_rc == 0 && $_out == $'item\tqty\n1\t4\n2\t5' ]] && { pass=$((pass+1)); echo '  ok   --table SCHEMA.VIEW reads the view'; } ||
  { fail=$((fail+1)); printf '  FAIL --table SCHEMA.VIEW (rc %s) %q\n' "$_rc" "$_out"; }
_run $DUCKEYE "$db" --table items -w 'id > 1' -c name -t tsv
[[ $_rc == 0 && $_out == $'name\nink' ]] && { pass=$((pass+1)); echo '  ok   --table OBJECT is schema main; -w and -c apply'; } ||
  { fail=$((fail+1)); printf '  FAIL --table with -w -c (rc %s) %q\n' "$_rc" "$_out"; }
_run $DUCKEYE "$db" -E table:sales.orders -l 1 -t tsv
[[ $_rc == 0 && $_out == $'item\tqty\n1\t4' ]] && { pass=$((pass+1)); echo '  ok   -E table:SCHEMA.OBJECT is --table; -l applies'; } ||
  { fail=$((fail+1)); printf '  FAIL -E table:NAME (rc %s) %q\n' "$_rc" "$_out"; }
has       '--table with -z summarises that table'      'column_name'        $DUCKEYE "$db" --table items -z -t csv
refuses64 'a name the file does not have lists the names' 'it has main.broken, main.items, sales.orders, sales.totals' $DUCKEYE "$db" --table nope
refuses64 '--table on a file that is not a database' 'is not one'           $DUCKEYE "$TMP/d.csv" --table x
refuses64 '-z with no --table names --table'          'name it with --table' $DUCKEYE "$db" -z
refuses64 '-w with no --table names --table'          'name it with --table' $DUCKEYE "$db" -w 'id = 1'
refuses64 '-S on a database refuses'                  'no sections'          $DUCKEYE "$db" -S x
refuses64 '-T with --table refuses'                   '-T lists the whole database' $DUCKEYE "$db" -T --table items
refuses64 '-E table:A and --table together refuse'    'give one'             $DUCKEYE "$db" -E table:items --table items
cp "$db" "$TMP/shop-copy.db"
has       'a .db that is a DuckDB file reads as one'  'DuckDB database, read only' $DUCKEYE "$TMP/shop-copy.db"
cp "$db" "$TMP/shopnosuffix"
has       '-f data:duckdb names a database file'      'DuckDB database, read only' $DUCKEYE -f data:duckdb "$TMP/shopnosuffix"
[[ $(sha256sum <"$db") == "$dbsum" ]] && { pass=$((pass+1)); echo '  ok   reading leaves the database file unchanged'; } ||
  { fail=$((fail+1)); echo '  FAIL reading changed the database file'; }
python3 - "$TMP/shop.sqlite" <<'PYEOF'
import sqlite3, sys
c = sqlite3.connect(sys.argv[1])
c.executescript("CREATE TABLE items(id INTEGER, name TEXT); INSERT INTO items VALUES (1, 'pen'), (2, 'ink'); CREATE VIEW cheap AS SELECT * FROM items WHERE id = 1;")
c.commit()
PYEOF
if duckdb -c 'SET autoload_known_extensions=false; LOAD sqlite;' >/dev/null 2>&1; then
  has     '.sqlite: the overview'                     'SQLite database, read only. 1 schema(s), 1 table(s), 1 view(s), 0 macro(s).' $DUCKEYE "$TMP/shop.sqlite"
  _run $DUCKEYE "$TMP/shop.sqlite" --table cheap -t tsv
  [[ $_rc == 0 && $_out == $'id\tname\n1\tpen' ]] && { pass=$((pass+1)); echo '  ok   .sqlite --table reads a view'; } ||
    { fail=$((fail+1)); printf '  FAIL .sqlite --table (rc %s) %q\n' "$_rc" "$_out"; }
else
  dies_with '.sqlite with no sqlite extension names it' 'needs the sqlite extension' $DUCKEYE "$TMP/shop.sqlite"
  skipping '.sqlite overview and --table' 'the sqlite extension is not installed'
fi


echo "line numbers on documents (duckeyefs spec, D14)"
nmd=$TMP/n.md
printf '%s\n' '# Guide' '' 'Intro.' '' '## Setup' '' 'Install it.' '' '```sh' '# not a heading' '```' '' '### Options' '' 'Pick one.' '' '## Usage' '' 'Run it.' '' >"$nmd"
_run $DUCKEYE -n "$nmd"
[[ $_rc == 0 && $_out == "$(cat -n "$nmd")" ]] && { pass=$((pass+1)); echo '  ok   -n on markdown is cat -n of the file'; } ||
  { fail=$((fail+1)); printf '  FAIL -n on markdown (rc %s) %q\n' "$_rc" "$_out"; }
_run $DUCKEYE -n -S setup "$nmd"
[[ $_rc == 0 && $_out == "$(cat -n "$nmd" | sed -n 5,15p)" ]] && { pass=$((pass+1)); echo '  ok   -n -S keeps file line numbers; a fenced # is not a heading'; } ||
  { fail=$((fail+1)); printf '  FAIL -n -S setup (rc %s) %q\n' "$_rc" "$_out"; }
_run $DUCKEYE -n -S usage "$nmd"
[[ $_rc == 0 && $_out == "$(cat -n "$nmd" | sed -n 17,19p)" ]] && { pass=$((pass+1)); echo '  ok   -n -S drops trailing blank lines'; } ||
  { fail=$((fail+1)); printf '  FAIL -n -S usage (rc %s) %q\n' "$_rc" "$_out"; }
printf 'one\ntwo\n' >"$TMP/n.txt"
_run $DUCKEYE -n "$TMP/n.txt"
[[ $_rc == 0 && $_out == $'     1\tone\n     2\ttwo' ]] && { pass=$((pass+1)); echo '  ok   -n on a .txt file'; } ||
  { fail=$((fail+1)); printf '  FAIL -n on .txt (rc %s) %q\n' "$_rc" "$_out"; }
dies_with '-n -S with no match says so' 'no section matching' $DUCKEYE -n -S nope "$nmd"
refuses64 '-n -s on a document is not built yet' 'not built yet' $DUCKEYE -n -s 1 "$nmd"

# Many files in one call. Agents looped one process per file (suite-bench run 1: 118
# calls over 59 files), because -d and -Q took a glob but refused a list, -T --tsv and
# -f log --tsv took a list but refused a glob, and -d gave rows with no file column.
M=$TMP/many; mkdir -p "$M"
printf '# One\n\nalpha\n' >"$M/a.md"
printf '# Two\n\nbeta\n\n## Sub\n\ngamma\n' >"$M/b.md"
printf '<h1>H</h1><p>x</p>' >"$M/p.html"; cp "$M/p.html" "$M/q.html"
printf 'def foo():\n    pass\n' >"$M/m1.py"; cp "$M/m1.py" "$M/m2.py"
printf '2024-01-01T00:00:00 ERROR app: boom\n' >"$M/l1.log"; cp "$M/l1.log" "$M/l2.log"
# same NAME WANT CMD: CMD (run by bash) succeeds and prints exactly WANT.
same() { local n=$1 want=$2; shift 2
  _run bash -c "$*"
  if (( _rc == 0 )) && [[ $_out == "$want" ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  elif m=$(missing_ext "$_err$_out"); then skipping "$n" "$m unavailable"
  else fail=$((fail+1)); printf '  FAIL %s (rc %s, got %q, want %q)\n' "$n" "$_rc" "${_out:0:120}" "$want"; fi; }
# (a) -d on documents: a file_path column, one distinct value per file.
same 'many: -d glob of markdown has file_path, 2 distinct files' 2 \
    "$DUCKEYE -d '$M/*.md' -c file_path | sort -u | wc -l"
same 'many: -d glob of html has file_path, 2 distinct files' 2 \
    "$DUCKEYE -d '$M/*.html' -c file_path | sort -u | wc -l"
same 'many: -d list of markdown has file_path, 2 distinct files' 2 \
    "$DUCKEYE -d '$M/a.md' '$M/b.md' -c file_path | sort -u | wc -l"
same 'many: -d list with -t csv keeps one header line' 1 \
    "$DUCKEYE -d '$M/a.md' '$M/b.md' -t csv | grep -c '^kind,\|^file_path,'"
mkdir -p "$M/dash"; printf '# Dash\n' >"$M/dash/-d.md"
# Always the bash script, so the Rust CLI run prints the same line (it compares outputs).
# Two files match the glob, so the several-FILE loop runs and its ./ prefix is what keeps -d.md a file.
printf '# Other\n' >"$M/dash/b.md"
same 'many: -T over a glob reads a file named -d.md as a file, not an option' 1 \
    "cd '$M/dash' && ${SCRIPT/#.\//$PWD/} -T '*.md' | grep -c Dash"
# A named FILE that is not there: the others still print, stderr names it, exit 66.
_run $DUCKEYE -d "$M/nonexist.md" "$M/a.md" -c file_path
[[ $_rc == 66 && $_out == *a.md* && $_err == *nonexist.md* ]] && { pass=$((pass+1)); echo '  ok   many: a missing FILE in a list exits 66, names it, and the rest print'; } ||
  { fail=$((fail+1)); printf '  FAIL many: missing FILE in a list (rc %s, out %q, err %q)\n' "$_rc" "${_out:0:80}" "${_err:0:120}"; }
# A readable FILE with no match keeps the old rule: 0 when any child matched.
_run $DUCKEYE -S One "$M/a.md" "$M/b.md"
[[ $_rc == 0 ]] && { pass=$((pass+1)); echo '  ok   many: a FILE with no match still exits 0 when another matched'; } ||
  { fail=$((fail+1)); printf '  FAIL many: no-match FILE exit (rc %s, err %q)\n' "$_rc" "${_err:0:120}"; }
# A quoted glob with a match that cannot be read: stderr names it, the rest print, exit 66.
mkdir -p "$M/gu"; printf '# Good\n\n## Sec\n\ntext\n' >"$M/gu/a.md"; printf '# Bad\n' >"$M/gu/b.md"; chmod 000 "$M/gu/b.md"
ln -sf "$M/gu/nowhere.md" "$M/gu/c.md"
if [[ -r $M/gu/b.md ]]; then echo '  skip many: glob with an unreadable match (running as a user that reads mode 000)'; else
for _m in '-d -c file_path' '-T' '-S Sec' '-Q heading'; do
  _run bash -c "cd '$M/gu' && ${SCRIPT/#.\//$PWD/} $_m '*.md'"
  [[ $_rc == 66 && ( $_out == *a.md* || $_out == *Good* || $_out == *Sec* ) && $_err == *b.md* && $_err == *c.md* ]] && { pass=$((pass+1)); echo "  ok   many: glob with an unreadable match, $_m, exits 66"; } ||
    { fail=$((fail+1)); printf '  FAIL many: glob unreadable %s (rc %s, out %q, err %q)\n' "$_m" "$_rc" "${_out:0:80}" "${_err:0:120}"; }
done
fi
chmod 600 "$M/gu/b.md"
# A glob whose ONLY match cannot be read (mode 000, or a broken link) is named too: exit 66.
mkdir -p "$M/sole1" "$M/sole2"; printf '# Bad\n' >"$M/sole1/z.md"; chmod 000 "$M/sole1/z.md"
ln -sf "$M/sole2/nowhere.md" "$M/sole2/y.md"
for _s in sole1/z.md sole2/y.md; do
  if [[ $_s == sole1/* && -r $M/$_s ]]; then echo "  skip many: sole unreadable glob match (running as a user that reads mode 000)"; continue; fi
  for _m in '-d -c file_path' '-T' '-S Sec'; do
    _run bash -c "cd '$M/${_s%/*}' && ${SCRIPT/#.\//$PWD/} $_m '*.md'"
    [[ $_rc == 66 && $_err == *${_s#*/}* ]] && { pass=$((pass+1)); echo "  ok   many: sole unreadable glob match ${_s#*/}, $_m, exits 66"; } ||
      { fail=$((fail+1)); printf '  FAIL many: sole unreadable %s %s (rc %s, out %q, err %q)\n' "$_s" "$_m" "$_rc" "${_out:0:80}" "${_err:0:120}"; }
  done
done
chmod 600 "$M/sole1/z.md"
# A directory matched by a ** glob is skipped on the fallback, as a readable glob skips it: no duplicate rows.
mkdir -p "$M/dm/d.md"; printf '# In\n' >"$M/dm/d.md/i.md"; printf '# Bad\n' >"$M/dm/bad.md"; chmod 000 "$M/dm/bad.md"
if [[ -r $M/dm/bad.md ]]; then echo "  skip many: directory match on the fallback (running as a user that reads mode 000)"; else
  _run bash -c "cd '$M/dm' && ${SCRIPT/#.\//$PWD/} -d -c file_path '**/*.md'"
  [[ $_rc == 66 && $_err == *bad.md* && $(grep -c . <<<"$_out") == 1 && $_out == *'d.md/i.md'* ]] && { pass=$((pass+1)); echo '  ok   many: a directory matched on the fallback is skipped, no duplicate rows'; } ||
    { fail=$((fail+1)); printf '  FAIL many: directory match on fallback (rc %s, out %q, err %q)\n' "$_rc" "${_out:0:120}" "${_err:0:120}"; }
fi
chmod 600 "$M/dm/bad.md"
# A glob with no match keeps its behaviour (exit 66, "no file matches"); a readable glob is untouched.
_run bash -c "cd '$M/gu' && ${SCRIPT/#.\//$PWD/} -d -c file_path '*.nomatch'"; _nm=$_rc
_run bash -c "cd '$M/gu' && ${SCRIPT/#.\//$PWD/} -d -c file_path 'a*.md'"
[[ $_nm != 0 && $_rc == 0 && $_out == *a.md* ]] && { pass=$((pass+1)); echo '  ok   many: no-match glob still fails; readable glob exits 0'; } ||
  { fail=$((fail+1)); printf '  FAIL many: no-match/readable glob (nm %s, rc %s, err %q)\n' "$_nm" "$_rc" "${_err:0:120}"; }
# one file keeps its old columns
no_leak 'many: -d on one file adds no file_path' 'file_path' $DUCKEYE -d "$M/a.md" -t csv
# (b) a glob and a list give the same result, in every mode that reads files.
for _m in "-d" "-Q heading" "-T" "-T --tsv" "-f log --tsv"; do
  case $_m in "-f log"*) _g='l*.log' _l="'$M/l1.log' '$M/l2.log'" ;; *) _g='*.md' _l="'$M/a.md' '$M/b.md'" ;; esac
  # (blank lines only separate files in a glob's rendered view, so they are dropped)
  _want=$(bash -c "$DUCKEYE $_m '$M/$_g' 2>/dev/null" </dev/null | grep -v '^$')
  _got=$(bash -c "$DUCKEYE $_m $_l 2>/dev/null" </dev/null | grep -v '^$')
  if [[ -n $_want && $_want == "$_got" ]]; then pass=$((pass+1)); printf '  ok   many: %s takes a glob and a list alike\n' "$_m"
  elif [[ $_want == *"Extension"* || -z $_want && $_m == "-f log"* ]] && missing_ext "$_want" >/dev/null; then skipping "many: $_m" 'extension unavailable'
  else fail=$((fail+1)); printf '  FAIL many: %s glob and list differ (glob %q, list %q)\n' "$_m" "${_want:0:80}" "${_got:0:80}"; fi
done
# (c) --help shows the three forms in its first 40 lines.
has 'many: --help head shows a glob'      "duckeye -d 'docs/**/*.md'"  bash -c "$DUCKEYE --help | head -40"
has 'many: --help head shows a file list' "duckeye -d a.md b.md"       bash -c "$DUCKEYE --help | head -40"
has 'many: --help head shows #name'       "heading#Intro"               bash -c "$DUCKEYE --help | head -40"
# (d) --help says one piped row is one line.
has 'many: --help says | wc -l counts rows' 'counts rows' bash -c "$DUCKEYE --help | head -40"

# --help names the call selectors (#123): a function that calls NAME, with a file glob.
has '--help names :calls'  ':calls(' bash -c "$DUCKEYE --help"
has '--help names :has'    ':has(.call#' bash -c "$DUCKEYE --help"
CG=$TMP/callglob; mkdir -p "$CG"
printf 'package a\n\nfunc Run() {\n\tEmitEvent("a")\n}\n\nfunc EmitEvent(s string) {}\n' >"$CG/a.go"
cp "$CG/a.go" "$CG/b.go"
# The :calls example line in --help runs as printed, with its 'app/*.go' pointed at the fixtures.
_ex=$(bash -c "$DUCKEYE --help" 2>/dev/null | grep -m1 -o "duckeye -d [^#]*:calls([A-Za-z]*)[^#]*app/[*]\.go'")
_ex=${_ex/duckeye/${DUCKEYE/#.\//$PWD/}}; _ex=${_ex/app\//$CG/}
same '--help :calls example runs on a glob and returns rows' 2 "bash -c \"$_ex\" | grep -c Run"

# -d on documents has a section column (#124): the nearest heading above the row, at any
# level; NULL above the first heading. A heading row carries its own title.
SC=$TMP/sec; mkdir -p "$SC"
printf '# A\n\n```sh\nrebuild(x)\n```\n\n## B\n\npara b\n' >"$SC/a.md"
printf 'pre\n\n# Z\n\nzed\n\n## Y\n\n### X\n\ndeep\n\n## W\n\nback\n' >"$SC/b.md"
same 'section: code and paragraph rows carry the heading above them' $'code,A\nparagraph,B' \
    "$DUCKEYE -d -t csv -c element_type,section -w \"element_type IN ('code','paragraph')\" '$SC/a.md'  | tail -n +2 | tr -d '\\r'"
same 'section: a row above the first heading is NULL' 1 \
    "$DUCKEYE -d -t csv -c element_type -w 'section IS NULL' '$SC/b.md' | tail -n +2 | tr -d '\\r' | wc -l"
same 'section: a row under an h3 inside an h2 gets the h3 text' 'deep,X' \
    "$DUCKEYE -d -t csv -c content,section -w \"content = 'deep'\" '$SC/b.md' | tail -n +2 | tr -d '\\r'"
same 'section: the next h2 after an h3 resets it' 'back,W' \
    "$DUCKEYE -d -t csv -c content,section -w \"content = 'back'\" '$SC/b.md' | tail -n +2 | tr -d '\\r'"
same 'section: a glob has section per file, beside file_path' $'a.md,B\nb.md,W' \
    "$DUCKEYE -d -t csv -c file_path,section -w \"content IN ('para b','back')\" '$SC/*.md' | tail -n +2 | tr -d '\\r' | sed 's#.*/##'"
same 'section: a FILE list gives the same per-file sections' $'a.md,B\nb.md,W' \
    "$DUCKEYE -d -t csv -c file_path,section -w \"content IN ('para b','back')\" '$SC/a.md' '$SC/b.md' | tail -n +2 | tr -d '\\r' | sed 's#.*/##'"

# A heading with inline markup has an empty content in HTML; its text is in inline child
# rows (#144). Section takes the children's text, as -T shows it. Markdown keeps the whole
# title in the heading row, so it was never affected. An empty heading keeps today's value.
printf '<h2>One</h2><pre><code class="language-python">f(1)</code></pre><h2>Two <em>b</em></h2><pre><code class="language-python">f(2)</code></pre>\n' >"$SC/i.html"
printf '<h2>One</h2><p>p1</p><h2>A <em>b <strong>c</strong></em> <a href="x">d</a></h2><p>p2</p>\n' >"$SC/n.html"
printf '# One\n\npa\n\n## Two *b* and **c**\n\npb\n' >"$SC/m.md"
printf '<h2>One</h2><p>p1</p><h2></h2><p>p2</p>\n' >"$SC/e.html"
same 'section: an html heading with inline markup gives its text' $'f(1),One\nf(2),Two b' \
    "$DUCKEYE -d -t csv -c content,section -w \"element_type='code'\" '$SC/i.html' | tail -n +2 | tr -d '\\r'"
same 'section: nested inline parts join in document order' 'p2,A b c d' \
    "$DUCKEYE -d -t csv -c content,section -w \"content = 'p2'\" '$SC/n.html' | tail -n +2 | tr -d '\\r'"
same 'section: a markdown heading with inline markup is whole already' 'pb,Two b and c' \
    "$DUCKEYE -d -t csv -c content,section -w \"content = 'pb'\" '$SC/m.md' | tail -n +2 | tr -d '\\r'"
same 'section: a heading with no text at all keeps the one above' 'p2,One' \
    "$DUCKEYE -d -t csv -c content,section -w \"content = 'p2'\" '$SC/e.html' | tail -n +2 | tr -d '\\r'"

# Many FILEs, read bugs #118-#122 (suite-usefulness findings on 91a99ca).
MF=$TMP/mf; mkdir -p "$MF"
printf '# One\n\nalpha\n\n```py\nx = 1\n```\n' >"$MF/a.md"
printf '# Two\n\nbeta\n' >"$MF/b.md"
printf '{"cells":[{"cell_type":"markdown","metadata":{},"source":["# Note\\n","gamma"]}],"metadata":{},"nbformat":4,"nbformat_minor":5}' >"$MF/n.ipynb"
printf "not a zip" >"$MF/bad.docx"
# #118: a notebook in a FILE list keeps its rows, with file_path like the other formats.
same '#118: a notebook in a FILE list has file_path, 2 distinct files' 2 \
    "$DUCKEYE -d -t csv -c file_path '$MF/a.md' '$MF/n.ipynb' 2>/dev/null | tail -n +2 | sort -u | wc -l"
_run $DUCKEYE -d -t csv -c file_path "$MF/a.md" "$MF/n.ipynb"
[[ $_rc == 0 && -z $_err ]] && { pass=$((pass+1)); echo '  ok   #118: a notebook in a FILE list prints nothing on stderr'; } ||
  { fail=$((fail+1)); printf '  FAIL #118: notebook in a list (rc %s, err %q)\n' "$_rc" "${_err:0:120}"; }
# #118: a FILE that fails inside a read of many makes the run exit non-zero and is named.
_run $DUCKEYE -d -t csv -c file_path "$MF/a.md" "$MF/bad.docx"
[[ $_rc != 0 && $_err == *bad.docx* && $_out == *a.md* ]] && { pass=$((pass+1)); echo '  ok   #118: a FILE that fails in a list exits non-zero and is named'; } ||
  { fail=$((fail+1)); printf '  FAIL #118: failing FILE in a list (rc %s, err %q)\n' "$_rc" "${_err:0:160}"; }
# #121: the children of a FILE list run in parallel; the rows, the stderr lines, and the exit
# status must be what a serial run (DUCKEYE_JOBS=1) gives, bad and missing FILEs included.
_par="$DUCKEYE -d -t csv -c file_path '$MF/a.md' '$MF/bad.docx' '$MF/none.md' '$MF/a.md' 2>&1; echo rc=\$?"
_run bash -c "DUCKEYE_JOBS=1 $_par"; _ser=$_out
_run bash -c "DUCKEYE_JOBS=4 $_par"
[[ -n $_ser && $_out == "$_ser" && $_ser == *bad.docx* && $_ser == *none.md* ]] && { pass=$((pass+1)); echo '  ok   #121: parallel FILE list equals the serial run, bad and missing FILEs included'; } ||
  { fail=$((fail+1)); printf '  FAIL #121: parallel differs from serial (serial %q, parallel %q)\n' "${_ser:0:200}" "${_out:0:200}"; }
# #121 (F3 of the PR review): the same check with a different FILE at each end, so a swap of the first
# and the last FILE shows. The rows are compared with the serial run AND with the order the FILEs were given.
_par2="$DUCKEYE -d -t csv -c file_path '$MF/a.md' '$MF/bad.docx' '$MF/none.md' '$MF/b.md' 2>&1; echo rc=\$?"
_run bash -c "DUCKEYE_JOBS=1 $_par2"; _ser2=$_out
_run bash -c "DUCKEYE_JOBS=4 $_par2"
_ia=${_out%%a.md*}; _ib=${_out%%b.md*}
[[ -n $_ser2 && $_out == "$_ser2" && ${#_ia} -lt ${#_ib} && $_ser2 == *bad.docx* ]] && { pass=$((pass+1)); echo '  ok   #121: parallel keeps FILE order with different first and last FILEs'; } ||
  { fail=$((fail+1)); printf '  FAIL #121: first/last FILE order (serial %q, parallel %q)\n' "${_ser2:0:200}" "${_out:0:200}"; }
# Which path ran: a mktemp that logs its calls. The parallel path makes one folder (mktemp -d .../duckeye-many.*).
mkdir -p "$MF/shim"; _mk=$(command -v mktemp)
printf '#!/bin/bash\necho "$*" >>"$MKLOG"\nexec %s "$@"\n' "$_mk" >"$MF/shim/mktemp"; chmod +x "$MF/shim/mktemp"
# pathrun NAME JOBS WANT STDIN FILE...: WANT is the number of parallel folders the run makes (0 = serial).
pathrun() { local n=$1 j=$2 want=$3 in=$4; shift 4; local log=$MF/shim/log.$RANDOM
  : >"$log"; _out=$(printf '%s' "$in" | MKLOG=$log PATH="$MF/shim:$PATH" DUCKEYE_JOBS=$j $DUCKEYE -d -t csv -c file_path "$@" 2>&1); _rc=$?
  local got; got=$(grep -c -- '^-d .*duckeye-many' "$log")
  if [[ $got == "$want" && $_out == *a.md* && $_out == *b.md* ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (parallel folders %s, want %s, rc %s, out %q)\n' "$n" "$got" "$want" "$_rc" "${_out:0:120}"; fi; }
pathrun '#121: DUCKEYE_JOBS=4 on two FILEs takes the parallel path' 4 1 '' "$MF/a.md" "$MF/b.md"
pathrun '#121: DUCKEYE_JOBS=1 takes the serial path' 1 0 '' "$MF/a.md" "$MF/b.md"
pathrun '#121: a "-" among the FILEs keeps the serial path' 4 0 $'# S\n\nx\n' "$MF/a.md" - "$MF/b.md"
# #119, #120: a quoted glob gives the same rows as the list the shell would make of it.
mkdir -p "$MF/dx" "$MF/mix"
if command -v pandoc >/dev/null; then
  pandoc "$MF/a.md" -o "$MF/dx/x.docx" 2>/dev/null; pandoc "$MF/b.md" -o "$MF/dx/y.docx" 2>/dev/null
  cp "$MF/dx/x.docx" "$MF/mix/x.docx"
fi
cp "$MF/a.md" "$MF/mix/a.md"; cp "$MF/n.ipynb" "$MF/mix/n.ipynb"
# globeq NAME DIR GLOB: -d on the quoted GLOB and on the unquoted one print the same, non-empty rows.
globeq() { local n=$1 d=$2 g=$3
  _run bash -c "cd '$d' && ${SCRIPT/#.\//$PWD/} -d -t csv -c file_path '$g'"; local q=$_out qe=$_err qr=$_rc
  _run bash -c "cd '$d' && ${SCRIPT/#.\//$PWD/} -d -t csv -c file_path $g"
  if [[ $qr == 0 && -n $q && $q == "$_out" && $(wc -l <<<"$q") -gt 2 ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (quoted rc %s, err %q; list rc %s)\n' "$n" "$qr" "${qe:0:120}" "$_rc"; fi; }
if [[ -f $MF/dx/x.docx ]]; then
  globeq '#119: a quoted DOCX glob gives the rows of the list' "$MF/dx" '*.docx'
  globeq '#120: a quoted glob with no extension gives the rows of the list' "$MF/mix" '*'
else skipping '#119/#120: DOCX globs' 'needs pandoc'; fi
# #121: -d -Q over many document FILEs keeps file_path (only a.md holds a code block).
_run $DUCKEYE -d -t csv -c file_path -Q code "$MF/a.md" "$MF/b.md"
[[ $_rc == 0 && $_out == *a.md* && $(grep -c . <<<"$_out") == 2 && $_err != *Error* ]] && { pass=$((pass+1)); echo '  ok   #121: -d -Q over a FILE list has file_path'; } ||
  { fail=$((fail+1)); printf '  FAIL #121: -d -Q over a list (rc %s, out %q, err %q)\n' "$_rc" "${_out:0:80}" "${_err:0:120}"; }
_run bash -c "cd '$MF' && ${SCRIPT/#.\//$PWD/} -d -t csv -c file_path -Q code '*.md'"
[[ $_rc == 0 && $_out == *a.md* && $(grep -c . <<<"$_out") == 2 && $_err != *Error* ]] && { pass=$((pass+1)); echo '  ok   #121: -d -Q over a quoted glob has file_path'; } ||
  { fail=$((fail+1)); printf '  FAIL #121: -d -Q over a glob (rc %s, out %q, err %q)\n' "$_rc" "${_out:0:80}" "${_err:0:120}"; }
# #139: -d -t json over several FILEs, mixed formats too, is one JSON array holding every row.
printf '<h1>C</h1><p>hi</p>' >"$MF/c.html"
_run $DUCKEYE -d -t json "$MF/a.md" "$MF/b.md" "$MF/c.html"
_n=$(printf '%s' "$_out" | python3 -c 'import json,sys; print(len(json.load(sys.stdin)))' 2>/dev/null)
_w=$(for _f in a.md b.md c.html; do $DUCKEYE -d -t jsonl "$MF/$_f"; done | grep -c .)
[[ $_rc == 0 && -n $_n && $_n == "$_w" && $_n -gt 3 ]] && { pass=$((pass+1)); echo '  ok   #139: -d -t json over mixed FILEs is one JSON array with every row'; } ||
  { fail=$((fail+1)); printf '  FAIL #139: -d -t json over mixed FILEs (rc %s, rows %q of %q, err %q)\n' "$_rc" "$_n" "$_w" "${_err:0:120}"; }
# #163: -d -t csv over a glob whose FIRST file has no match: the header is line 1, once, and no row is lost.
mkdir -p "$MF/h163"
printf '# N\n\nno code here\n' >"$MF/h163/aaa.md"
printf '# One\n\n```python\ndef refresh_one():\n    pass\n```\n' >"$MF/h163/one.md"
printf '# Zed\n\n```python\ndef refresh_zed():\n    pass\n```\n' >"$MF/h163/zzz.md"
for _t in csv tsv; do
  _run bash -c "cd '$MF/h163' && ${SCRIPT/#.\//$PWD/} -d -t $_t -c file_path,section -Q 'code .func[name^=refresh]' '*.md'"
  _out=${_out//$'\r'/}   # the csv writer ends lines with CRLF
  [[ $_rc == 0 && $(head -n1 <<<"$_out") == file_path[,$'\t']section && $(grep -c . <<<"$_out") == 3 && $(grep -c '^file_path' <<<"$_out") == 1 ]] && { pass=$((pass+1)); echo "  ok   #163: -t $_t over a glob whose first file has no match: header first, once, every row"; } ||
    { fail=$((fail+1)); printf '  FAIL #163: -t %s glob, first file without match (rc %s, out %q, err %q)\n' "$_t" "$_rc" "${_out:0:100}" "${_err:0:120}"; }
done
# #164: -c file_path,... works on ONE markdown file as it does on a glob.
_run bash -c "cd '$MF/h163' && ${SCRIPT/#.\//$PWD/} -d -t csv -c file_path,section -Q 'code .func[name^=refresh]' one.md"
_out=${_out//$'\r'/}
[[ $_rc == 0 && $(head -n1 <<<"$_out") == file_path,section && $(grep -c . <<<"$_out") == 2 && $_err != *Error* ]] && { pass=$((pass+1)); echo '  ok   #164: -c file_path on one markdown file with -Q'; } ||
  { fail=$((fail+1)); printf '  FAIL #164: -c file_path on one .md (rc %s, out %q, err %q)\n' "$_rc" "${_out:0:100}" "${_err:0:120}"; }
# #166: spaces around a -c name do not change which columns exist (one markdown file).
_run bash -c "cd '$MF/h163' && ${SCRIPT/#.\//$PWD/} -d -t csv -c 'section, file_path' -Q 'code .func[name^=refresh]' one.md"
_out=${_out//$'\r'/}
[[ $_rc == 0 && $(head -n1 <<<"$_out") == section,file_path && $(grep -c . <<<"$_out") == 2 && $_err != *Error* ]] && { pass=$((pass+1)); echo '  ok   #166: -c with a space before file_path on one markdown file'; } ||
  { fail=$((fail+1)); printf '  FAIL #166: -c "section, file_path" on one .md (rc %s, out %q, err %q)\n' "$_rc" "${_out:0:100}" "${_err:0:120}"; }
# #167: -d -c file_path,... without -Q works on ONE markdown file as it does over several.
_run bash -c "cd '$MF/h163' && ${SCRIPT/#.\//$PWD/} -d -t csv -c file_path,section one.md"
_out=${_out//$'\r'/}
[[ $_rc == 0 && $(head -n1 <<<"$_out") == file_path,section && $(grep -c . <<<"$_out") -gt 2 && $_out == *one.md,* && $_err != *Error* ]] && { pass=$((pass+1)); echo '  ok   #167: -d -c file_path on one markdown file without -Q'; } ||
  { fail=$((fail+1)); printf '  FAIL #167: -d -c file_path on one .md, no -Q (rc %s, out %q, err %q)\n' "$_rc" "${_out:0:100}" "${_err:0:120}"; }
# #168: -t md and -t html over a glob are ONE table with one header, as csv and tsv are.
_run bash -c "cd '$MF/h163' && ${SCRIPT/#.\//$PWD/} -d -t md -c file_path,section -Q 'code .func[name^=refresh]' '*.md'"
[[ $_rc == 0 && $(grep -c 'file_path' <<<"$_out") == 1 && $_out == *one.md* && $_out == *zzz.md* ]] && { pass=$((pass+1)); echo '  ok   #168: -t md over a glob is one table, one header'; } ||
  { fail=$((fail+1)); printf '  FAIL #168: -t md over a glob (rc %s, out %q, err %q)\n' "$_rc" "${_out:0:200}" "${_err:0:120}"; }
_run bash -c "cd '$MF/h163' && ${SCRIPT/#.\//$PWD/} -d -t html -c file_path,section -Q 'code .func[name^=refresh]' '*.md'"
[[ $_rc == 0 && $(grep -c "<th>file_path" <<<"$_out") == 1 && $_out == *one.md* && $_out == *zzz.md* ]] && { pass=$((pass+1)); echo '  ok   #168: -t html over a glob is one header'; } ||
  { fail=$((fail+1)); printf '  FAIL #168: -t html over a glob (rc %s, out %q, err %q)\n' "$_rc" "${_out:0:200}" "${_err:0:120}"; }
# #185, #184: a -c name that is no column fails ONCE, before any FILE is read, and names the column and
# the valid ones (exit 64). `*,name` is checked too: a name after * that does not exist is an error.
printf 'def refresh_a():\n    pass\n' >"$MF/h163/a.py"; printf 'def refresh_b():\n    pass\n' >"$MF/h163/b.py"
_c185() { local n=$1 want=$2; shift 2
  _run "$@"
  [[ $_rc == 64 && $_err == *'no column "bogus"'* && $_err == *"$want"* && $(grep -c . <<<"$_err") == 1 ]] && { pass=$((pass+1)); echo "  ok   #185: $n"; } ||
    { fail=$((fail+1)); printf '  FAIL #185: %s (rc %s, err %q)\n' "$n" "$_rc" "${_err:0:200}"; }
}
_c185 'unknown -c on one document' element_type $DUCKEYE -d -c bogus "$MF/h163/one.md"
_c185 'unknown -c on a document glob with -Q' element_type bash -c "cd '$MF/h163' && ${SCRIPT/#.\//$PWD/} -d -c bogus -Q code '[oz]*.md'"
_c185 'unknown -c on a FILE list with -Q' element_type $DUCKEYE -d -c bogus -Q code "$MF/h163/one.md" "$MF/h163/zzz.md"
_c185 'unknown -c on a code block selection' start_line $DUCKEYE -d -c bogus -Q 'code .func' "$MF/h163/one.md"
_c185 'unknown -c on one code file' start_line $DUCKEYE -d -c bogus -Q '.func' "$MF/h163/a.py"
_c185 'unknown -c on a code glob' start_line bash -c "cd '$MF/h163' && ${SCRIPT/#.\//$PWD/} -d -c bogus -Q '.func' '*.py'"
_c185 'unknown name after * on a document' element_type $DUCKEYE -d -c '*,bogus' "$MF/h163/one.md"
_c185 'unknown name after * on code' start_line $DUCKEYE -d -c '*,bogus' -Q '.func' "$MF/h163/a.py"
_run $DUCKEYE -d -t csv -c file_path,name -Q 'code .func' "$MF/h163/one.md" "$MF/h163/zzz.md"
[[ $_rc == 0 && $_err != *'no column'* ]] && { pass=$((pass+1)); echo '  ok   #185: a valid -c still runs'; } ||
  { fail=$((fail+1)); printf '  FAIL #185: a valid -c (rc %s, err %q)\n' "$_rc" "${_err:0:200}"; }
# per-FILE buffering: the shell holds no FILE's whole output. -d -t csv and -d -t json over two FILEs peak near a one-FILE run,
# where each FILE's output once sat in a $(...) (4x the peak and 4x the time at 63 MB a FILE). The peak is the largest process.
if [[ -x /usr/bin/time ]] && command -v duckdb >/dev/null; then
  mkdir -p "$MF/m174"
  duckdb -no-agent -c "COPY (SELECT i AS id, md5(i::VARCHAR) AS h, repeat('x', 40) AS pad FROM range(0,300000) t(i)) TO '$MF/m174/a.csv' (HEADER)" >/dev/null 2>&1
  cp "$MF/m174/a.csv" "$MF/m174/b.csv"
  _peak() { DUCKEYE_JOBS=1 /usr/bin/time -f '%M' -o "$MF/m174/peak" "${SCRIPT/#.\//$PWD/}" "$@" >/dev/null 2>&1; cat "$MF/m174/peak"; }
  for _t in csv json; do
    _one=$(_peak -d -t $_t "$MF/m174/a.csv"); _two=$(_peak -d -t $_t "$MF/m174/a.csv" "$MF/m174/b.csv")
    [[ $_one =~ ^[0-9]+$ && $_two =~ ^[0-9]+$ ]] && (( _two * 2 < _one * 3 )) && { pass=$((pass+1)); echo "  ok   per-FILE buffering: -d -t $_t over two FILEs peaks near one FILE, not at the sum of the outputs"; } ||
      { fail=$((fail+1)); printf '  FAIL per-FILE buffering: -d -t %s over two FILEs, peak KB one %q two %q\n' "$_t" "$_one" "$_two"; }
  done
else skip=$((skip+1)); echo '  skip per-FILE buffering: needs /usr/bin/time and duckdb'; fi
# #173/#175: SIGINT and SIGTERM in the middle of a serial FILE list leave no duckeye-many.* file in TMPDIR, for the
# stderr file and for the per-FILE output file. The stub duckdb blocks, so duckeye waits inside its first child.
mkdir -p "$MF/sig/bin"
printf '#!/bin/sh\necho x >>"$SIG_LOG"\nexec sleep 30\n' >"$MF/sig/bin/duckdb"; chmod +x "$MF/sig/bin/duckdb"
for _s in TERM INT; do for _t in csv json; do
  _sd=$MF/sig/$_s-$_t; mkdir -p "$_sd/tmp"; : >"$_sd/log"
  env --default-signal=INT PATH="$MF/sig/bin:$PATH" SIG_LOG="$_sd/log" TMPDIR="$_sd/tmp" DUCKEYE_JOBS=1 \
    setsid $DUCKEYE -d -t $_t "$MF/a.md" "$MF/b.md" >"$_sd/out" 2>"$_sd/err" &
  _pid=$!
  for _i in $(seq 100); do (( $(ls "$_sd/tmp" | grep -c '^duckeye-many\.') >= 2 )) && [[ -s $_sd/log ]] && break; sleep 0.1; done
  _held=$(ls "$_sd/tmp" | grep -c '^duckeye-many\.')
  _pg=$(ps -o pgid= -p "$_pid" | tr -d ' ')
  kill -$_s -- "-$_pg" 2>/dev/null
  for _i in $(seq 50); do kill -0 "$_pid" 2>/dev/null || break; sleep 0.1; done
  wait "$_pid" 2>/dev/null; _left=$(ls "$_sd/tmp" | grep -c '^duckeye-many\.')
  kill -KILL -- "-$_pg" 2>/dev/null
  if (( _held >= 2 && _left == 0 )); then pass=$((pass+1)); printf '  ok   #175: SIG%s in a FILE list (-t %s) leaves no duckeye-many.* file\n' "$_s" "$_t"
  else fail=$((fail+1)); printf '  FAIL #175: SIG%s in a FILE list (-t %s): %s temp files held, %s left\n' "$_s" "$_t" "$_held" "$_left"; fi
done; done
# #175 F2: the json join drops the last byte of each FILE's output without GNU-only `head -c -1`, and the result is the
# same whether the child's output ends in a newline or not. The stub duckdb prints one fixed JSON array.
printf '#!/bin/sh\nprintf "[\\n{\\"a\\":1}\\n]%%s" "$STUB_END"\n' >"$MF/sig/bin/duckdb"; chmod +x "$MF/sig/bin/duckdb"
_ja=$(PATH="$MF/sig/bin:$PATH" STUB_END= DUCKEYE_JOBS=1 $DUCKEYE -d -t json "$MF/a.md" "$MF/b.md" 2>&1; echo rc=$?)
_jb=$(PATH="$MF/sig/bin:$PATH" STUB_END=$'\n' DUCKEYE_JOBS=1 $DUCKEYE -d -t json "$MF/a.md" "$MF/b.md" 2>&1; echo rc=$?)
_jw=$'[\n{"a":1}\n,\n\n{"a":1}\n]\nrc=0'
[[ $_ja == "$_jw" && $_jb == "$_jw" ]] && { pass=$((pass+1)); echo '  ok   #175: json over a FILE list is the same whether a child ends in a newline or not'; } ||
  { fail=$((fail+1)); printf '  FAIL #175: json join, no trailing newline %q, trailing newline %q\n' "${_ja:0:80}" "${_jb:0:80}"; }
# Follow-ups to #173/#175 (CISO, v0.30.0 screen): SIGINT and SIGTERM under -x in a serial FILE list leave no
# duckeye-many.* file either. -x adds a third file, the one that holds the rows read so far.
for _s in TERM INT; do
  _sd=$MF/sig/x-$_s; mkdir -p "$_sd/tmp"; : >"$_sd/log"
  printf '#!/bin/sh\necho x >>"$SIG_LOG"\nexec sleep 30\n' >"$MF/sig/bin/duckdb"; chmod +x "$MF/sig/bin/duckdb"
  env --default-signal=INT PATH="$MF/sig/bin:$PATH" SIG_LOG="$_sd/log" TMPDIR="$_sd/tmp" DUCKEYE_JOBS=1 \
    setsid $DUCKEYE -x -t csv "$MF/a.md" "$MF/b.md" >"$_sd/out" 2>"$_sd/err" &
  _pid=$!
  for _i in $(seq 100); do (( $(ls "$_sd/tmp" | grep -c '^duckeye-many\.') >= 3 )) && [[ -s $_sd/log ]] && break; sleep 0.1; done
  _held=$(ls "$_sd/tmp" | grep -c '^duckeye-many\.')
  _pg=$(ps -o pgid= -p "$_pid" | tr -d ' ')
  kill -$_s -- "-$_pg" 2>/dev/null
  for _i in $(seq 50); do kill -0 "$_pid" 2>/dev/null || break; sleep 0.1; done
  wait "$_pid" 2>/dev/null; _left=$(ls "$_sd/tmp" | grep -c '^duckeye-many\.')
  kill -KILL -- "-$_pg" 2>/dev/null
  if (( _held >= 3 && _left == 0 )); then pass=$((pass+1)); printf '  ok   SIG%s in a FILE list under -x leaves no duckeye-many.* file\n' "$_s"
  else fail=$((fail+1)); printf '  FAIL SIG%s in a FILE list under -x: %s temp files held, %s left\n' "$_s" "$_held" "$_left"; fi
done
# The parallel FILE list waits for a free slot without `wait -n` (bash 4.3). A BASH_ENV file makes `wait -n` fail as it does on
# bash 4.0 to 4.2, and a sleep shim counts the waits. The run must give the serial output, and it must have slept, not spun.
mkdir -p "$MF/wn/bin"; _real_sleep=$(command -v sleep)
printf '#!/bin/sh\necho s >>"$WN_LOG"\nexec %s "$@"\n' "$_real_sleep" >"$MF/wn/bin/sleep"; chmod +x "$MF/wn/bin/sleep"
printf 'wait() { if [[ ${1:-} == -n ]]; then return 2; fi; builtin wait "$@"; }\n' >"$MF/wn/env.sh"
: >"$MF/wn/log"
_ws=$(DUCKEYE_JOBS=1 $DUCKEYE -d -t csv -c file_path "$MF/a.md" "$MF/b.md" "$MF/a.md" "$MF/b.md" 2>&1; echo rc=$?)
_wp=$(BASH_ENV="$MF/wn/env.sh" WN_LOG="$MF/wn/log" PATH="$MF/wn/bin:$PATH" DUCKEYE_JOBS=2 $DUCKEYE -d -t csv -c file_path "$MF/a.md" "$MF/b.md" "$MF/a.md" "$MF/b.md" 2>&1; echo rc=$?)
[[ -n $_ws && $_wp == "$_ws" && $(wc -l <"$MF/wn/log") -ge 1 ]] && { pass=$((pass+1)); echo '  ok   a FILE list runs in parallel when `wait -n` is missing (bash before 4.3)'; } ||
  { fail=$((fail+1)); printf '  FAIL no wait -n: output equal %s, sleeps %s\n' "$([[ $_wp == "$_ws" ]] && echo yes || echo no)" "$(wc -l <"$MF/wn/log")"; }
# The html header cut works with a sed that has no `0,/re/` address (BSD sed): a shim sed fails on that address.
mkdir -p "$MF/bsd/bin"
printf '#!/bin/sh\nfor a in "$@"; do case $a in 0,*) echo "sed: bad address" >&2; exit 1;; esac; done\nexec %s "$@"\n' "$(command -v sed)" >"$MF/bsd/bin/sed"; chmod +x "$MF/bsd/bin/sed"
_hg=$(DUCKEYE_JOBS=1 $DUCKEYE -d -t html "$MF/a.md" "$MF/b.md" 2>&1; echo rc=$?)
_hb=$(PATH="$MF/bsd/bin:$PATH" DUCKEYE_JOBS=1 $DUCKEYE -d -t html "$MF/a.md" "$MF/b.md" 2>&1; echo rc=$?)
[[ $_hg == *'b.md'* && $_hb == "$_hg" ]] && { pass=$((pass+1)); echo '  ok   html over a FILE list is the same with a sed that has no 0,/re/ address'; } ||
  { fail=$((fail+1)); printf '  FAIL html join with a BSD-style sed: same as GNU %s, b.md rows in GNU run %s\n' "$([[ $_hb == "$_hg" ]] && echo yes || echo no)" "$([[ $_hg == *b.md* ]] && echo yes || echo no)"; }
# #122: -E over many FILEs puts file_path first.
printf '# T\n\n| a | b |\n|---|---|\n| 1 | 2 |\n' >"$MF/t1.md"; printf '# T\n\n| a | b |\n|---|---|\n| 3 | 4 |\n' >"$MF/t2.md"
printf '# T\n\n| a | c |\n|---|---|\n| 5 | 6 |\n' >"$MF/t3.md"
_run $DUCKEYE -E table:1 -t csv "$MF/t1.md" "$MF/t2.md"
[[ $_rc == 0 && $(head -n1 <<<"$_out") == file_path,a,b* && $(tail -n +2 <<<"$_out" | cut -d, -f1 | sort -u | wc -l) == 2 && $(grep -c . <<<"$_out") == 3 ]] && { pass=$((pass+1)); echo '  ok   #122: -E over a FILE list has file_path first, one header, one row per file'; } ||
  { fail=$((fail+1)); printf '  FAIL #122: -E over a list (rc %s, out %q, err %q)\n' "$_rc" "${_out:0:120}" "${_err:0:120}"; }
# #137: tables with other columns are joined by name, NULL where a FILE lacks a column (was: refused, exit 65).
_run $DUCKEYE -E table:1 -t csv "$MF/t1.md" "$MF/t3.md"; _out=${_out//$'\r'/}
[[ $_rc == 0 && $(head -n1 <<<"$_out") == file_path,a,b,c && $(grep -c . <<<"$_out") == 3 && $_out == *t1.md,1,2,NULL* && $_out == *t3.md,5,NULL,6* ]] && { pass=$((pass+1)); echo '  ok   #137: -E over tables with other columns joins them by name (csv)'; } ||
  { fail=$((fail+1)); printf '  FAIL #137: -E over unlike tables, csv (rc %s, out %q, err %q)\n' "$_rc" "${_out:0:120}" "${_err:0:160}"; }
for _t in tsv box md json; do
  _run $DUCKEYE -E table:1 -t $_t "$MF/t1.md" "$MF/t3.md"
  case $_t in json) _want='"b":null' _n=2 ;; *) _want=NULL _n=1 ;; esac
  [[ $_rc == 0 && $_out == *"$_want"* && $_out == *t1.md* && $_out == *t3.md* && $(grep -o 'file_path' <<<"$_out" | wc -l) == $_n ]] && { pass=$((pass+1)); echo "  ok   #137: -E over tables with other columns is one table ($_t)"; } ||
    { fail=$((fail+1)); printf '  FAIL #137: -E over unlike tables, %s (rc %s, out %q, err %q)\n' "$_t" "$_rc" "${_out:0:160}" "${_err:0:160}"; }
done
_run $DUCKEYE -x -t jsonl "$MF/t1.md" "$MF/t3.md"
[[ $_rc == 0 && $(grep -c . <<<"$_out") == 2 ]] && { pass=$((pass+1)); echo '  ok   #137: -x over unlike tables, jsonl'; } ||
  { fail=$((fail+1)); printf '  FAIL #137: -x over unlike tables, jsonl (rc %s, out %q)\n' "$_rc" "${_out:0:160}"; }
# #140: a column that is a number in one FILE and text in another keeps each cell's own text (was: JSON-typed, "n/a" printed as """n/a""").
printf '# T\n\n| id | v |\n|---|---|\n| 1 | 5 |\n' >"$MF/u1.md"; printf '# T\n\n| id | v |\n|---|---|\n| 2 | n/a |\n| 3 | 007 |\n' >"$MF/u2.md"
for _t in csv tsv md box; do
  _run $DUCKEYE -E table:1 -t $_t "$MF/u1.md" "$MF/u2.md"; _out=${_out//$'\r'/}
  [[ $_rc == 0 && $_out == *n/a* && $_out == *007* && $_out != *'"n/a"'* && $_out != *'"007"'* ]] && { pass=$((pass+1)); echo "  ok   #140: -E over a column of mixed types keeps each cell as is ($_t)"; } ||
    { fail=$((fail+1)); printf '  FAIL #140: -E over mixed-type column, %s (rc %s, out %q, err %q)\n' "$_t" "$_rc" "${_out:0:200}" "${_err:0:120}"; }
done
# #140: a column name with a quote survives the VARCHAR column list.
printf '# T\n\n| it'"'"'s | v |\n|---|---|\n| 1 | 5 |\n' >"$MF/q1.md"; printf '# T\n\n| it'"'"'s | v |\n|---|---|\n| x | n/a |\n' >"$MF/q2.md"
_run $DUCKEYE -E table:1 -t csv "$MF/q1.md" "$MF/q2.md"; _out=${_out//$'\r'/}
[[ $_rc == 0 && $_out == *"it's"* && $_out == *x,n/a* ]] && { pass=$((pass+1)); echo '  ok   #140: -E over a column named with a quote'; } ||
  { fail=$((fail+1)); printf '  FAIL #140: -E over a quoted column name (rc %s, out %q, err %q)\n' "$_rc" "${_out:0:200}" "${_err:0:120}"; }
no_leak '#122: -E on one FILE adds no file_path' 'file_path' $DUCKEYE -E table:1 -t csv "$MF/t1.md"

# --- -Q from a code block into its code (#112, "Part of") ----------------------------
# A descendant step from `code` continues into the block's code AST. Each grafted match is
# one row (-d): a `code` block holding the matched node's text, with the language and the
# node type as attributes. Not here: a context attribute (`code[language=bash] .call`)
# waits for sitting_duck#117, and a transcript has no `code` row to graft (installed
# quackie_stack 0.1.0: a Bash call is a list_item, role=definition), so -Q stays refused there.
# nlines NAME WANT CMD... -- stdout has exactly WANT non-empty lines. Skips without sitting_duck.
nlines() { local n=$1 want=$2 got; shift 2
  if [[ " $unavailable " == *" sitting_duck "* ]]; then skipping "$n" 'sitting_duck unavailable'; return; fi
  _run "$@"; got=$(printf '%s' "$_out" | grep -c .)
  if (( got == want )); then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  else fail=$((fail+1)); printf '  FAIL %s (want %s rows, got %s; rc %s; stderr %q)\n' "$n" "$want" "$got" "$_rc" "${_err:0:160}"; fi; }
cat >"$TMP/graft.md" <<'EOF'
# Doc

```bash
gh pr list
ls
gh issue view 1
```

```python
def f():
    return 1

def g():
    return 2
```

```rust
fn h() {}
```

```bash
ls
gh api x
```

```nolang
gh nothing
```

```
gh plain
```
EOF
nlines 'graft: code .call#gh finds every gh call in bash blocks' 3 $DUCKEYE -d -Q 'code .call#gh' "$TMP/graft.md"
nlines 'graft: code .func finds functions in python and rust blocks' 3 $DUCKEYE -d -Q 'code .func' "$TMP/graft.md"
gated sitting_duck has 'graft: a python function carries its language' '"language":"python"' $DUCKEYE -d -Q 'code .func' "$TMP/graft.md"
gated sitting_duck has 'graft: a rust function carries its language' '"language":"rust"' $DUCKEYE -d -Q 'code .func' "$TMP/graft.md"
# -d -Q on source code defaults to five columns; the full 28 are `-c '*'` away. A -c the
# caller gives wins. Rows grafted from a markdown fence keep their own shape. Each case
# reads the key list of the first JSON row, not a substring, so a dropped column is seen.
_keys() { python3 -c 'import sys,json; print(",".join(json.loads(sys.stdin.readline()).keys()))'; }
export -f _keys
gated sitting_duck ok 'q-columns: -d -Q on code defaults to five columns' bash -c \
  '[[ $("$@" | _keys) == file_path,name,type,start_line,end_line ]]' _ $DUCKEYE -d -Q '.func' "$TMP/test_code.py"
gated sitting_duck ok "q-columns: -c '*' keeps every column (28)" bash -c \
  '[[ $("$@" | _keys | tr , "\n" | wc -l) == 28 ]]' _ $DUCKEYE -d -Q '.func' -c '*' "$TMP/test_code.py"
gated sitting_duck ok "q-columns: -c '*,name' keeps every column once, as -c '*' does" bash -c \
  '[[ $("$@" | _keys) == $("${@/\*,name/*}" | _keys) && $("$@" | _keys | tr , "\n" | wc -l) == 28 ]]' _ $DUCKEYE -d -Q '.func' -c '*,name' "$TMP/test_code.py"
gated sitting_duck ok "q-columns: -Q -c '*,name' is not a Binder Error" bash -c \
  '[[ $("$@" 2>&1) != *"Binder Error"* ]]' _ $DUCKEYE -Q '.func' -c '*,name' "$TMP/test_code.py"
gated sitting_duck ok 'q-columns: a -c the caller gives wins' bash -c \
  '[[ $("$@" | _keys) == name ]]' _ $DUCKEYE -d -Q '.func' -c name "$TMP/test_code.py"
gated sitting_duck ok 'q-columns: -d -F on code defaults to five columns' bash -c \
  '[[ $("$@" | _keys) == file_path,name,type,start_line,end_line ]]' _ env DUCKEYE_MOCK_ASTCSS='.func#execute' $DUCKEYE -d -F 'the execute method' "$TMP/test_code.py"
gated sitting_duck has 'q-columns: a grafted markdown row keeps its own columns' 'element_order' $DUCKEYE -d -Q 'code .func' "$TMP/graft.md"
nlines 'graft: two blocks with ls give two distinct matches' 2 $DUCKEYE -d -Q 'code .call#ls' "$TMP/graft.md"
gated sitting_duck refuses1 'graft: a block with an unknown language matches nothing' $DUCKEYE -Q 'code .call#nothing' "$TMP/graft.md"
gated sitting_duck refuses1 'graft: a block with no language matches nothing' $DUCKEYE -Q 'code .call#plain' "$TMP/graft.md"
# A plain selector keeps its meaning: no step into code, the six blocks come out whole.
nlines 'graft: -Q code alone still returns the blocks' 6 $DUCKEYE -d -Q 'code' "$TMP/graft.md"
# #147: an attribute predicate on the code part of a `code ...` selector filters the grafted
# rows as it does on a source file; before, any [...] dropped every grafted match.
cat >"$TMP/graft147.md" <<'EOF2'
---
title: Pin Title
---

# Doc

```python
def alpha_load():
    return 1

def alpha_save():
    return 2

def beta_run():
    return 3
```
EOF2
nlines 'graft #147: code .func#NAME is one row'               1 $DUCKEYE -d -Q 'code .func#alpha_load' "$TMP/graft147.md"
nlines 'graft #147: code .func[name=NAME] is one row'         1 $DUCKEYE -d -Q 'code .func[name=alpha_load]' "$TMP/graft147.md"
nlines 'graft #147: code .func[name^=PREFIX] is both'         2 $DUCKEYE -d -Q 'code .func[name^=alpha]' "$TMP/graft147.md"
nlines 'graft #147: code .func[name*=PART] is one row'        1 $DUCKEYE -d -Q 'code .func[name*=_sa]' "$TMP/graft147.md"
nlines 'graft #147: code .func[name$=SUFFIX] is one row'      1 $DUCKEYE -d -Q 'code .func[name$=_run]' "$TMP/graft147.md"
# A document-block predicate (no code part) is unchanged.
has 'graft #147: a document-block predicate is unchanged' 'title: Pin Title' $DUCKEYE -Q 'metadata[role=frontmatter]' "$TMP/graft147.md"
# #183: a function found inside a code block has name, type and lines, so the column names of a
# code file work under `code ...`. The lines are the block's own (a block row has no document
# line). Without -c the columns are the block's, as before.
_run $DUCKEYE -d -t csv -c name,start_line,end_line -Q 'code .func[name^=alpha]' "$TMP/graft147.md"
_out=${_out//$'\r'/}
[[ $_rc == 0 && $_out == $'name,start_line,end_line\nalpha_load,1,2\nalpha_save,4,5' ]] && { pass=$((pass+1)); echo '  ok   #183: -c name,start_line,end_line on a function in a code block'; } ||
  { fail=$((fail+1)); printf '  FAIL #183: -c name,start_line,end_line (rc %s, out %q, err %q)\n' "$_rc" "${_out:0:120}" "${_err:0:120}"; }
_run $DUCKEYE -d -t csv -c file_path,name -Q 'code .func#beta_run' "$TMP/graft147.md" "$TMP/graft.md"
_out=${_out//$'\r'/}
[[ $_rc == 0 && $_out == *graft147.md,beta_run* && $(head -n1 <<<"$_out") == file_path,name ]] && { pass=$((pass+1)); echo '  ok   #183: -c file_path,name over two FILEs'; } ||
  { fail=$((fail+1)); printf '  FAIL #183: -c file_path,name over two FILEs (rc %s, out %q, err %q)\n' "$_rc" "${_out:0:120}" "${_err:0:120}"; }
_run $DUCKEYE -d -t csv -c '*,name' -Q 'code .func#beta_run' "$TMP/graft147.md"
_out=${_out//$'\r'/}
[[ $_rc == 0 && $(head -n1 <<<"$_out") == *,name,* && $_out == *beta_run* ]] && { pass=$((pass+1)); echo '  ok   #183: -c *,name keeps name once'; } ||
  { fail=$((fail+1)); printf '  FAIL #183: -c *,name (rc %s, out %q, err %q)\n' "$_rc" "${_out:0:120}" "${_err:0:120}"; }
_run $DUCKEYE -d -Q 'code .func#beta_run' "$TMP/graft147.md"
[[ $_rc == 0 && $_out == *beta_run* && $_out != *'"name"'* && $_out != *start_line* ]] && { pass=$((pass+1)); echo '  ok   #183: the default columns of a code-block selection are unchanged'; } ||
  { fail=$((fail+1)); printf '  FAIL #183: default columns (rc %s, out %q)\n' "$_rc" "${_out:0:160}"; }
# #135 (fixture of #112): a document -Q -d row has a section column, and an untagged code
# block (no language) grafts nothing and matches nothing, whatever its text: no guess of a
# language, so no false match on other-language text that is valid python.
cat >"$TMP/graft2.md" <<'EOF'
lead

# Top

intro

## Setup

```python
tagged_call(1)
```

```
untagged_call(2)
```

```
const v = wrong_call(3);
```

```
if (x) { js_call(4); }
```
EOF
sg() { local n=$1 want=$2; shift 2; gated sitting_duck same "$n" "$want" "$@"; }
sg 'section: a plain -Q code row carries the heading above it' $'code,Setup\ncode,Setup\ncode,Setup\ncode,Setup' \
    "$DUCKEYE -d -t csv -c element_type,section -Q 'code' '$TMP/graft2.md' | tail -n +2 | tr -d '\\r'"
sg 'section: a paragraph row carries its own heading' 'intro,Top' \
    "$DUCKEYE -d -t csv -c content,section -Q 'paragraph' '$TMP/graft2.md' | tail -n +2 | tr -d '\\r' | grep '^intro'"
sg 'section: a row above the first heading is NULL under -Q' 'lead,NULL' \
    "$DUCKEYE -d -t csv -c content,section -Q 'paragraph' '$TMP/graft2.md' | tail -n +2 | tr -d '\\r' | grep '^lead'"
sg 'section: a grafted row takes its block'"'"'s heading' 'tagged_call(1),Setup' \
    "$DUCKEYE -d -t csv -c content,section -Q 'code .call#tagged_call' '$TMP/graft2.md' | tail -n +2 | tr -d '\\r'"
sg 'section: -Q on an html heading with inline markup gives its text' 'f(2),Two b' \
    "$DUCKEYE -d -t csv -c content,section -Q 'code .call#f' '$SC/i.html' | tail -n +2 | tr -d '\\r' | grep f.2"
sg 'section: -Q, nested inline parts join in document order' 'p2,A b c d' \
    "$DUCKEYE -d -t csv -c content,section -Q 'paragraph' '$SC/n.html' | tail -n +2 | tr -d '\\r' | grep '^p2'"
sg 'section: -Q, a heading with no text at all gives an empty section (as before)' 'p2,' \
    "$DUCKEYE -d -t csv -c content,section -Q 'paragraph' '$SC/e.html' | tail -n +2 | tr -d '\\r' | grep '^p2'"
gated sitting_duck refuses1 'graft: an untagged block of valid python text grafts nothing (no guess)' $DUCKEYE -Q 'code .call#untagged_call' "$TMP/graft2.md"
gated sitting_duck refuses1 'graft: an untagged block python cannot parse grafts nothing' $DUCKEYE -Q 'code .call#js_call' "$TMP/graft2.md"
gated sitting_duck refuses1 'graft: an untagged JS block is not read as python (no false match)' $DUCKEYE -Q 'code .call#wrong_call' "$TMP/graft2.md"
# -Q heading must not parse code. 150 python blocks of 80 functions each cost seconds to
# parse; the heading query is timed against the code query on the same file, and the code
# query must find all 12000 functions (so the comparison is not against an empty answer).
# Measured with 40 functions: heading 4.0 s, code .func 10.7 s.
python3 - "$TMP/many.md" <<'PY'
import sys
b = "\n".join("def f%d(x):\n    return x + %d\n" % (i, i) for i in range(80))
open(sys.argv[1], "w").write("# T\n\n" + "\n".join("```python\n%s```\n" % b for _ in range(150)))
PY
t_of() { local a b; a=$(date +%s%N); "$@" >/dev/null 2>&1; b=$(date +%s%N); echo $(( (b - a) / 1000000 )); }
if [[ " $unavailable " == *" sitting_duck "* ]]; then skipping 'graft: -Q heading parses no code block' 'sitting_duck unavailable'
else
  t_head=$(t_of $DUCKEYE -d -Q heading "$TMP/many.md"); t_code=$(t_of $DUCKEYE -d -Q 'code .func' "$TMP/many.md")
  n_code=$($DUCKEYE -d -Q 'code .func' "$TMP/many.md" 2>/dev/null | grep -c .)
  if (( n_code == 12000 && t_head * 2 < t_code )); then pass=$((pass+1)); printf '  ok   graft: -Q heading parses no code block\n'
  else fail=$((fail+1)); printf '  FAIL graft: -Q heading parses no code block (heading %s ms, code .func %s ms, %s rows)\n' "$t_head" "$t_code" "$n_code"; fi
fi
# The guard stays: a context attribute is refused until sitting_duck#117.
gated sitting_duck refuses64 'graft: a context attribute is still refused' 'sitting_duck#117' $DUCKEYE -Q 'code[language=bash] .call' "$TMP/graft.md"

# #126: -Q over several code FILEs names each match's file; one FILE prints as before.
printf 'def a():\n    print(1)\n' >"$MF/x.py"; printf 'def b():\n    print(2)\n' >"$MF/y.py"
for _sp in "$MF/x.py $MF/y.py" "'$MF/*.py'"; do
  for _t in text md; do
    _run bash -c "cd '$MF' && ${SCRIPT/#.\//$PWD/} -n -t $_t -Q '.call#print' ${_sp//$MF\//}"
    [[ $_rc == 0 && $_out == *x.py*print\(1\)*y.py*print\(2\)* ]] && { pass=$((pass+1)); echo "  ok   #126: -Q -t $_t over several FILEs names each file (${_sp//$MF\//})"; } ||
      { fail=$((fail+1)); printf '  FAIL #126: -Q -t %s over %s (rc %s, out %q)\n' "$_t" "$_sp" "$_rc" "${_out:0:160}"; }
  done
done
no_leak '#126: -Q on one FILE adds no file name' 'x.py' $DUCKEYE -n -Q '.call#print' "$MF/x.py"

# sitting_duck#160: ast_select_from takes ~1 s to plan, almost all of it the optimizer. duckeye
# turns three rules off around the call and must turn them back on after it, or every later
# statement in the session runs unoptimised. Check the setting AFTER the call, not just that
# the text exists, and that every call site is bracketed.
eval "$(grep -E '^SELOPT_(OFF|ON)=' "$SCRIPT")"
_sel="LOAD sitting_duck; CREATE TEMP TABLE __t AS SELECT * FROM read_ast('$MF/x.py');
${SELOPT_OFF:-}SELECT current_setting('disabled_optimizers') AS during; SELECT count(*) FROM ast_select_from('__t', '.func'); ${SELOPT_ON:-}SELECT current_setting('disabled_optimizers') AS after;"
_run duckdb -noheader -list -c "$_sel"
gated sitting_duck ok '#160: optimizer rules are off during the call and on again after it' bash -c \
  '[[ $1 == *join_order* && $1 == *$'"'"'\n'"'"'* ]] && [[ $(printf %s "$1" | tail -n 1) != *join_order* ]] && [[ $(printf %s "$1" | tail -n 1) != *projection_pullup* ]] && [[ $(printf %s "$1" | tail -n 1) != *cte_inlining* ]]' _ "$_out"
# selopt_balanced FILE: walk FILE's code lines in order. Every ast_select_from call must have an
# open SELOPT_OFF before it and no other OFF between, and every OFF must close with a SELOPT_ON
# after the call. A site that loses its ON, or whose ON moves away, fails here. A count of ONs
# and OFFs cannot see that: a moved ON keeps the counts equal.
selopt_balanced() { awk '
  /^[[:space:]]*#/ { next }
  { l = $0
    while (match(l, /\$\{SELOPT_OFF\}|\$\{SELOPT_ON\}|FROM ast_select_from\(/)) {
      t = substr(l, RSTART, RLENGTH); l = substr(l, RSTART + RLENGTH)
      if (t == "${SELOPT_OFF}") { if (st) bad = 1; st = 1; seen = 0 }
      else if (t == "${SELOPT_ON}") { if (!st || !seen) bad = 1; st = 0 }
      else { if (!st) bad = 1; seen = 1; calls++ }
    } }
  END { exit (bad || st || !calls) }' "$1"; }
export -f selopt_balanced
ok '#160: every ast_select_from call sits between its own SELOPT_OFF and SELOPT_ON' selopt_balanced "$SCRIPT"
# The same check must fail on a copy where one ON is gone, one is moved past the next OFF, and
# one OFF is gone: each mutant keeps a plausible count.
_mut="$TMP/selopt_mut.sh"
for _n in 1 2 3 4; do
  awk -v n="$_n" '{ while (match($0, /\$\{SELOPT_ON\}/)) { k++; if (k == n) { $0 = substr($0, 1, RSTART-1) substr($0, RSTART+RLENGTH); } else break } print }' "$SCRIPT" >"$_mut"
  ok "#160: a script that loses RESET at site $_n is caught" bash -c '! selopt_balanced "$1"' _ "$_mut"
done
# A user's own `SET disabled_optimizers` (a .duckdbrc line) must survive the call: RESET would
# drop it, so duckeye restores the value the session had. The HOME here is private.
mkdir -p "$TMP/rchome"
printf "SET disabled_optimizers = 'expression_rewriter';\n" >"$TMP/rchome/.duckdbrc"
ln -sfn "$HOME/.duckdb" "$TMP/rchome/.duckdb"
_sel2="LOAD sitting_duck; CREATE TEMP TABLE __t AS SELECT * FROM read_ast('$MF/x.py');
${SELOPT_OFF:-}SELECT count(*) FROM ast_select_from('__t', '.func'); ${SELOPT_ON:-}SELECT current_setting('disabled_optimizers') AS after;"
_run env HOME="$TMP/rchome" duckdb -no-agent -noheader -list -c "$_sel2"
gated sitting_duck ok '#160: a user SET disabled_optimizers survives the call' bash -c \
  '[[ $(printf %s "$1" | tail -n 1) == expression_rewriter ]]' _ "$_out"

printf '\n%d passed, %d failed, %d skipped' "$pass" "$fail" "$skip"
if (( known )); then
  printf ', %d known-broken upstream' "$known"
  sep=' ('
  for i in "${!known_causes[@]}"; do
    printf '%s%d %s' "$sep" "${known_counts[i]}" "${known_causes[i]}"
    sep=', '
  done
  printf ')'
fi
(( fixed )) && printf ', %d NOW FIXED (remove guards)' "$fixed"
printf '\n'
[[ -e $SUITE_BUG ]] && { printf 'SUITE BUG: an undefined helper was called -- assertions were skipped\n'; exit 1; }
(( fail == 0 ))
