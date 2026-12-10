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

Keep it as a spike. Do not build it out yet.

- **The mechanics work and are fast.** A warm `cat` of a view takes 1.3 ms. The kill
  line was 100 ms.
- **The agent test does not pass the 20% line as written.** Over 6 tasks, agents that
  used the mount read 6% fewer tokens in total and made twice the tool calls (2 against 1).
  On the three large Rust files the mount saved 9 to 10% of total tokens. On the small
  docs the saving was 1 to 4%. Every answer was right in both arms.
- **The CLI arm was not run.** The `duckeye` script needs panduck for `-S`, and panduck
  could not be built here (see Limits). So this test is "mount against plain files", not
  "mount against `duckeye -S`". The CLI does the same narrowing in one call, so the mount
  is unlikely to beat it.

The case for a mount is narrower than the idea: agents that have only file tools, and
large files. The next step that would change this verdict is in "Next steps".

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

Not built: `q/<selector>`, `pages/`, DOCX/EPUB/PDF, write-back.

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

### Agent A/B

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

## Limits of this spike

- extensions.duckdb.org and community-extensions.duckdb.org are blocked from this
  container, so DuckDB and three extensions were built from source. cmark-gfm 0.29.0.gfm.13
  (the markdown extension's dependency) was built from source into the container for that.
- panduck (pugixml, minizip-ng, yyjson) and webbed (libxml2) were not built: installing
  the dependencies a project lists needs Teague's yes. Without panduck there is no DOCX,
  EPUB or PDF, and no `duckeye -S`, so the "document half is new" claim is not tested.
- Six tasks, one run each, files named in the question. `ls`-style discovery was not
  tested. A task that does not name the file would favour the plain arm's Grep.
- Single-threaded FUSE session: one slow parse blocks every other request on the mount.

## Next steps

1. Build panduck here (needs a yes for its three dependencies), then run the same tasks
   three ways: plain files, mount, and `duckeye -S/-T/-Q` with the skill. That is the test
   the review asked for, and the only one that can change the verdict.
2. If the mount still loses to the CLI, stop. If it wins for file-tool-only agents, add
   `q/<selector>` (lookup-only, `ast_select`) and DOCX through panduck, and move the view
   builders into `duckeye-core` so the mount is a thin front end over the same SQL.
3. Before any real use: threads (or a parse queue), a size limit per file, and direct I/O
   or cache invalidation so an edited file never shows an old view.

## Build and run

```sh
export DUCKDB_LIB_DIR=... DUCKDB_INCLUDE_DIR=... LD_LIBRARY_PATH=...   # libduckdb 2.0 with the extensions
cargo build --release
DUCKEYEFS_LOG=1 target/release/duckeyefs SOURCE MOUNTPOINT   # --show lists the F@ folders
python3 bench/measure.py MOUNTPOINT SOURCE
umount MOUNTPOINT
```

With a stock libduckdb, duckeyefs runs `LOAD markdown; LOAD duck_block_utils; LOAD
sitting_duck;` at start, so the extensions must be installed for that DuckDB version.
