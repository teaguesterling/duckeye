#!/usr/bin/env bash
# duckeye integration suite.
#
# Distinct from test.sh on purpose. test.sh is fast unit coverage over behaviour
# duckeye itself implements -- arg parsing, span arithmetic, output formats, error
# paths -- and it generates small purpose-built fixtures for each case.
#
# This suite asserts ONE property that no unit test can: take a single canonical
# document, encode it into every format duckeye claims to support, and confirm the
# same content comes back out of every dispatch path. It is the test that fails when
# a reader extension changes behaviour, when a format stops routing, or when pandoc
# is absent -- none of which duckeye's own code can cause or detect.
#
# It is slower and needs more of the world installed (pandoc, the community
# extensions), which is exactly why it is a separate file: ./test.sh must stay
# runnable and fast on a machine with nothing set up.
#
#   ./integration.sh                 # everything available
#   DUCKEYE=path ./integration.sh    # test a different build
#   DUCKEYE_TEST_ZIM=archive.zim ./integration.sh   # a different archive (default: fixtures/test.zim)
#
# ASSERTIONS READ STDOUT ONLY. duck_block_utils prints a deprecation notice to
# stderr for pandoc_ast_to_blocks, and an early draft of this file merged the
# streams and reported it as a corrupted table of contents. The notice is correctly
# on stderr; the harness was wrong. Anything checking output must say which stream.

set -uo pipefail
cd "$(dirname "$0")" || exit 1
DUCKEYE=${DUCKEYE:-./duckeye}
[[ -x $DUCKEYE ]] || { echo "no duckeye at $DUCKEYE" >&2; exit 2; }

TMP=$(mktemp -d) || exit 1
trap 'rm -rf "$TMP"' EXIT
pass=0; fail=0; skip=0

# Extensions the community registry does not build for the DuckDB running this suite.
# PROBED rather than hard-coded, so the assertions return by themselves when the
# registry publishes. On DuckDB 1.5.6: sitting_duck (-Q and every code AST) and toml.
unavailable=
for _e in sitting_duck toml; do
  duckdb -c "LOAD $_e;" >/dev/null 2>&1 || unavailable="$unavailable $_e"
done
if [[ -n $unavailable ]]; then
  printf 'note: unavailable on %s:%s\n' "$(duckdb -version | awk '{print $1}')" "$unavailable"
  printf '      assertions that fail ONLY for that reason are skipped, not passed\n'
fi
# missing_ext OUTPUT -> names the unavailable extension the output blames, else fails.
# Matched on DuckDB's own IO Error text so a real failure mentioning the extension still
# fails. An assertion that could not run is a skip; scoring it a pass is vacuous green.
missing_ext() {
  local e
  for e in $unavailable; do
    case $1 in *"$e.duckdb_extension\" not found"*|*"Extension \"$e\" not found"*) printf '%s' "$e"; return 0 ;; esac
  done
  return 1
}
# stdout and stderr captured SEPARATELY: classification needs stderr, while has/no_leak
# must keep asserting on stdout alone (see the header note on not merging them).
_run() { _out=$("$@" 2>"$TMP/.stderr" </dev/null); _rc=$?; _err=$(cat "$TMP/.stderr"); }

ok()   { local n=$1 m; shift
  _run "$@"
  if (( _rc == 0 )); then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  elif m=$(missing_ext "$_err$_out"); then skipping "$n" "$m unavailable"
  else fail=$((fail+1)); printf '  FAIL %s\n' "$n"; fi; }
# has NAME PATTERN CMD... -- PATTERN must appear on STDOUT. stderr is discarded, not
# merged: see the header note.
has()  { local n=$1 pat=$2 m; shift 2
  _run "$@"
  if [[ $_out == *"$pat"* ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  elif m=$(missing_ext "$_err$_out"); then skipping "$n" "$m unavailable"
  else fail=$((fail+1)); printf '  FAIL %s (no %q on stdout)\n' "$n" "$pat"; fi; }
no_out() { local n=$1 m; shift
  _run "$@"
  if [[ -n ${_out//[[:space:]]/} ]]; then pass=$((pass+1)); printf '  ok   %s\n' "$n"
  elif m=$(missing_ext "$_err$_out"); then skipping "$n" "$m unavailable"
  else fail=$((fail+1)); printf '  FAIL %s (empty stdout)\n' "$n"; fi; }
# no_leak NAME PATTERN CMD... -- PATTERN must NOT appear on stdout. Asserting an
# absence is the only way to catch a flag that is silently ignored, since output that
# is too BROAD still contains everything a `has` looks for. An absence proves nothing
# when the command never ran, so a missing extension skips rather than passes.
no_leak() { local n=$1 pat=$2 m; shift 2
  _run "$@"
  local out; out=$(printf '%s' "$_out" | sed $'s/\x1b\\[[0-9;]*m//g')
  if [[ $out == *"$pat"* ]]; then fail=$((fail+1)); printf '  FAIL %s (leaked %q)\n' "$n" "$pat"
  elif m=$(missing_ext "$_err$_out"); then skipping "$n" "$m unavailable (absence would be vacuous)"
  else pass=$((pass+1)); printf '  ok   %s\n' "$n"; fi; }
skipping() { skip=$((skip+1)); printf '  skip %s (%s)\n' "$1" "$2"; }

# no NAME CMD... -- CMD must exit non-zero. A missing extension also exits non-zero, so
# that case SKIPS: passing there would credit duckeye for an artifact that is absent.
no() { local n=$1 m; shift
  _run "$@"
  if (( _rc == 0 )); then fail=$((fail+1)); printf '  FAIL %s (expected nonzero)\n' "$n"
  elif m=$(missing_ext "$_err$_out"); then skipping "$n" "$m unavailable (exit status would be vacuous)"
  else pass=$((pass+1)); printf '  ok   %s\n' "$n"; fi; }
# pdf has no loadable build on every DuckDB. The same check as test.sh, copied because
# test.sh runs its cases at top level and cannot be sourced: a case that needs pdf is
# skipped ONLY when this LOAD fails -- never because the case failed.
ddb_ver=$(duckdb -version | awk '{print $1}')
absent=
duckdb -c 'LOAD pdf;' >/dev/null 2>&1 || absent="$absent pdf"
lacks() { [[ " $absent " == *" $1 "* ]]; }
# needs EXT HELPER NAME ARGS... -- run HELPER only while EXT loads, else skip by name.
needs() { local e=$1; shift
  if lacks "$e"; then skipping "$2" "$e: LOAD fails on $ddb_ver"; else "$@"; fi; }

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

# ---------------------------------------------------------------- the canonical doc
# One document, one distinctive word. CANARY must not appear in any format's own
# boilerplate -- 'pumpernickel' is chosen because no converter emits it, so finding
# it proves it travelled from the source rather than from a template.
CANARY=pumpernickel
cat >"$TMP/src.md" <<'MD'
# Integration Canary

The word pumpernickel survives conversion.

## Second Section

More prose here.

- quincunx item
- second item
MD

# pandoc is REQUIRED, not optional: format coverage is the whole point of this file,
# and a missing converter must not read as success. `command -v` is insufficient --
# measured, a pandoc stub that exits 1 satisfies it and then every conversion lands in
# the skip branch, giving "16 passed, 0 failed, 14 skipped" and an exit code of 0. The
# check therefore CONVERTS something and looks at the result.
pandoc_works=
if command -v pandoc >/dev/null && pandoc "$TMP/src.md" -t html -o "$TMP/.probe.html" 2>/dev/null \
   && [[ -s $TMP/.probe.html ]]; then pandoc_works=1; fi
if [[ -z $pandoc_works ]]; then
  if [[ -n ${DUCKEYE_INTEGRATION_ALLOW_SKIP:-} ]]; then
    skipping 'ALL document formats' 'pandoc missing or non-functional (allowed by env)'
  else
    fail=$((fail+1))
    printf '  FAIL pandoc is missing or non-functional -- document coverage cannot run\n'
    printf '       set DUCKEYE_INTEGRATION_ALLOW_SKIP=1 to downgrade this to a skip\n'
  fi
fi

echo 'document formats (one source, every encoding)'
if [[ -n $pandoc_works ]]; then
  # writer:extension. duckeye routes these through pandoc(1), except md/html which
  # go to the markdown and webbed extensions -- both are covered so a regression in
  # either path shows up here.
  for spec in docx:docx odt:odt epub:epub rst:rst org:org latex:tex \
              ipynb:ipynb rtf:rtf textile:textile mediawiki:mediawiki \
              html:html markdown:md json:json; do
    w=${spec%%:*}; ext=${spec##*:}
    if pandoc "$TMP/src.md" -t "$w" -o "$TMP/canary.$ext" 2>/dev/null; then
      has ".$ext renders"          "$CANARY"            $DUCKEYE "$TMP/canary.$ext"
      has ".$ext toc"              'Integration Canary' $DUCKEYE -T "$TMP/canary.$ext"
      has ".$ext section"          'More prose'         $DUCKEYE -S 'Second' "$TMP/canary.$ext"
      # The deprecated duck_block_utils converter announced itself on stderr for every
      # pandoc-routed format. Asserting per-format is what proves the reader moved.
      no_leak ".$ext no deprecated converter" 'pandoc_ast_to_blocks is DEPRECATED' \
          bash -c "$DUCKEYE -T '$TMP/canary.$ext' 2>&1"
      # Readers disagree on where a list item's text lives: the markdown reader puts
      # it in a child paragraph, the docx reader puts it on the list_item itself. A
      # bare list_item is not representable in the Pandoc AST, so the docx shape used
      # to convert to "blocks":[] and -t md printed NOTHING while -Q li alone worked.
      # Asserting across every reader is what catches a shape like that.
      # rtf is exempt, and the reason is the format, not duckeye: pandoc's RTF
      # WRITER flattens a list into bullet-prefixed paragraphs, so canary.rtf holds
      # no list structure to select. Measured -- its blocks are six paragraphs and
      # headings, zero list_item. `-Q li` finding nothing there is correct.
      if [[ $ext == rtf ]]; then
        skipping ".$ext -Q li" "pandoc's rtf writer flattens lists to paragraphs"
      else
        has ".$ext -Q li survives -t md" 'quincunx' $DUCKEYE -Q 'li' -t md "$TMP/canary.$ext"
      fi
      # -Q must actually NARROW. It was silently ignored on every pandoc-routed
      # format (.rst .ipynb .man) because the guard excluded any $doc containing
      # "ast_to_blocks" -- meant for sitting_duck's ast_to_blocks_from, but
      # pandoc_ast_to_blocks contains it too. Measured: `-Q code doc.rst` rendered
      # the WHOLE document. A silent ignore passes any test that only greps for
      # content, so this asserts what must be ABSENT.
      no_leak ".$ext -Q h2 excludes body prose" 'pumpernickel' \
          $DUCKEYE -Q 'h2' -t text "$TMP/canary.$ext"
    else
      skipping ".$ext" "pandoc cannot write $w here"
    fi
  done
fi

echo 'pdf'
# The PDF literal is lifted from test.sh rather than generated: pandoc's PDF writer
# needs a LaTeX toolchain, which is a heavier dependency than this suite should add.
python3 - "$TMP/d.pdf" <<'PY'
import re, sys
src = open('test.sh').read()
m = re.search(r"(pdf\s*=\s*b'''.*?''')", src, re.S)
ns = {}
exec(m.group(1), ns)
open(sys.argv[1], 'wb').write(ns['pdf'])
PY
if [[ -s $TMP/d.pdf ]]; then
  needs pdf has 'pdf renders'        'First PDF Page'  $DUCKEYE "$TMP/d.pdf"
  needs pdf has 'pdf page marker'    'page 1'          $DUCKEYE "$TMP/d.pdf"
  needs pdf has 'pdf page range'     'Second PDF Page' $DUCKEYE -P 2 "$TMP/d.pdf"
else
  skipping 'pdf' 'could not extract the fixture from test.sh'
fi

echo 'data formats'
duckdb -c "COPY (SELECT 1 AS id, '$CANARY' AS word) TO '$TMP/d.parquet';
           COPY (SELECT 1 AS id, '$CANARY' AS word) TO '$TMP/d.csv';
           COPY (SELECT 1 AS id, '$CANARY' AS word) TO '$TMP/d.json';" >/dev/null 2>&1
printf 'word: %s\n' "$CANARY" > "$TMP/d.yaml"
printf 'word = "%s"\n' "$CANARY" > "$TMP/d.toml"
for ext in parquet csv json yaml toml; do
  has "-d $ext" "$CANARY" $DUCKEYE -d "$TMP/d.$ext"
done
if command -v zip >/dev/null; then
  (cd "$TMP" && zip -q z.zip d.csv)
  has '-d zip lists members' 'd.csv' $DUCKEYE -d "$TMP/z.zip"
else
  skipping 'zip' 'zip not installed'
fi

echo 'source code (sitting_duck)'
printf 'def %s(x):\n    return x\n' "$CANARY" > "$TMP/c.py"
printf '#!/usr/bin/env bash\n%s() { :; }\n' "$CANARY" > "$TMP/c.sh"
for f in c.py c.sh; do
  has "$f renders"  "$CANARY" $DUCKEYE "$TMP/$f"
  has "$f as data"  "$CANARY" $DUCKEYE -d "$TMP/$f"
done
# -Q addresses the AST by CSS selector; it is the one verb with no document analogue.
has 'python -Q selector' "$CANARY" $DUCKEYE -Q 'function_definition' "$TMP/c.py"

echo 'README -Q examples (experimental document selectors)'
# The README publishes six -Q examples with their exact output. Examples in a README
# rot silently, so each one runs here against the same fixture the README describes,
# built into BOTH a .md and a .docx -- the two readers that disagree on list shape.
if [[ -n $pandoc_works ]]; then
  cat >"$TMP/guide.md" <<'GMD'
# Field Guide

Intro prose with a [link](https://example.com) inside.

## Installation

Run the installer:

```sh
curl -sL example.com/i.sh | sh
```

- macOS supported
- Linux supported

## Usage

More prose here.

> A quoted warning.

### Advanced

```python
print("nested code")
```
GMD
  pandoc "$TMP/guide.md" -t docx -o "$TMP/guide.docx" 2>/dev/null
  has 'README 1: docx -Q h2 -t md'        '## Installation' \
      $DUCKEYE -Q 'h2' -t md "$TMP/guide.docx"
  has 'README 2: attribute predicate'     '### Advanced' \
      $DUCKEYE -Q 'heading[heading_level=3]' -t md "$TMP/guide.docx"
  has 'README 3: every code block'        'print("nested code")' \
      $DUCKEYE -Q 'code' -t text "$TMP/guide.md"
  # The claim is that a matched li keeps its <ul>, not the li's attributes. Teague
  # ruled 2026-11-23 that the check accepts an li with any class: panduck's .docx
  # reader keeps pandoc's "Compact" paragraph style as class="compact" (MEASURED on
  # panduck v0.12.0), while .md gives a bare <li>. So the attributes are stripped first.
  has 'README 4: li carries its list'     '<ul><li>macOS supported</li>' \
      bash -c "$DUCKEYE -Q 'li' -t html '$TMP/guide.docx' | sed -E 's/<li [^>]*>/<li>/g'"
  has 'README 5: descendant combinator'   'macOS supported' \
      $DUCKEYE -Q 'list li' -t md "$TMP/guide.md"
  ok  'README 6: -t md -o FILE'           bash -c \
      "$DUCKEYE -Q 'blockquote' -t md -o '$TMP/warning.md' '$TMP/guide.docx' \
       && grep -q 'A quoted warning' '$TMP/warning.md'"
  # The alias is exactly shorthand for the attribute form -- if these ever diverge
  # the README's claim that they are the same query is false.
  ok  'README: h3 == heading[heading_level=3]' bash -c \
      "diff <($DUCKEYE -Q 'h3' -t md '$TMP/guide.docx') \
            <($DUCKEYE -Q 'heading[heading_level=3]' -t md '$TMP/guide.docx')"

  # Examples 7-12: the more involved queries. A heading does NOT contain the prose
  # after it -- both sit at level 1 -- so "under a heading" is a SPAN (-S), not a
  # descendant selector. These pin that distinction and the pipe that composes them.
  mkdir -p "$TMP/tree/sub"
  printf '# Alpha Doc\n\n## Setup Notes\n\n```python\nsetup_a()\n```\n' >"$TMP/tree/a.md"
  printf '# Beta Doc\n\n## Setup Details\n\n```python\nsetup_b()\n```\n' >"$TMP/tree/sub/b.md"
  has 'README 7: -S phrase carries the body' 'curl -sL' \
      $DUCKEYE -S 'Install' -t text "$TMP/guide.md"
  has 'README 8: -S across a glob'  'setup_b()' \
      $DUCKEYE -S 'Setup' -t md "$TMP/tree/**/*.md"
  has 'README 9: #name exact match' 'Installation' \
      $DUCKEYE -Q 'heading#Installation' -t text "$TMP/guide.md"
  # ...and neither key is matched LOOSELY, which is the part that distinguishes `#`
  # from -S: a prefix and a different casing both still exit 1.
  #
  # This replaces an assertion that required `heading#installation` to exit 1, as a
  # proxy for "not case-insensitive". The proxy no longer holds: `#` matches the text
  # OR the id (#23), and markdown makes a heading's slug id the lowercased, hyphenated
  # text, so #installation now matches the ID, exactly. README example 9 says so.
  # What survives is pinned below, including positively.
  no  'README 9: #name takes no prefix'    $DUCKEYE -Q 'heading#install' -t text "$TMP/guide.md"
  no  'README 9: #name takes no case fold' $DUCKEYE -Q 'heading#INSTALLATION' -t text "$TMP/guide.md"
  has 'README 9: #name reaches a slug id'  'Field Guide' \
      $DUCKEYE -Q 'heading#field-guide' -t text "$TMP/guide.md"
  has 'README 10: -S then -Q in one command' 'curl -sL' \
      $DUCKEYE -S 'Install' -Q 'code' -t text "$TMP/guide.md"
  ok  'README 10: -S piped into -Q still works' bash -c \
      "$DUCKEYE -S 'Install' -t md '$TMP/guide.md' \
       | $DUCKEYE -Q 'code' -t text -f md - | grep -q 'curl -sL'"
  has 'README 13: -S then -Q h3'  'Advanced' \
      $DUCKEYE -S 'Usage' -Q 'h3' -t text "$TMP/guide.md"
  has 'README 14: -S then -Q across a tree' 'setup_b()' \
      $DUCKEYE -S 'Setup' -Q 'code' -t md "$TMP/tree/**/*.md"
  # README 15 claims the scoping is real: the SAME selector that finds the link
  # document-wide must find nothing once confined to a section without it. If this
  # ever passes, -Q stopped being scoped by -S and example 15 became a lie.
  has 'README 15: -Q a finds the link'   '<a href' $DUCKEYE -Q 'a' -t html "$TMP/guide.md"
  no  'README 15: -S scopes that away' \
      $DUCKEYE -S 'Install' -Q 'a' -t html "$TMP/guide.md"
  has 'README 11: typed select across tree' 'setup_a()' \
      $DUCKEYE -Q 'code[language=python]' -t text "$TMP/tree/**/*.md"
  has 'README 12: -s innermost section' 'Run the installer' \
      $DUCKEYE -s 'installer' -t text "$TMP/guide.md"
  # Child vs descendant differ as in CSS; both must keep working.
  has 'README: child combinator'      'macOS supported' \
      $DUCKEYE -Q 'list > list_item' -t md "$TMP/guide.md"
  has 'README: descendant combinator' 'macOS supported' \
      $DUCKEYE -Q 'list li' -t md "$TMP/guide.md"
else
  skipping 'README -Q examples' 'pandoc missing or non-functional'
fi

echo 'schemes'
# git:// resolves against the repo containing the cwd, so this must run from the
# checkout -- the suite cds there at the top.
no_out 'git:// toc'      $DUCKEYE -T 'git://README.md@HEAD'
has    'git:// section'  'Install'  $DUCKEYE -S Install 'git://README.md@HEAD'
# Default to the vendored archive; this used to skip unless DUCKEYE_TEST_ZIM was set.
: "${DUCKEYE_TEST_ZIM:=fixtures/test.zim}"
if [[ -n ${DUCKEYE_TEST_ZIM:-} && -f ${DUCKEYE_TEST_ZIM:-} ]]; then
  no_out 'zim toc' $DUCKEYE -T "$DUCKEYE_TEST_ZIM"
else
  skipping 'zim' 'set DUCKEYE_TEST_ZIM to an archive'
fi

echo 'cross-format invariants'
# The property this suite exists for: the same content, through every path, is still
# the same content. A per-format render test can pass while the formats disagree
# about what the document SAYS; this compares them to each other.
if [[ -n $pandoc_works ]]; then
  for ext in html rst org textile mediawiki docx odt epub rtf tex ipynb; do
    [[ -f $TMP/canary.$ext ]] || continue
    got=$($DUCKEYE -t text "$TMP/canary.$ext" 2>/dev/null | tr -s '[:space:]' ' ' | sed 's/^ //;s/ $//')
    # Converters legitimately differ in punctuation and emphasis markers, so compare
    # the words that carry meaning rather than demanding byte equality -- a stricter
    # check would fail on rtf's escaping and teach everyone to ignore this test.
    if [[ $got == *"$CANARY"* && $got == *"Second Section"* && $got == *"More prose here"* ]]; then
      pass=$((pass+1)); printf '  ok   .%s carries the same prose as .md\n' "$ext"
    else
      fail=$((fail+1)); printf '  FAIL .%s lost content vs .md\n' "$ext"
    fi
  done
fi

echo 'pre-parsed fixture drift (panduck)'
# panduck maintains pre-parsed documents as parquet plus a manifest recording, per
# fixture, the source sha256 and the READER EXTENSION VERSION that produced the blocks.
# duckeye parses the same sources through the same extensions, so the fixtures are a
# drift detector: if duckeye's live blocks stop matching, either a reader changed
# under us or duckeye's pipeline did.
#
# Three outcomes, not two -- taken from panduck's own comparator semantics:
#   versions match + blocks differ   REGRESSION. something broke.
#   versions differ + blocks differ  EXPECTED DRIFT. regenerate deliberately.
#   versions differ + blocks same    POSITIVE EVIDENCE. the upgrade was benign, and
#                                    saying so out loud is cheap.
PF=${DUCKEYE_PANDUCK_FIXTURES:-}
if [[ -z $PF ]]; then
  skipping 'panduck fixtures' 'set DUCKEYE_PANDUCK_FIXTURES to a checkout of test/fixtures'
elif [[ ! -f $PF/parsed/manifest.csv ]]; then
  skipping 'panduck fixtures' "no parsed/manifest.csv under $PF"
else
  # installed reader versions, for the version-match arm
  inst=$(duckdb -noheader -list -c "SELECT extension_name||'='||extension_version FROM duckdb_extensions() WHERE extension_name IN ('markdown','webbed','pdf') AND installed;" 2>/dev/null | paste -sd' ')
  # panduck's own version. Every fixture is read through read_panduck_doc, so panduck
  # code is in the path for all of them -- two_pages_pdf most visibly, whose heading
  # levels come from a dense_rank() over font_size in panduck rather than from the
  # pdf extension. So a panduck change can move a fixture while every SIBLING version
  # stays identical, and a verdict that ignores panduck blames the sibling by
  # elimination.
  #
  # Read via panduck_version(), NOT duckdb_extensions().extension_version: the
  # manifest's panduck_version column (panduck#40) is written by the generator from
  # panduck_version(), which reports a commit sha and never a release tag. Comparing
  # across the two would compare different identifier spaces. Measured: installed
  # panduck_version() = c8aee8a, the v0.4.1 commit.
  pdv=$(duckdb -noheader -list -c "LOAD panduck; SELECT panduck_version();" 2>/dev/null | tail -1)
  # Manifests before panduck#40 have no panduck_version column; selecting it would
  # fail the whole read. all_varchar because a commit sha that happens to be all
  # digits would otherwise be inferred as a number and lose its leading zeros.
  pcol="''"
  head -1 "$PF/parsed/manifest.csv" | grep -q 'panduck_version' && pcol="coalesce(panduck_version,'')"
  rows=$(duckdb -noheader -list -c "SELECT fixture||'|'||source||'|'||source_sha256||'|'||reader_extension||'|'||reader_version||'|'||$pcol FROM read_csv('$PF/parsed/manifest.csv', all_varchar=true);" 2>/dev/null)
  [[ -z $rows ]] && { fail=$((fail+1)); printf '  FAIL manifest.csv read produced no rows\n'; }
  while IFS='|' read -r fx src sha ext ver pver; do
    [[ -n $fx ]] || continue
    srcpath="$PF/${src#test/fixtures/}"; [[ -f $srcpath ]] || srcpath="$PF/$src"
    pq="$PF/parsed/$fx.blocks.parquet"
    if [[ ! -f $srcpath || ! -f $pq ]]; then
      fail=$((fail+1)); printf '  FAIL %s: source or parquet missing\n' "$fx"; continue
    fi
    # The manifest names the sha of the document the blocks were made FROM. If the
    # source has moved on, the fixture is not of this input and any comparison is
    # meaningless -- check before spending one.
    got_sha=$(sha256sum "$srcpath" | cut -d' ' -f1)
    if [[ $got_sha != "$sha" ]]; then
      fail=$((fail+1)); printf '  FAIL %s: source sha differs from manifest (fixture is of a different document)\n' "$fx"; continue
    fi
    live="$TMP/$fx.live.json"
    $DUCKEYE -t blocks "$srcpath" > "$live" 2>/dev/null
    # Block-for-block comparison is only meaningful where duckeye and panduck use the
    # SAME reader. They do for markdown and webbed. They do NOT for pdf: duckeye goes
    # read_pdf -> per-page text -> parse_markdown_to_duck_blocks, which emits inline
    # children, while panduck's read_pdf_blocks emits block-level paragraphs. Measured
    # on two_pages.pdf: panduck 45 (heading x2, paragraph x37, list_item x4,
    # page_break x2) vs duckeye 93 (paragraph x9, text x79, list x1, list_item x2,
    # page_break x2). Neither is wrong and comparing them reports a regression that is
    # not one -- so for pdf assert the contract the two pipelines DO share, which is
    # the page_break markers and their page numbers.
    if [[ $ext == pdf ]]; then
      want=$(duckdb -noheader -list -c "SELECT count(*)||':'||coalesce(string_agg(attributes['page_number'],',' ORDER BY element_order),'') FROM read_parquet('$pq') WHERE element_type='page_break';" 2>/dev/null | tail -1)
      got=$(python3 -c "
import json,sys
b=[x for x in json.load(open('$live')) if x['element_type']=='page_break']
b.sort(key=lambda x: x['element_order'])
print(str(len(b))+':'+','.join(str(x['attributes'].get('page_number','')) for x in b))" 2>/dev/null)
      if [[ -n $want && $want == "$got" ]]; then
        pass=$((pass+1)); printf '  ok   %s page_break contract agrees (%s)\n' "$fx" "$got"
      else
        fail=$((fail+1)); printf '  FAIL %s page_break contract: panduck=%s duckeye=%s\n' "$fx" "${want:-none}" "${got:-none}"
      fi
      continue
    fi
    diffs=$(duckdb -noheader -list -c "
      WITH live AS (SELECT j->>'kind' AS kind, j->>'element_type' AS element_type, j->>'content' AS content,
                           (j->>'level')::INTEGER AS level, j->>'encoding' AS encoding,
                           (j->>'element_order')::INTEGER AS element_order, (j->'attributes')::VARCHAR AS attrs
                    FROM (SELECT unnest(from_json(content, '\"JSON[]\"')) AS j FROM read_text('$live'))),
           stored AS (SELECT kind, element_type, content, level, encoding, element_order,
                             to_json(attributes)::VARCHAR AS attrs FROM read_parquet('$pq'))
      SELECT (SELECT count(*) FROM (SELECT * FROM live EXCEPT SELECT * FROM stored))
           + (SELECT count(*) FROM (SELECT * FROM stored EXCEPT SELECT * FROM live));" 2>/dev/null | tail -1)
    diffs=${diffs:-999}
    if [[ $inst == *"$ext=$ver"* ]]; then vmatch=1; else vmatch=; fi
    iv=$(tr ' ' '\n' <<<"$inst" | sed -n "s/^$ext=//p")
    # Three states for panduck, because an old manifest cannot answer the question:
    #   same     fixture and installed panduck_version() agree
    #   differs  they do not -- in EITHER direction; a fixture generated from a dev
    #            build newer than any installable one is still a difference
    #   unknown  the manifest predates the column
    if [[ -z $pver ]]; then pstate=unknown
    elif [[ $pver == "$pdv" ]]; then pstate=same
    else pstate=differs; fi
    moved=
    [[ -z $vmatch ]]            && moved+=" $ext fixture $ver, installed ${iv:-none};"
    [[ $pstate == differs ]]    && moved+=" panduck fixture $pver, installed ${pdv:-none};"
    if (( diffs == 0 )); then
      pass=$((pass+1))
      if [[ -z $moved ]]; then printf '  ok   %s matches stored blocks\n' "$fx"
      else printf '  ok   %s matches despite version differences --%s benign\n' "$fx" "$moved"; fi
    elif [[ -z $moved && $pstate == same ]]; then
      # every producer on the path is at the version that made the fixture, and the
      # output differs anyway: nothing else is left to blame
      fail=$((fail+1))
      printf '  FAIL %s: %s blocks differ with %s at %s and panduck at %s -- REGRESSION\n' "$fx" "$diffs" "$ext" "$ver" "$pver"
    elif [[ -z $moved && $pstate == unknown ]]; then
      fail=$((fail+1))
      printf '  FAIL %s: %s blocks differ with %s still at %s\n' "$fx" "$diffs" "$ext" "$ver"
      printf '       this manifest predates the panduck_version column, so panduck (installed\n'
      printf '       %s) is not excluded -- do not call this a %s regression\n' "${pdv:-unknown}" "$ext"
    else
      skip=$((skip+1))
      printf '  skip %s: %s blocks differ --%s expected drift, regenerate\n' "$fx" "$diffs" "$moved"
    fi
  done <<< "$rows"
fi

echo 'stream hygiene'
# Extension deprecation notices belong on stderr. If one reaches stdout it lands
# inside a table of contents or a converted document, and every downstream consumer
# inherits it silently.
hygiene_ran=0
for f in canary.docx canary.md; do
  [[ -f $TMP/$f ]] || continue
  hygiene_ran=$((hygiene_ran+1))
  out=$($DUCKEYE -T "$TMP/$f" 2>/dev/null)
  # Non-emptiness is asserted FIRST and separately. Checking only for the absence of
  # a notice passes on empty output, and a duckeye that printed nothing at all would
  # score this green -- caught by running the suite against a stub that exits 0
  # without writing anything.
  if [[ -z ${out//[[:space:]]/} ]]; then
    fail=$((fail+1)); printf '  FAIL %s toc: empty stdout, nothing to check\n' "$f"
  elif [[ $out == *DEPRECATED* || $out == *duck_block_utils:* ]]; then
    fail=$((fail+1)); printf '  FAIL %s toc: extension notice reached stdout\n' "$f"
  else
    pass=$((pass+1)); printf '  ok   %s toc: stdout free of extension notices\n' "$f"
  fi
done

# --------------------------------------------------------------- 1.3 body predicate
# duck_block_utils 1.3's IsBody keeps a document's metadata (YAML frontmatter, docx
# core properties) OUT of the rendered body: the metadata blob is kind='block' but is
# not prose, so a renderer that filters on kind alone prints frontmatter ABOVE the
# first heading. duckeye delegates rendering ENTIRELY to duck_block_utils' writers, so
# this asserts the property through the real dispatch path -- the leak, and its fix,
# live in the installed extension, not in duckeye. Gated on the spec version because
# the fix reaches the community registry after the source does: on a pre-1.3 build the
# frontmatter genuinely leaks, and that is a stale extension to update (dbu_body_floor
# reports it at --init), not a duckeye regression to score red here.
echo 'duck_block_utils 1.3 body predicate (frontmatter never renders as body)'
FM_CANARY=zzfrontmattercanaryzz
cat >"$TMP/frontmatter.md" <<MD
---
title: $FM_CANARY
author: nobody
---

# Real Heading

Body prose containing $CANARY survives.
MD
dbu_spec=$(duckdb -noheader -list -s "LOAD duck_block_utils; SELECT duck_block_spec_version();" 2>/dev/null | tail -1)
dbu_major=${dbu_spec%%.*}; dbu_minor=${dbu_spec#*.}; dbu_minor=${dbu_minor%%.*}
if [[ $dbu_major == 1 && $dbu_minor =~ ^[0-9]+$ && $dbu_minor -ge 3 ]]; then
  # Content still renders (IsBody removes metadata, never body)...
  has     'frontmatter: body still renders'            "$CANARY"    $DUCKEYE -t text "$TMP/frontmatter.md"
  # ...but the frontmatter values are absent from the rendered body, both formats.
  no_leak 'frontmatter: title out of body (text)'      "$FM_CANARY" $DUCKEYE -t text "$TMP/frontmatter.md"
  # The default ansi view shows front matter as a grey header in its own --- fence,
  # ABOVE the body (duckeye adds it, not the renderer). So the title appears once, in
  # that fence, and the body after the closing fence must still be free of it.
  has     'frontmatter: shown in its fence (ansi)'     $'---\ntitle: '"$FM_CANARY" \
          $DUCKEYE "$TMP/frontmatter.md"
  ok      'frontmatter: title out of body (ansi)'      bash -c \
          "$DUCKEYE '$TMP/frontmatter.md' 2>/dev/null | sed '1{/^---\$/!q1}; 1,/^---\$/d' \
           | { ! grep -q '$FM_CANARY'; }"
else
  skipping 'frontmatter body-predicate (IsBody)' \
    "duck_block_utils spec ${dbu_spec:-<pre-1.3, no duck_block_spec_version()>} < 1.3; leak not yet fixed in the installed build"
fi

# A skip that hides a non-run is the failure this suite is most likely to have, so
# assert that work actually happened rather than only that nothing broke. Measured:
# with a broken pandoc the suite scored "0 failed" having tested no document format
# at all. zim is the one legitimate skip -- it needs an archive the user supplies.
ran=$((pass + fail))
if [[ -n ${DUCKEYE_INTEGRATION_ALLOW_SKIP:-} ]]; then
  # The override has to actually override, or it is a flag that lies. It relaxes BOTH
  # guards -- otherwise setting it downgrades the pandoc failure and then trips the
  # floor anyway, which is the same red run with a more confusing message.
  printf '  note DUCKEYE_INTEGRATION_ALLOW_SKIP set: %d assertions ran; coverage is PARTIAL\n' "$ran"
else
  if (( hygiene_ran == 0 )); then
    fail=$((fail+1)); printf '  FAIL stream hygiene ran no cases (fixtures absent)\n'
  fi
  if (( ran < 60 )); then
    fail=$((fail+1))
    printf '  FAIL only %d assertions ran; expected at least 60 -- something skipped silently\n' "$ran"
  fi
fi

printf '\n%d passed, %d failed, %d skipped\n' "$pass" "$fail" "$skip"
[[ -e $SUITE_BUG ]] && { printf 'SUITE BUG: an undefined helper was called -- assertions were skipped\n'; exit 1; }
(( fail == 0 ))
