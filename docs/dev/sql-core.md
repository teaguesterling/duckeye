# duckeye SQL core: developer reference

This page is for people who change duckeye. It lists every SQL macro that duckeye
defines, and every panduck function that duckeye calls in place of its own SQL.
Update it in the same commit as the macro.

Why the core exists: a host that cannot run bash, such as the planned duckdb-wasm
Android app, must run the same SQL as the CLI. The design is in
`docs/superpowers/specs/2026-11-10-duckeye-sql-core-design.md`.

## Rules

- **One copy.** A macro exists in one place: a heredoc in `duckeye`, or a panduck
  function. A host takes the text from there and never keeps its own copy.
- **Prefer panduck.** When panduck already does a job, duckeye calls panduck. A gap in
  panduck is filed against panduck. duckeye does not copy panduck's work. (Teague,
  2026-11-10: "leverage panduck heavily".)
- **Groups by extension.** DuckDB binds a macro when it is created. Measured on 2.0.0:
  `CREATE MACRO m(x) AS pdf_text(x)` fails unless pdf is loaded. So each heredoc names
  the extensions it needs, and a host creates it only after it loads them.
- **Byte-identical CLI.** A change to the core keeps `scripts/parity.sh BASE NEW`
  passing (206 cases), and keeps test.sh at its baseline.

## Groups

| Group | Bash variable | Needs | Created when |
|---|---|---|---|
| pure | `DUCKEYE_SQL_PURE` | DuckDB core only | mode is `section` or `search` (`-S`, `-s`), and in the zim `-s` corpus query |
| blocks | `DUCKEYE_SQL_BLOCKS` | duck_block_utils | every code source (sitting_duck reader), with `pure` before it |
| toc | `DUCKEYE_SQL_TOC` | duck_block_utils | mode is `toc` (`-T`) |
| plan | `DUCKEYE_SQL_PLAN`, then `DUCKEYE_SQL_PLAN_HOST` | DuckDB core only (an `.rst` plan also calls the notes group, a `-T` plan the toc group, a `-n` plan the blocks group) | a markdown, HTML or panduck-read file, whole, `-T` or `-S`, with or without `-Q`, `--reader` and `--sheet`; one source code file, whole, `-T` or `-S`, with or without `-n` (no `-s`, `--json`, `-R`, `-Q` on code); the planner, see below |

`--reader` has no group. panduck owns reading mode: duckeye calls `doc_reader_blocks`,
the blocks-list form of `doc_reader`, and a host calls the same panduck functions.

### Get the text: `duckeye --emit-sql`

`duckeye --emit-sql` prints every group as one SQL script and exits. Each group starts
with a `-- group:` line and a `-- needs:` line. A host loads the extensions on the
`needs` line, then runs that group. The flag needs no duckdb, so a build can run it
anywhere the script is.

```sh
duckeye --emit-sql > duckeye-core.sql
duckdb -s "LOAD duck_block_utils; $(cat duckeye-core.sql)" -s "SELECT duckeye_like('Al*a');"
# Al%a
```

test.sh runs the emitted text in a bare duckdb, so the text a host gets is the text
that works.

### Output formats (`-t`): a table, not a macro

`-t` has no macro. Its six formats come from four extensions (measured 2026-11-10,
DuckDB v2.0.0). One macro over all six would have to load all four extensions on
every run. A macro per extension would only rename one function. So a host maps the
format name to the function itself:

| `-t` | Call | Extension |
|---|---|---|
| `ansi` | `duck_blocks_render_ansi(blocks)` | duck_block_utils |
| `text` | `duck_blocks_to_text(blocks)` | duck_block_utils |
| `md` | `duck_blocks_to_md(blocks)` | markdown |
| `html` | `duck_blocks_to_html(blocks)` | webbed |
| `pandoc` | `to_json(duck_blocks_to_pandoc_ast(blocks))` | panduck |
| `blocks` | `to_json(blocks)` | DuckDB core |

The source is `emit()` in `duckeye`. A change there changes this table.

## Macros

### `duckeye_like(arg VARCHAR) -> VARCHAR`

Group: pure. Status: committed on branch `sql-core-phase1` (`bb06ad2`). Interim: panduck ask 1 replaces it.

Turns a `-S`/`-s` glob into an `ILIKE` pattern. `*` matches any run, and `?` matches
one character. `%`, `_` and `\` stay literal. The caller adds the `'%' || … || '%'`
for a substring match, and `ESCAPE '\'`.

The order of the replacements is the contract: backslash first, then `%`, `_`, `*`
and `?`. Escaping the backslash first means the escapes added after it are not doubled.

| arg | result |
|---|---|
| `a\b` | `a\\b` |
| `50%` | `50\%` |
| `a_b` | `a\_b` |
| `Al*a` | `Al%a` |
| `A?pha` | `A_pha` |
| `\%_*?` | `\\\%\_%_` |

These results are the same as the bash translation it replaces (measured,
2026-11-10).

Known oddity, kept for byte-identity: the zim corpus paths pass `duckeye_like(arg)`
to `zim_suggest` and `zim_search`. Neither is a LIKE engine (one walks the title index,
the other is Xapian), so a glob means nothing there. Measured 2026-11-10:
`-S 'Chloro*' fixtures/test.zim` prints `no article matching`, on main and on this
branch alike. Probably wrong, and older than the refactor.

Known oddity, kept for byte-identity: `-S` also compares the heading's slug id with
`= duckeye_like(arg)`, the escaped pattern. So `-S my_id` compares the id with
`my\_id`. Probably a bug, not fixed in a refactor.

Use in a host (duckdb-wasm or plain duckdb):

```sql
-- run the DUCKEYE_SQL_PURE text first
SELECT title FROM headings WHERE title ILIKE '%' || duckeye_like('Al*a') || '%' ESCAPE '\';
```

### `duckeye_source_lines(text, s, e) -> VARCHAR`

Group: blocks (it needs nothing beyond core, but it ships with its users). Lines `s..e`
of `text`, as WHOLE lines, joined with `\n`. A statement `-Q` match prints these lines,
not the node's `peek`. `peek` starts at the node's column, so the first line lost its
indentation while the body kept it (#14).

### `duckeye_code_at(language, content, s) -> blocks`

Group: blocks. `duck_block_code(language, content)` with `start_line` and `end_line`
added to `attributes`, as VARCHAR. The end line is counted from `content`, not taken from
`read_ast`. Measured: the module row's `end_line` is one past the last line when the
file ends in a newline. Used by the plain code view and by statement `-Q` matches.

### `duckeye_numbered(text, s) -> VARCHAR` and `duckeye_number_lines(blocks) -> blocks`

Group: blocks. They implement `-n`/`--number`, in `cat -n`'s layout: `printf('%6d', n)`,
a tab, then the line. A final newline is not a numbered line. `duckeye_number_lines`
numbers each code block that has `start_line`, and leaves every other block alone. The
caller (bash) refuses `-n` when a code block has no `start_line`. Numbering such a block
from 1 would print wrong line numbers.

Use in a host:

```sql
-- run DUCKEYE_SQL_PURE, then DUCKEYE_SQL_BLOCKS, after LOAD duck_block_utils
SELECT duck_blocks_to_text(duckeye_number_lines(
         duckeye_code_at('python', 'def f():' || chr(10) || '    pass' || chr(10), 10)));
--     10	def f():
--     11	    pass
```

Which code views carry positions (2026-11-10; the two sitting_duck rows updated for v1.19.0 on 2026-11-26):

| View | Built by | `start_line` on blocks | `-n` |
|---|---|---|---|
| plain code view, one file | sitting_duck `ast_to_blocks_list` style `'source'` from v1.20.0 | yes (measured on v1.20.0 at 4661c044) | numbers |
| plain code view: a glob, an empty file, a sitting_duck before v1.20.0, or a file `'source'` cannot read (bytes DuckDB does not decode) | duckeye (`duckeye_code_at`, one block per file) | yes (measured on v1.20.0 and v1.19.0) | numbers |
| `-Q` statement match | duckeye (`duckeye_code_at` + `duckeye_source_lines`) | yes | numbers |
| `-Q '.func'` / `'.class'` | sitting_duck `ast_to_blocks_from` | from v1.19.0; no before | numbers from v1.19.0; refuses before |
| `-S`/`-s` on code | sitting_duck `ast_to_blocks_list` | from v1.19.0; no before | numbers from v1.19.0; refuses before |
| `-T` on code | sitting_duck `ast_to_blocks_list` | not measured for v1.19.0; no before | refuses on every version: `-T` is an outline, not source lines |
| `-R --json` candidates | duckeye `rerank_candidates` | as `start_line`/`end_line` fields | n/a. Its `content` still has the dedent bug |

The sitting_duck ask is in `docs/briefs/2026-11-10-sitting-duck-block-positions.md`.

A one-file code view tries style `'source'` in the one duckdb run duckeye makes. SQL
cannot catch its errors (an unknown style before v1.20.0, a decode failure on bytes
DuckDB does not read), so if that run fails, duckeye runs the query once more with
the `duckeye_code_at` view in its place, and shows that. On v1.20.0 this costs no
extra process; before v1.20.0 it costs one failed run. If the rerun also fails, its
error is the one the user sees.

`'source'` renders one block per definition. `-t blocks` joins back to every byte of
the file; `-t text` and `-t md` show the file split at each definition (blank lines,
or a closed and reopened fence, at each cut).

`-T`, `-S`, `-s` and `-Q` keep style `'outline'`: their units are definitions, and
`'source'` puts the comment lines above a definition into the tile before it.

### `duckeye_toc_text(blocks)` and `duckeye_toc_json(blocks)`: table macros

Group: toc. `-T` and `-T --json`. Each is a table macro over duck_block_utils'
`duck_blocks_toc_rows(blocks)`, so it takes a column and works on every route.
`duckeye_toc_text` gives one row: each title, indented two spaces per level of
`indent`, joined with `\n`. `duckeye_toc_json` gives one row: a JSON array of
`{title, level, indent, element_order}`. A document with no headings gives zero rows,
and the caller (bash) prints `no headings in FILE` and exits 1.

The outline itself is duck_block_utils' work. panduck's `doc_toc` takes only a path,
so duckeye does not use it.

Use in a host:

```sql
-- run DUCKEYE_SQL_TOC after LOAD duck_block_utils
SELECT toc FROM (SELECT [duck_block_heading('Top', 1), duck_block_heading('Sub', 2)] AS blocks) d,
                duckeye_toc_text(d.blocks);
-- Top
--   Sub
```

## panduck functions duckeye can call instead of its own SQL

Measured 2026-11-10, panduck v0.7.0, DuckDB v2.0.0, on longbottom. "Same output"
means the same `duck_blocks_to_text` output as duckeye's own path.

| duckeye path | panduck function | Same output? | Speed, 72,000-row `big.md` | Gap |
|---|---|---|---|---|
| `-S` (`section_span_doc`) | `doc_section(src, section, format, match := 'contains', expand_embedded)` | yes: 4/4 plain patterns on the parity fixture, and `-S 'Section 7'` on big.md (md5 `e40f58a9`) | 1.45 s (duckeye 2.21 s) | no glob: `Al*a` differs. Takes a path, not a `blocks` list. A miss returns NULL |
| `-s` (`search_span_doc`) | `doc_search_sections(src, pattern, format, expand_embedded)` | yes: 3/3 on the parity fixture, and `-s b7777` on big.md (md5 `0a0bf963`) | withdrawn, see the correction below (duckeye 2.35 s) | slow at scale. Takes a path, not a `blocks` list |
| `-T` | `doc_toc(src, format, expand_embedded)` | not measured | not measured | |
| render (`emit()`) | `doc_render(src, output_format, format)` | not measured | not measured | md, html and text only |
| format routing | `read_panduck_doc`, `panduck_format_for`, `panduck_reader_registry()` | not measured | | |

Not measured: how a `blocks` list from zim, stdin or a code AST could reach these
functions, since they take a path.

### Correction, 2026-11-10: the speed gap and the path-only limit

Two facts in the table above come from panduck v0.7.0. panduck main (`0559559`) changes
both.

**The 13.16 s is withdrawn.** It did not reproduce, and panduck#165 was closed as not
reproducible. A re-measurement of `-s b7777` on `big.md` (474,465 bytes), three runs
each, gave panduck 1.29 / 1.60 / 1.95 s against duckeye 1.89 / 2.42 / 1.54 s. The md5
was `0a0bf963` for all six runs. Loadavg was 21 to 28, so the runs are noisy and
neither side is clearly faster. The duckeye session that ran the Android spike measured
this, not this branch. A bench on this branch is still open.

**The `blocks` variants exist.** `doc_section_blocks(blocks, section, match)` and
`doc_search_sections_blocks(blocks, pattern, match)` are table macros in panduck main.
Claude measured both signatures in the CI build `0559559d33`, with `duckdb_functions()`.
They return the seven block columns as rows, which `struct_pack` repacks into the
`blocks` list that duckeye's own macros produce. `doc_toc` has no `_blocks` variant, so
`-T` keeps duckeye's own SQL.

## Deviations: duckeye (bash) against panduck

Teague's rule (2026-11-10): every deviation between duckeye's own path and the panduck
function that replaces it gets flagged. duckeye still owns the CLI plumbing: messages,
exit codes, tty, pager. So a miss that duckeye reports as an error, while panduck
returns empty, is PLUMBING and not a deviation.

Run the check with `scripts/panduck-deviations.sh [DUCKEYE]`. It uses the fixtures in
`scripts/parity.sh` and 11 patterns. It runs `-S`, `-s`, `-T` and `-t md|html|text`
against `doc_section`, `doc_search_sections`, `doc_toc` and `doc_render`. For `-S` and
`-s` it also runs the `blocks` variants, `doc_section_blocks` and
`doc_search_sections_blocks`, on the same cases. Those are the functions duckeye calls,
because both duckeye macros narrow a `blocks` list and never a path, so a gate that
tested only the path functions could stay green while the real call was broken. It
exits 0 only when nothing deviates, so it is the gate for switching duckeye to panduck.

Measured 2026-11-10 (duckeye `main` at `97ce1a3`, panduck v0.7.0, DuckDB v2.0.0):
**25 SAME, 43 PLUMBING, 10 DEVIATION**. Every deviation is about what a pattern means:

| # | Deviation | Cases | Example | Fix |
|---|---|---|---|---|
| D1 | panduck has no glob: `*` and `?` are literal | 6 | `-S 'Al*a'` finds `Alpha` in duckeye, and nothing in panduck | panduck ask 1 (`match := 'glob'`) |
| D2 | panduck does not escape `_`, so it acts as a one-character wildcard | 3 | `-s a_b` also matches the prose "A backslash". `-S my_id` also matches the heading `my-id` | panduck ask 1: escape `%`, `_`, `\` as `duckeye_like` does |
| D3 | a backslash in the pattern does not match a literal backslash | 1 | `-S 'back\slash'` finds the heading in duckeye, and nothing in panduck | panduck ask 1, same escaping |

These match panduck on all three fixtures: `-T` (laid out with duckeye's indent),
`-t md`, `-t html` and `-t text`, against `doc_toc` and `doc_render`.

Plumbing that duckeye keeps:

| duckeye | panduck |
|---|---|
| `-S`/`-s` miss: `no section matching '<arg>' in <file>`, exit 1 | empty result or NULL |
| `-T` on a file with no headings: `no headings in <file>`, exit 1 | empty result |
| `-T` indents two spaces for each level of `indent` | rows of `level`, `title`, `id`, `indent` |

Not covered by the check yet: zim entries, stdin, and code sources. The speed gap
is withdrawn: see the correction above.

### The DuckDB floor, ruled 2026-11-10

Teague dropped DuckDB 1.5.x ("No duckdb 1.5"). duckeye requires DuckDB 2.0.0 or newer.

This was a merge question, and the ruling answers it. panduck's narrow functions arrived
in v0.10.0 (released 2026-11-12, registry PR merged 2026-11-13; the plan said v0.8.0 and
the release went past it), the 1.5.x track stays on panduck v0.7.0, and v0.7.0 has neither
`match := 'glob'` nor the `blocks` variants. So a 1.5.x user would have met a bind error
on every `-S` and `-s`. `.github/workflows/test.yml` installs only v2.0.0, so CI could
never have caught it. The alternatives were a version gate or a refusal message; both
are now unnecessary.

One risk stays, and it is about panduck's version, not DuckDB's. A DuckDB 2.0 user who
still has the registry's panduck v0.7.0 gets the same bind error until `duckeye
--update`. That is why the merge waits for the registry to serve panduck v0.10.0.

`duckeye_ddb_major()` and its three callers chose an extension repository by major
version. They are dead under this ruling, and they are now REMOVED.
`duckeye_load_sql()` qualifies every `DUCKEYE_QUERYFARM` name with `FROM query_farm`,
and `--init` installs that list from Query.Farm's repository without a condition.
duckeye now runs no `duckdb --version` probe of its own at all.

Measured again 2026-11-10, on branch `feat/panduck-section-search`, against panduck
main `0559559d33` on DuckDB v2.0.0, with duckeye's implementation still unchanged:

| Gate run | Cases | Result |
|---|---|---|
| glob mode, path functions only | 78 | **35 SAME, 43 PLUMBING, 0 DEVIATION**, exit 0 |
| glob mode, plus the `blocks` variants | 144 | **59 SAME, 85 PLUMBING, 0 DEVIATION**, exit 0 |

All 10 deviations of the v0.7.0 run are gone, and the 66 `blocks` cases add none. So
duckeye's own `-S` and `-s` and panduck's narrow functions agree on every fixture case
before the switch, which is what licenses the switch.

Two limits of these numbers. Both runs preload panduck through a wrapper, which makes
`LOAD panduck` a no-op on every route, so they cannot see a route that fails to load
panduck. Order is the other limit: on a two-file code glob the input list holds 10
blocks with only 5 distinct `element_order` values, one pair per file, and the `blocks`
functions return no position column. duckeye's own macros break that tie on the list
position. A caller must therefore pass the list through `duck_blocks_reorder` first,
which makes `element_order` unique (measured: 10 distinct from 5).

### The planner: `duckeye_run(path, fmt, mode := 'full', section := NULL, selector := NULL, reader := false, sheet := NULL, number := false)`

Group: plan. Status: branch `sql-plan-md`, twelve document readers and source code, three modes, `-Q`, `--reader`, `--sheet`, `-n`.

The planner builds the SQL for a run as text, and `duckeye_run` runs that text with
`query()`. Because the group only builds text, it binds with no extension loaded: the
names it writes bind when `query()` runs, so only the chosen path's extensions must be
loaded. Measured on DuckDB v2.0.1: a table macro `FROM query(f(args))` runs SQL that `f`
built, when the arguments are constants. `query()` takes one `SELECT`, so `LOAD` stays
with the caller, and `duckeye_exts(path, fmt, mode, selector, reader, sheet)` names what to load.

| Macro | Returns |
|---|---|
| `duckeye_exts(path, fmt, mode := 'full', selector := NULL, reader := false, sheet := NULL)` | the extensions to load, base first, in `LOAD` order |
| `duckeye_sql(path, fmt, mode := 'full', section := NULL, selector := NULL, reader := false, sheet := NULL, number := false)` | the statement, or NULL when the planner does not cover the path or mode |
| `duckeye_run(path, fmt, mode := 'full', section := NULL, selector := NULL, reader := false, sheet := NULL, number := false)` | the rows of that statement |
| `duckeye_doc_reader_sql(doc_sql)` | `--reader`'s narrowing of the blocks that `doc_sql` returns |
| `duckeye_sheet_sql(doc_sql, sheet)` | `--sheet`: dmb's `dcs_apply` over the blocks that `doc_sql` returns, with the sheet file's text |
| `duckeye_select_sql(doc_sql, selector, path)` | a `-Q` selection over the blocks that `doc_sql` returns, as one `SELECT` |
| `duckeye_css_alias(selector)` | the selector with the HTML names (`h2`, `p`, `li`, `a`, ...) renamed, as `css_alias` does |

Each wrap of the read (`--reader`, `--sheet`, `-S`, `-Q`) is a pair of macros, a `_pre` and a
`_post`, that return `''` when the wrap is off. `duckeye_plan_doc_sql` joins them around the
read, so each argument appears once in the expanded expression. DuckDB expands a macro by
copying each argument into every place the macro names it. The earlier form,
`CASE WHEN x THEN wrap(inner) ELSE inner END`, copied `inner` twice at each of five levels.
Measured on DuckDB v2.0.1: binding `SELECT duckeye_sql(...)` took 76 ms in that form and
7 ms in this one, and the 5,376 statements of a test matrix (8 paths, 7 formats, 4 modes,
6 selectors, `reader`, `sheet`) are byte-identical in the two forms.

For the same reason, a value that a macro uses more than once is bound once, as the
argument of a lambda: `list_transform([duckeye_doc_format(path)], lambda r: ...)[1]`.
`duckeye_doc_format` is a `CASE` with a regex, and `duckeye_css_alias` is eleven
`regexp_replace` calls. Copied into each use, they made binding `duckeye_sql` take 13 to
17 ms; bound once, 7 to 8 ms (measured on DuckDB v2.0.1). The result is still a constant,
which `query()` needs. The 11,088 statements of a test matrix (11 paths, 7 formats, 3
modes, 6 selectors, `reader`, `sheet`, `number`) are byte-identical before and after.

The script creates only what a planned run calls. `DUCKEYE_SQL_PLAN_HOST` holds the
macros that a host calls and `duckeye_run` does not (`duckeye_exts`, `duckeye_doc_format_exts`
and the `*_sql` helpers), because the script works out its own `LOAD`s. Of the other
groups it creates toc for `-T`, notes for `.rst` and blocks for `-n`, and no others.
Measured on DuckDB v2.0.1: each `CREATE MACRO` costs about 0.5 to 0.7 ms, and most of that
is the cost of a statement, not of the macro. `--emit-sql` prints the whole plan group.

Covered today: a `.md`, `.markdown`, `.html`, `.htm`, `.docx`, `.odt`, `.epub`, `.org`,
`.tex`, `.rtf`, `.textile`, `.mediawiki`, `.ipynb` or `.rst` file read whole, written as any
`-t` format but `unparse`. The suffix picks the reader (`duckeye_doc_format`; `.tex` is `latex`)
and its extensions (`duckeye_doc_format_exts`: markdown, webbed, panduck, or panduck and
markdown for a notebook, whose markdown cells the markdown extension parses). The names
leave out `duckeye_reader`, which `test.sh` keeps for a reading mode of duckeye's own: the
`--reader` wrap is `duckeye_doc_reader_pre`, `_post` and `_sql`, after panduck's
`doc_reader_blocks`, which it calls. An `.rst`
statement calls `duckeye_drop_note_bodies`, so a host that plans `.rst` loads the notes
group with the plan group.

The mode is the script's: `'full'` is the whole file, `'toc'` is `-T` and `'section'` is
`-S`, with `section :=` holding the glob. A toc statement calls `duckeye_toc_text`, so a
host that plans `-T` loads the toc group too, and ignores `fmt`. A section statement is
`section_span_doc`'s: panduck's `doc_section_blocks` over the reordered list, so a section
plan loads panduck whatever the reader. The empty-result messages ("no headings in",
"no section matching") stay in the script, which tests the output as before. The script routes the case
through `duckeye_run` only when it built the plain read itself, or that read wrapped by
`--reader`, `--sheet` or `-n` as the planner wraps it, and no `-f` on a file whose suffix
differs.

Source code is the thirteenth reader, `'code'`: one file whose suffix is one of the script's
code suffixes (`.py`, `.rs`, `.go`, `.c`, `.js`, `.ts`, `.java`, `.sh`, `.sql`, `.css` and
the others in its code arm). The whole file is sitting_duck's `ast_to_blocks_list` in style
`'source'`: the file's bytes in whole-line code blocks, with a heading for each definition.
`-T` and `-S` read the definitions outline, `ast_to_blocks_list` with no style. The script
also creates `__ast` and `__sel` tables for a code file; no planned statement reads them, so
the planner leaves them out. The script plans a code file only by its own suffix, not a glob
and not with `-f`. It plans the whole file only when it would use style `'source'` itself:
not an empty file, and not a sitting_duck before v1.20.0. `-Q` on code stays on the script, because sitting_duck applies it inside
the read. When style `'source'` fails on bytes DuckDB cannot decode, the planned run fails,
and the rerun without the planner takes the script's own fallback.

`number := true` is `-n`: each code block that carries `start_line` gets its file line
numbers, after a section and before a selection, as the script does. A code block without
`start_line` fails with the script's message. A `-n` plan calls `duckeye_number_lines`, so
a host that plans `-n` loads the blocks group too. The script refuses `-n` on a document
and with `-T` before it plans anything.

`reader := true` is `--reader`: panduck's `doc_reader_blocks` chooses which blocks stay,
and the read is narrowed before a section, a selector or an outline, as the script does.
A reader plan loads panduck. The script still asks the catalog for `doc_reader_blocks`
first, so an old panduck gets its own message.

`sheet :=` is `--sheet`, the path of a DCS sheet. dmb's `dcs_apply` applies the sheet to
the read, after `--reader` and before a section, a selector or an outline, as the script
does. The sheet's text comes from `read_text` inside the statement, so a host passes a
path and sets no variable. An HTML read keeps its classes (`capture_attributes :=
'classes'`) when a sheet is given, because a sheet can select by class. A sheet plan loads
dmb. `dcs_apply` skips what it cannot parse, so the script still runs `dcs_check` as a
statement of its own first and prints its warnings. A rerun after a failed planner run
does not print them again (`DUCKEYE_SHEET_SAID`).

`selector :=` is `-Q`. It selects from the read, after a section and before an outline,
as the script does. `doc_select` builds the selection as temp tables, which `query()`
cannot run; `duckeye_select_sql` builds the same tables as `MATERIALIZED` CTEs, so the
selection is one `SELECT`. A selector with an attribute on a context node fails with the first line of the
script's message, through `error()`. The node schema comes from `parse_ast('', 'python')`,
which has the columns of `read_ast`, so no file is read for it. A selector plan loads
sitting_duck.

A host runs `SET disabled_optimizers = 'projection_pullup'` before a selector plan, with
the `LOAD`s. That optimizer pass spends seconds on the selection's CTEs and changes no
result. Measured on a 157,000-block markdown file, `-Q 'heading#section-7'` took 7.6 s
with the pass, 4.6 s without it and 4.9 s as temp tables.

Measured on DuckDB v2.0.1 with duck_block_utils v4.3.0, markdown v1.11.0, webbed v2.17.0
and panduck v0.16.0 (2026-12-10), script on `main` against this branch, stdout, stderr and
exit code compared for each of the six formats:

- Markdown: 337 files, 1 KB to 5 MB: 2,022 of 2,022 identical.
- HTML and DOCX: 111 paths, malformed DOCX fixtures and an undecodable HTML file
  included: 666 of 666 identical.
- ODT, EPUB, Org, LaTeX, RTF, Textile and MediaWiki: 306 files, 12 that fail to read
  included: 1,836 of 1,836 identical.
- Notebooks and RST: 130 files (12 `.ipynb`, 118 `.rst`): 780 of 780 identical.
- `-T` and `-S`: 884 files of all twelve formats, 9 cases each (`-T`; `-S` on the
  second heading in each of the six formats; a glob; a name that matches nothing):
  7,956 of 7,956 identical. 267 files have no headings, so their cases are the same error.
- `-Q`: 146 files, up to 12 of each of the twelve formats plus the 100 KB and 5 MB
  markdown fixtures, 10 cases each (a type, `h2`, `li a`, an id by text and by slug, an
  attribute, a sibling, `-S` with `-Q`, `-T` with `-Q`, an attribute on a context node):
  1,460 of 1,460 identical. 407 cases print output; 1,053 are the same error, mostly
  "no output for".
- `-Q` time (medians of 3 to 5 runs): on a 1 KB and a 100 KB file the planner is 25 to 60%
  faster than the temp tables (for example 1.2 against 1.7 s for `heading`, 1.9 against
  4.8 s for an id). On the 5 MB file it is about 5 to 15% slower for a plain type (3.5
  against 3.0 s for `heading`) and about 13% faster for an id (4.4 against 5.1 s).
- `--reader`: 224 files, all 90 HTML files and up to 12 of each other format, 10 cases
  each (six formats, `-T`, `-S`, a missing section, `-Q`): 2,240 of 2,240 identical.
  1,701 print output; 539 are the same error. Time is within 3% of the script (100 KB:
  979 against 954 ms; 5 MB: 2.71 against 2.65 s).
- `--sheet`: 224 files (the `--reader` set), 14 cases each (a sheet in six formats, `-T`,
  `-S`, `-Q`, `--reader` with a sheet, a sheet that does not parse, a sheet with warnings, a
  quote in the sheet's path, a missing sheet): 3,136 of 3,136 identical. 2,587 print output;
  549 are the same error. Time is within 1% (medians of 11 runs: 1,347 against 1,349 ms on
  100 KB, 3.54 against 3.53 s on 5 MB). Four `duckdb` starts of about 280 ms each make
  most of that time.
- Source code and `-n`: 160 code files in 31 languages (up to 6 per suffix, plus an empty
  file, a file with undecodable bytes, an upper-case suffix and a file with no final
  newline), 14 cases each (six formats, `-n` as text and md, `-T`, `-S`, `-n -S`, a missing
  section, `-n -T`, `-n -Q .func`): 2,240 of 2,240 identical. 1,766 print output; 474 are
  the same error.
- Source code time (medians of 9 runs): `-T` on a 255 KB file is about 300 ms faster
  (846 against 1,149 ms), because the planner does not build the `__ast` table that the
  script parses the file for.
- Startup, measured inside DuckDB (medians of 15 to 25 runs, DuckDB v2.0.1). A planned run
  costs more than the script because it creates the plan group and runs `query()`. Creating
  only what the run calls, and binding the reader and the selector once, cut that extra
  cost from 31 to 21 ms on `-t text` of a 12 KB markdown file, from 33 to 18 ms on its
  `-T`, and from 26 to 21 ms on `-n` of a 3 KB Python file. What is left is about 15 ms to
  create 23 macros and about 6 ms to bind and plan the statement in `query()`. `-Q h2` on
  the same markdown file is about twice as fast as the script (about 500 against 1,040 ms).
- Parity after that change, on every third file of each suite above: 7,825 of 7,825
  identical (5,942 print output, 1,883 are the same error), and 497 of 497 sampled runs
  take the same route as before (no planned run falls back to the script).
- Time: the routed run is within about 3% of the script, inside the spread between runs.
  `-T` costs the same. `-S` through `query()` costs about 15 to 30 ms more on a medium
  file (median 370 against 337 ms with the planner off) and nothing measurable on a 5 MB one.

A failed planner run reruns duckeye with `DUCKEYE_NO_PLAN=1`, so the error is the old
path's, byte for byte. Without the rerun DuckDB quotes `FROM duckeye_run(...)` under the
error in place of the statement. Only a failed read pays for the second start.
