# duckeyefs: spike results (2026-12-10)

duckeyefs mounts a folder read-only through FUSE. Every file stays as it is. Each markdown
or source file `F` also gets a hidden companion folder `F@/` with duckeye's views as plain
files. The plan came from the Fleet review doc ("duckeyefs: worth one weekend spike").

```text
docs/installation.md@/outline.md                   headings, each with its section file
docs/installation.md@/sections/03-quick-install.md one heading and all that is under it
docs/installation.md@/as/md                        the whole document as markdown
crates/duckeye-app/src/lib.rs@/outline.md          definitions with lines and files
crates/duckeye-app/src/lib.rs@/functions/AppState.new.rs   one definition's source
```

## Verdict

Shelve it. The review's rule was to stop unless the mount is at least 20% better than the
CLI on calls or tokens with the same right answers. It is about 5% better on tokens and
worse on calls.

- **The mechanics work and are fast.** A warm `cat` of a view takes 1 to 1.3 ms. The kill
  line was 100 ms. DOCX and EPUB work through panduck with the same SQL as markdown.
- **Agents: all 27 answers were right in every arm.** Over 9 tasks, the mount used the
  fewest tokens: about 5% fewer than the CLI with its skill, and 0 to 10% fewer than plain
  file reads. Plain reads made the fewest calls (1 per task).
- **Most of the mount's lead over the CLI is the skill.** The CLI agents read the 19 KB
  skill first, about 5k tokens. In a long session that cost is paid once, so the gap would
  shrink.
- **Documents were not the win the plan expected.** Plain agents read each DOCX and EPUB
  in one call, and used about the same tokens as the mount. These test documents are short
  (10 to 40 KB). A large book, where one read cannot hold the whole file, is the one case
  left untested that could still favour structure.

## What was built

`src/main.rs`, about 450 lines. Rust, `fuser` 0.15.1 (pure-Rust mount, no libfuse), one
in-memory DuckDB connection that lives as long as the mount.

- Real files and folders pass through unchanged and read-only.
- `F@/` is hidden from directory listings unless `--show` is given. A lookup by name
  always works.
- Views are built on the first lookup inside `F@/`, kept in memory, and built again when
  the file's size or mtime changes.
- Markdown: `read_markdown_blocks`, `duck_blocks_toc_rows`, `duck_blocks_to_md`. A section
  ends at the next heading of the same or a higher level. Text before the first heading
  is `sections/00-top.md`.
- Code: `duckeye_core::classes::definitions_sql` (the same rule as the outline in the
  apps). Functions, methods, and the types and modules that hold them get a file. Fields,
  enum variants and parameters do not: a 1,271-line Rust file went from 224 files to 76.
  Methods are named `Type.method.rs`. A second item with the same name gets `~2`.

- DOCX, ODT, EPUB and RST: the same section SQL, with panduck's `read_<format>_blocks` in
  place of `read_markdown_blocks`.

Not built: `q/<selector>`, `pages/`, PDF, write-back.

## Measurements

Cloud container, 4 cores. Corpus: a copy of this repo (64 `.md` and `.rs` files, 2.7 MB).
DuckDB v2.0 (`8d78114e`) built from source with markdown, duck_block_utils and
sitting_duck linked in. Script: `bench/measure.py`.

| Measure | Result |
|---|---|
| First look at a file (parse and build all views), median of 64 | 19 ms |
| Same, largest file (`duckeye-app/src/lib.rs`, 82 KB, 76 definitions) | 149 ms |
| Warm `open` + `read` of a view, in-process, median / p95 | 0.10 / 0.13 ms |
| Warm `cat` process on a view, median / p95 | 1.30 / 1.75 ms |
| `cat` process on a real file, for comparison | 1.18 ms |
| `grep -r` over the source tree | 5 ms |
| `grep -r` over the mount, companions hidden | 15 ms, 0 parses, same matches |
| `grep -r` over the mount with `--show`, cold / warm | 2.5 s / 94 ms, 1,763 files instead of 128 |
| Memory: hidden, after the A/B / `--show`, all views built | 70 MB / 199 MB |
| A view after the file is edited | old view for up to 1 s (the attribute TTL), then new |

`--show` confirms the risk in the review: a recursive tool parses every document and sees
14 times the files. Hidden must stay the default.

DOCX and EPUB, on 21 DOCX files and one EPUB that pandoc 3.9 made from `docs/` (400 KB):

| Measure | Result |
|---|---|
| First look at a file, median of 22 | 15.5 ms |
| Same, largest (the 43 KB EPUB, all of `docs/` as one book) | 50 ms |
| Warm `cat` process on a view, median / p95 | 1.09 / 1.42 ms |

A DOCX section keeps Word's paragraph styles as pandoc divs and classes
(`::: {.body-text}`, `{.heading-3}`). `duckeye -S` prints the same, so it is not the
mount's fault, but it adds tokens to every DOCX read. Stripping style classes in
`duck_blocks_to_md` (or a reading-mode option for it) would help both.

### Agent A/B, round 1: plain files against the mount

Six questions, one subagent per question per arm, tools limited to Read, Glob and Grep.
The mount arm got one paragraph that describes `F@/`. Tokens are the subagent's total,
which includes its fixed prompt (about 155k), so the content difference is the gap.

| Task | File | Plain: calls / tokens | Mount: calls / tokens | Token change |
|---|---|---|---|---|
| install flag | docs/installation.md (144 lines) | 1 / 158,884 | 2 / 157,162 | -1.1% |
| two limits | docs/navigation.md (335 lines) | 1 / 162,170 | 2 / 157,922 | -2.6% |
| DOC_CAP, Source | duckeye-core/src/reader.rs (704 lines) | 1 / 176,436 | 2 / 160,954 | -8.8% |
| AppState fields | duckeye-app/src/lib.rs (1,271 lines) | 1 / 178,731 | 2 / 160,984 | -9.9% |
| DuckDB floor | docs/dev/sql-core.md (307 lines) | 1 / 164,252 | 2 / 158,489 | -3.5% |
| AppState::new | duckeye-app/src/lib.rs | 1 / 178,720 | 2 / 160,769 | -10.0% |
| **Total** | | **6 / 1,019,193** | **12 / 956,280** | **-6.2%** |

All 12 answers were right. If the fixed prompt is about 155k, the file content an agent
read fell from about 89k tokens to about 26k on these tasks (about 70% less). That figure
depends on the estimate of the fixed part, so treat it as a rough number. The mount always
costs one more call (the outline), because these files fit in one Read.

### Agent A/B, round 2: the CLI, and DOCX and EPUB

After panduck was built: the six tasks again with the CLI (`duckeye` through Bash, after
reading `skills/duckeye/SKILL.md`), and three new document tasks in all three arms. The
plain arm could use Bash (unzip, python3) on documents. Every answer was right.

| Task | File | Plain | Mount | CLI + skill |
|---|---|---|---|---|
| install flag | installation.md | 1 / 158,884 | 2 / 157,162 | 2 / 165,959 |
| two limits | navigation.md | 1 / 162,170 | 2 / 157,922 | 3 / 166,387 |
| DOC_CAP | reader.rs | 1 / 176,436 | 2 / 160,954 | 6 / 171,330 |
| AppState fields | lib.rs | 1 / 178,731 | 2 / 160,984 | 2 / 166,453 |
| DuckDB floor | sql-core.md | 1 / 164,252 | 2 / 158,489 | 2 / 172,600 |
| AppState::new | lib.rs | 1 / 178,720 | 2 / 160,769 | 2 / 165,798 |
| install flag | installation.docx | 1 / 156,650 | 2 / 156,905 | 2 / 165,013 |
| two limits | navigation.docx | 1 / 160,671 | 2 / 157,798 | 2 / 168,620 |
| .zim notes | duckeye-docs.epub | 1 / 158,071 | 2 / 160,007 | 3 / 167,642 |
| **Total** | | **9 / 1,494,585** | **18 / 1,430,990** | **24 / 1,509,802** |

Cells are calls / subagent tokens. The plain and mount numbers for the first six rows are
from round 1. The CLI questions for those rows were reworded slightly, so compare them
roughly. The CLI's 6 calls on DOC_CAP were partly this build's fault: `-f lines` needs the
`read_lines` extension, which was not built here.

## Limits of this spike

- extensions.duckdb.org and community-extensions.duckdb.org are blocked from this
  container, so DuckDB and three extensions were built from source. cmark-gfm 0.29.0.gfm.13
  (the markdown extension's dependency) was built from source into the container for that.
- panduck was built later, on Teague's yes, with pugixml 1.14 and minizip-ng 4.0.7 from
  source (yyjson is DuckDB's own copy). webbed (HTML) and read_lines were not built.
- The DOCX and EPUB files were made by pandoc from this repo's markdown docs, so they are
  short and cleanly styled. Real Word files will be longer and messier.
- Nine tasks, one run each, files named in the question. `ls`-style discovery was not
  tested. A task that does not name the file would favour the plain arm's Grep.
- Single-threaded FUSE session: one slow parse blocks every other request on the mount.

## Next steps

1. One test could still change the verdict: a large book (hundreds of pages) where one
   Read cannot hold the whole file. If the mount does not clearly win there, drop it.
2. Whatever happens to the mount: strip Word paragraph styles from DOCX markdown output.
   It costs tokens in the CLI too.
3. If the mount is ever revived: threads (or a parse queue), a size limit per file,
   `q/<selector>`, and moving the view builders into `duckeye-core` so the mount is a thin
   front end over the same SQL.

## Build and run

```sh
export DUCKDB_LIB_DIR=... DUCKDB_INCLUDE_DIR=... LD_LIBRARY_PATH=...   # libduckdb 2.0 with the extensions
cargo build --release   # libduckdb with panduck linked in, for DOCX/EPUB
DUCKEYEFS_LOG=1 target/release/duckeyefs SOURCE MOUNTPOINT   # --show lists the F@ folders
python3 bench/measure.py MOUNTPOINT SOURCE
umount MOUNTPOINT
```

With a stock libduckdb, duckeyefs runs `LOAD markdown; LOAD duck_block_utils; LOAD
sitting_duck; LOAD panduck;` at start, so the extensions must be installed for that DuckDB version.
