# duckeyefs v0.1.0 beta: specification (draft)

Status: draft for review, 2026-12-10. Nothing here is released. Publishing the beta waits
on Teague's yes.

duckeyefs mounts a folder read-only through FUSE. Real files pass through unchanged.
Each supported file `F` gets a hidden companion folder `F@/`, and each folder `D` gets a
hidden companion `D/@/`. A companion holds duckeye's views of the file or folder as plain
files: tables, conversions, single sections and definitions, and search results.

duckeyefs is the third front end on the shared Rust core (`duckeye-core`), beside the CLI
and the app. It runs the same SQL as the CLI. It adds no data model of its own.

The design comes from the duckeyefs spike (branch `spike/duckeyefs`,
`prototypes/duckeyefs/README.md`, rounds 1 to 10). The layout page that compares the
spike's layout with this one: https://claude.ai/artifact/Kqp6rGGhUyCc82QunUzGvn (private to
Teague).

## 1. Why ship it, and for whom

The spike measured three ways for an agent to answer questions about files: plain tools
(grep, sed, awk), the duckeye CLI, and the mount. What it found:

| Measure | What the spike found |
|---|---|
| Tokens | Not a reason to ship. Content tokens were within about 10% across approaches in every round after prompt tuning. Billed tokens were within 0.3%, because each agent's fixed context (about 152k) is far larger than the work. Plain tools used about 5% fewer on questions with a word to grep for (round 10). |
| Correctness | The tables are the reason. Plain tools got 2 of 4 many-file questions wrong in round 8 (brace matching broken by Rust raw strings; `grep -c ' ERROR '` counting stack lines). The mount and the CLI tables got 4 of 4. |
| Calls and time | The mount used the fewest calls and least time in rounds 6 to 10. Round 10: 22 calls, 82 s, against 29 calls, 133 s for the CLI and 28 calls, 90 s for plain tools, all near 16/16 right. |
| Places a person can use | For DOCX and EPUB, plain agents cited line numbers inside unzipped XML. Mount agents cited the section and its lines (round 10). |
| Against the CLI | With `-T --tsv`, `-f log --tsv` and `-s --blocks`, the CLI equals the mount on answers. The mount's remaining edge is fewer calls and no DuckDB start-up per call (1 to 2 s each). |

So v0.1.0 is for three users:

1. **Agents with no shell**, only Read and Glob tools. For them the mount is the only way
   to get a parsed table, a section or a definition. The spike has not tested this yet
   (see section 12, gate G1).
2. **Agents with a shell that make many small reads**, where one `cat` of a view is
   cheaper in time than one `duckeye` process.
3. **People and tools that do not know duckeye**: editors, `grep`, `less`, file pickers.

v0.1.0 does not claim to save tokens. It claims correct tables, guessable paths and fast
reads.

## 2. Goals and non-goals

Goals:

- A read-only mount that is safe to point any tool at. Hidden companions mean `grep -r`,
  `find` and backup tools see the real tree only.
- One path grammar for every model, in which a path names what it holds.
- Tables with the same columns as the CLI's, so a pipeline works on either front end.
- Every view in every format the model supports, chosen by the file extension.
- Folder companions, so many-file questions need no glob over hidden folders.
- Clear errors: a failed parse says why, in a file.

Non-goals for v0.1.0 (see section 13 for the full deferred list):

- Writing through the mount.
- Saving tokens against plain tools.
- macOS and Windows.
- A configuration file.

## 3. Mount behaviour

```sh
duckeyefs [OPTIONS] SOURCE MOUNTPOINT
```

| Option | Meaning | Default |
|---|---|---|
| `--show` | List companions in directory listings (for people; recursive tools then parse everything) | off |
| `--bin` | Add `bin/search` and `bin/select` scripts to each companion (decision D2) | off |
| `--cache-mb N` | Upper limit for built views in memory; least recently used views go first | 256 |
| `--max-file-mb N` | Larger files get a companion with `error.txt` only | 64 |
| `--log FILE` | Write a line per build and per error | none |
| `--foreground` | Do not detach | off |

Rules:

- The mount is read-only. Every write, create, rename, unlink, chmod and setxattr returns
  `EROFS`.
- Real files and folders pass through with their own bytes, sizes, modes and times.
- `F@` exists for each file whose type duckeye supports (section 5). `D/@` exists for
  each folder. Both are hidden from `readdir` unless `--show` is given. A lookup by name
  always works.
- A file whose real name ends in `@` or a real folder named `@` hides the companion of
  the same name. The real entry wins.
- A companion's views are built on the first read inside it, and built again when the
  source's size or mtime changes. Attributes are cached for 1 s, so a changed file shows
  its new views within 1 s.
- Builds run off the FUSE request thread. A slow parse blocks only the reads that wait
  for that file. (The spike was single-threaded; this is a required change.)
- Views have mode 0444, companions 0555. With `--bin`, scripts have 0555.

## 4. Path grammar

```text
companion  = FILE "@/"  |  DIR "/@/"
view       = companion ( table | whole | unit | query | script )

table      = "outline." tfmt                     ; outline.tsv
whole      = model "." fmt                       ; doc.md, log.tsv
unit       = model "/" key [ "." fmt ]           ; doc/installer-options.md, ast/conn.serve.go
query      = ( "search/" words | "select/" selector ) [ "." qfmt ]
script     = "bin/search" | "bin/select"         ; only with --bin
error      = "error.txt"                         ; only when the build failed

model      = "doc" | "ast" | "log"               ; v0.1.0; "data" and "transcript" reserved
tfmt       = "tsv" | "json" | "md"
qfmt       = "json" | "md"
fmt        = see section 5
key        = name *( "." name )                  ; outer to inner
words      = word *( ( " " | "+" ) word )
```

### 4.1 Keys

A unit is a section of a document or a definition in code. Its key is the chain of names
from the outermost unit that contains it to itself, joined with `.`.

- A section's name is its `{#id}` if it has one, else its title in lower case with runs of
  non-letters and non-digits as one `-`. "Installer options" is `installer-options`.
- A definition's name is its identifier. A method's chain starts with its type: Python
  `ArgumentParser.exit`, Rust `AppState.new`, Go `conn.serve` (the receiver type).
- Two units with the same chain get `~2`, `~3` in source order.
- Section numbers never appear in a key. ("Use their actual IDs or text", Teague,
  2026-12-10.)

### 4.2 Resolving a key

A key in a path need not be the whole chain. duckeyefs resolves it in this order:

1. **Exact.** A unit whose full chain equals the key.
2. **Suffix.** Units whose chain ends with `.` + the key (`serve` finds `conn.serve`).
3. **Part.** Units whose chain holds the key, case ignored (`rc` finds `rc-t-the-reference-counted-smart-pointer`).

The first step with matches decides. One match: the view. Several matches: the view's
content is a list, one path a line, under the line `# N units match KEY; read one of
these:`. No match: `ENOENT`.

The outline prints each unit's shortest key that resolves to it by step 1 or 2.

### 4.3 Format suffix

A unit path may end in `.fmt`. A name can also end in a format word (`Response.json` in
Python). The rule: if the whole last segment resolves as a key by step 1, it is the key
and the bare view is returned. Otherwise a trailing known format is taken off, and the
rest is resolved as the key. So `ast/Response.json` is the method, and
`ast/Response.json.json` is that method as JSON.

## 5. Models, file types and formats

| Model | File types in v0.1.0 | Reader | Extension needed |
|---|---|---|---|
| `doc` | `.md`, `.markdown`, `.rst`, `.docx`, `.odt`, `.epub` | `read_markdown_blocks`, panduck `read_<fmt>_blocks` | markdown, duck_block_utils; panduck for the last four |
| `ast` | the languages sitting_duck reads (`.rs .py .go .js .ts .c .cpp .java` and others) | `duckeye_core::classes::definitions_sql` | sitting_duck |
| `log` | `.log` | duck_hunt, `auto` then the line pattern `TIME LEVEL source: message` | duck_hunt |

A file type whose extension is missing at mount start gets no companion, and the mount's
log says which extension was missing.

Formats. The bare name (no suffix) is always present. Each extra format is the CLI's `-t`
output for the same selection, so the mount and the CLI give the same bytes.

| View | bare | `.md` | `.txt` | `.html` | `.json` | `.tsv` | source ext |
|---|---|---|---|---|---|---|---|
| `doc.FMT` (whole document) | n/a | `-t md` | `-t text` | `-t html` | `-t blocks` | n/a | n/a |
| `doc/KEY` (one section) | markdown with source line numbers where the file has lines | `-S -t md` | `-S -t text` | `-S -t html` | `-S -t blocks` | n/a | n/a |
| `ast/KEY` (one definition) | code with file line numbers (`-n`) | heading, kind, line range, fenced code | n/a | n/a | one row: key, kind, start, end, text | n/a | the code, no numbers |
| `log.FMT` (all entries) | n/a | counts by level and source | n/a | n/a | rows, JSON Lines | rows, with header | n/a |
| `outline.FMT` | n/a | indented list | n/a | n/a | rows, JSON Lines | rows, with header | n/a |
| `search/WORDS`, `select/SEL` | hits as text | hits as markdown | n/a | n/a | hits, JSON Lines | n/a | n/a |

`.json` on a table means JSON Lines: one object a line. `jq` reads it as a stream.

v0.1.0 has no whole-file `ast.FMT`. The source file is the raw form, and `outline.tsv`
is the table.

## 6. Tables

### 6.1 `outline.tsv` and `outline.json`

The same columns as `duckeye -T --tsv`, in the same order, plus `unit`:

| Column | Type | Meaning |
|---|---|---|
| `file` | text | The source path, relative to the companion's folder |
| `kind` | text | `heading`, or the definition kind (`function`, `method`, `class`, `struct`, ...) |
| `level` | int | Heading level, or nesting depth for code |
| `name` | text | Heading title, or identifier |
| `start` | int | First line in the source, 1-based; empty where the file has no lines (DOCX, EPUB) |
| `end` | int | Last line, inclusive; empty as above |
| `lines` | int | `end - start + 1`; empty as above |
| `words_incl_subsections` | int | Words in the section and all its subsections; empty for code |
| `unit` | text | The path to read for it, relative to the file's companion: `doc/installer-options`, `ast/conn.serve` |

The CLI gets the `unit` column too, so both front ends stay the same (`duckeye-core`).

### 6.2 `log.tsv` and `log.json`

The same columns as `duckeye -f log --tsv`: `file line time level source message`. One row
is one entry. Lines that do not start an entry (stack traces, `Caused by:`) are joined to
the entry before them with ` | `. The CLI must do the same join before v0.1.0 (gate G3);
in round 9 it dropped those lines.

### 6.3 Folder tables: `D/@/outline.tsv`, `D/@/log.tsv`

The rows of every file under `D` that has the model, recursive, one header, `file` relative
to `D`. Folders and files whose names start with `.` are left out. A folder table is built
on first read and rebuilt when any file under it changes.

This is the many-file table. The spike's many-file wins (rounds 6 to 10) were measured
with `--show`, because a glob such as `*.rs@/outline.tsv` lists only shown companions. With
companions hidden, which section 3 requires, a folder table is the way to get the same one
call.

## 7. Search and select

`search/WORDS` returns each block that holds every word, case ignored. In a document a
block is a paragraph, list item, table or code fence. In code it is a line. Each hit is a
header line and the block:

```text
doc/installer-options L3-21:
...the block's text...

ast/Server.maxHeaderBytes L1033 (unit L1029-1034):
1033	return DefaultMaxHeaderBytes
```

`select/SELECTOR` returns each match of a duckeye CSS selector (`duckeye -Q`), with the same
header line. The selector is the file name, so `/` cannot appear in it. Quote it in a shell:
`cat 'server.go@/select/.func:async'`.

`D/@/search/WORDS` runs the search over every file under `D`. Header lines then start with
the file: `docs/installation.md@/doc/installer-options L3-21:`.

`search/` and `select/` list as empty folders. Reading a name inside them runs the query.
Results are cached like any view.

With `--bin`, `bin/search WORDS...` is `cat "search/$*"` and `bin/select SEL` is
`cat "select/$1"`. They need no CLI on the machine, unlike the spike's `bin/select`.

## 8. Errors

| Case | Result |
|---|---|
| Write of any kind | `EROFS` |
| Unknown view, unknown format for this model, no unit matches | `ENOENT` |
| Several units match | The view reads as a list of paths (4.2), exit status 0 |
| The source could not be parsed | `F@/` holds `error.txt` (the reader's message) and `outline.md` saying "could not parse: see error.txt". Other views return `EIO` |
| The needed extension is not loaded | `F@` does not exist; the mount log says which extension |
| File over `--max-file-mb` | `F@/` holds `error.txt` only |
| The source changed during a read | The read finishes on the old build; the next lookup gets the new one |

## 9. Configuration

None in v0.1.0. Options are mount flags (section 3).

A `.duckeyefs.json` in a folder was proposed (Teague, 2026-12-10) to change which view a
bare path gives. It is deferred: a path that means different things in different folders
breaks the guessing that worked in round 5 (8 of 8 first guesses right), and an agent does
not read a configuration file before it reads a path.

## 10. Performance targets

Measured on the spike (cloud container, 4 cores, 64-file repo copy) and the targets for
v0.1.0. Targets are p95 unless the row says otherwise.

| Measure | Spike | v0.1.0 target |
|---|---|---|
| Warm `cat` of a view, process included | 1.30 ms median, 1.75 ms p95 | under 5 ms |
| First build of a file under 100 KB | 19 ms median, 149 ms for 82 KB | under 250 ms |
| First build of a 500-page EPUB | 1.4 s | under 3 s |
| `grep -r` over the mount, companions hidden, against the source | 15 ms against 5 ms | under 4 times the source |
| Folder `outline.tsv`, 47 files, cold | 1.2 s (CLI `-T --tsv`) | under 2 s |
| Memory after all views of 64 files are built | 199 MB | under `--cache-mb` (256 MB) |
| Changed file to new view | 1 s | 1 s |

## 11. Security

- Read-only. No view runs a program, except `bin/` scripts with `--bin`, which only `cat`.
- The mount shows the source's own modes and owners for real files. Views take the source
  file's owner, and are readable by those who can read the source.
- `allow_other` is off unless the FUSE option is passed.
- No network. Extensions load from the local DuckDB extension folder; `duckeye --init`
  installs them before the first mount.

## 12. Acceptance criteria and release gates

Tests in the repo:

- **T1 Golden views.** For each fixture under `fixtures/` (markdown, Rust, Python, Go,
  DOCX, EPUB, a log), the expected bytes of every view in section 5. Run by `test.sh`.
- **T2 CLI parity.** For each fixture, `outline.tsv` equals `duckeye -T --tsv`, `log.tsv`
  equals `duckeye -f log --tsv`, `search/W` equals `duckeye -s W --blocks`, and each
  `doc.FMT` equals `duckeye -t FMT`.
- **T3 Resolution.** Exact, suffix, part, ambiguous and missing keys, `~2` duplicates and
  the `Response.json` case.
- **T4 Mount safety.** Every write call returns `EROFS`; `find` and `grep -r` over the mount
  see the same entries as over the source; a real file named `x@` wins over a companion.
- **T5 Change.** Edit a source file; the new view shows within 1.1 s; no stale view after.
- **T6 Concurrency.** A 500-page EPUB build does not delay a warm read of another file by
  more than 10 ms.
- **T7 Performance.** Section 10 targets, scripted from `bench/measure.py`.

Gates before the beta is published:

- **G1 Read-only agent test.** 8 questions, mount against plain tools, agents with Read and
  Glob only (no shell), 16 agents. Pass: the mount is right at least as often as plain
  tools and uses fewer calls. This is the test for user 1 in section 1, and it has not
  been run.
- **G2 Repeat round 10 on the v0.1.0 layout**, folder companions instead of `--show`. Pass:
  calls and right answers no worse than round 10's mount.
- **G3 CLI parity changes merged:** `unit` column in `-T --tsv`, stack lines joined in
  `-f log --tsv`, `-s --blocks`.
- **G4** T1 to T7 pass in CI on Linux.
- **G5** Teague says yes to publishing.

## 13. Deferred

| Item | Why not in v0.1.0 |
|---|---|
| `data` model (CSV, Parquet, JSON, XLSX) | `duckeye -d` and plain tools already read these; no spike test |
| `transcript` model | Name reserved; no reader or test yet |
| Whole-file `ast.FMT` | The source is the raw form; no task in the spike needed it |
| Units in logs (`log/LINE`) | No task needed it; `log.tsv` answered every log question |
| HTML (webbed) and PDF | webbed was not built in the spike; PDF has no line model |
| `.duckeyefs.json` | Section 9 |
| `F@.ext` short names | Not listed, so no glob matches them; a second name for each view; an agent cannot find them |
| Writing through the mount | Out of scope |
| macOS (macFUSE, FUSE-T) and Windows (WinFsp) | Linux first |
| Search ranking (`-R`) and natural language (`-F`) | They call a network service |

## 14. Versioning

The path grammar (section 4), the table columns (section 6) and the error table (section
8) are the interface. In 0.x, a minor version may change them and must say so in the
change log. A patch may not.

## 15. Decisions for Teague

- **D1 Kind folders in code paths.** Spike: `ast/fn/NAME`, `ast/type/NAME`. This draft:
  `ast/NAME`, with kinds as a column in `outline.tsv` and as filters in `select/.func`.
  Reason: one rule for documents and code, one less part to guess, and `select/` already
  covers "only functions".
- **D2 How search and select are reached.** This draft: `search/` and `select/` paths are
  the interface, and `bin/` is an option (`--bin`). Reason: a path works for agents with
  no shell and on `noexec` mounts; a script needs both. Teague preferred `bin/` verbs
  (2026-12-10).
- **D3 When to publish.** This draft makes the Read-only agent test (G1) a gate. Without
  it, the beta has evidence for speed and correctness but no test for the users who have
  no other route.

## 16. Release steps (none done)

1. Move `prototypes/duckeyefs` to `crates/duckeyefs` on `duckeye-core`.
2. Build sections 3 to 8; pass T1 to T7.
3. Run G1 and G2; record results in `docs/dev/duckeyefs-results.md`.
4. Merge the CLI changes in G3.
5. Tag `duckeyefs-v0.1.0-beta.1` and publish, only on Teague's yes (G5).
