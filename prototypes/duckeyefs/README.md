# duckeyefs: spike results (2026-12-10)

duckeyefs mounts a folder read-only through FUSE. Every file stays as it is. Each markdown
or source file `F` also gets a hidden companion folder `F@/` with duckeye's views as plain
files. The plan came from the Fleet review doc ("duckeyefs: worth one weekend spike").
Round 11 moved the companions to the v0.1.0 layout, a hidden `.@/F/` per file; the
examples below are the older `F@/` layout of rounds 1 to 10.

```text
docs/installation.md@/outline.md                   headings, each with its section file
docs/installation.md@/sections/03-quick-install.md one heading and all that is under it
docs/installation.md@/as/md                        the whole document as markdown
crates/duckeye-app/src/lib.rs@/outline.md          definitions with lines and files
crates/duckeye-app/src/lib.rs@/functions/AppState.new.rs   one definition's source
```

## Verdict

The table is the product, not the mount. Over 11 rounds, plain grep tied every tool on
questions that give a word to search for. The mount and the CLI won where an agent needed a
table: outlines with line ranges, log entries and data files. Where the mount won, the same
table went into the CLI (`-T --tsv`, `-f log --tsv`, `-s --blocks`, PR #85), and the CLI then
tied it. The v0.1.0 layout passed the G2 gate as a mount (round 11c: 16/16 in 19 calls, bar 22) and
in linked mode in a real folder (round 11d: 16/16 in 21 calls).

- **The mechanics work and are fast.** A warm `cat` of a view takes 1 to 1.3 ms. The kill
  line was 100 ms. DOCX and EPUB work through panduck with the same SQL as markdown, and a
  whole 500-page book builds in 1.4 s.
- **Tokens never reached the 20% line.** The mount's best against the CLI was 14%, on the
  data round. On lookups with a word to search for, plain tools were level or ahead.
- **Calls passed the line twice, mostly on logs.** Round 6 (4 calls against 7) and round 8
  (4 against 6). With a log table in the CLI, round 9 was a tie.
- **The tables are right where scripts are fragile.** Plain awk mis-tracked braces on raw
  strings and counted stack lines as errors (rounds 7 and 8). The parsed tables did not.
- **Data files are the mount's clearest lead.** 12/12 in 17 calls, against 21 for the CLI
  and 18 for plain, with 13 to 14% fewer tokens. `bin/duckdb` and `dynamic/.../hits` did most
  of the work. Six candidate features from that round are listed under round 11.
- **The prompt matters as much as the tool.** "Grep first, then read only those lines" cut
  plain agents' content by about 80% on large files. A 1 KB cheat sheet in place of the
  19 KB skill cut the CLI's by about 45%. In round 11, "start with README" cost a call per
  question; naming the paths, with a field count in type views, passed G2.
- **One run per question is noisy.** The same G2 prompt gave 23 and then 19 calls.

Rounds 1 to 4 ended with "shelve it": the mount beat the CLI by 9% at most. Later rounds
kept that token result and found the case for the tables instead.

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

### Agent A/B, round 3: tuned prompts and mixed files

What round 2 wasted, found from the sizes of what each arm read (no transcripts here):

- The CLI agents read the 19 KB skill (about 5k tokens) before a 5 KB file.
- Plain agents read whole files, 82 KB for one struct.
- Mount outlines were long. Each line carried a markdown link or a file path. For the
  Rust book the outline was 45 KB.
- On short files, outline then section is two reads where one would do.

The tuning, the same for every task:

- Plain: "Grep -n first, then Read only the lines you need. DOCX and EPUB are zip files of
  XML." Bash allowed, no duckeye.
- Mount: `DUCKEYEFS_COMPACT=1` (section files are `sections/NNN.md`, an outline line has no
  link: the Rust book outline drops from 45 KB to 20 KB), and "read short files whole, grep
  the outline or `as/md` of long ones". Read-only shell allowed (see below).
- CLI: a 1 KB cheat sheet (`-T`, `-S`, `-s`, `-Q`, `-t md`) in place of the skill.

New files: The Rust Programming Language as one EPUB (460 KB) and one DOCX (540 KB), made
with pandoc from rust-lang/book; CPython's `argparse.py` (2,981 lines); Go's
`net/http/server.go` (4,574 lines); and a folder mixing all of them with markdown.

Content tokens are the subagent's total minus 151,840 (the do-nothing agent). Cells are
calls / content tokens.

| Task | File | Plain | Mount | CLI |
|---|---|---|---|---|
| Rc<T> and threads | rust-book.epub | 3 / 7,304 | 2 / 5,957 | 1 / 7,591 |
| ownership rules | rust-book.docx | 1 / 4,807 | 1 / 5,850 | 1 / 5,922 |
| ArgumentParser defaults | argparse.py | 2 / 4,837 | 1 / 5,648 | 1 / 5,278 |
| DefaultMaxHeaderBytes | server.go | 2 / 5,081 | 2 / 5,152 | 1 / 4,892 |
| which file explains `?` | mixed folder | 1 / 7,580 | 2 / 8,987 | 4 / 14,043 |
| install flag | installation.md | 1 / 4,671 | 3 / 5,224 | 1 / 5,079 |
| DOC_CAP | reader.rs | 1 / 5,293 | 2 / 8,059 | 6 / 10,606 |
| AppState fields | lib.rs | 1 / 5,413 | 2 / 6,617 | 1 / 5,678 |
| **Total** | | **11 / 44,986** | **15 / 51,494** | **16 / 59,089** |

Same three tasks before and after tuning (content tokens):

| Task | Plain | Mount | CLI |
|---|---|---|---|
| install flag | 7,044 → 4,671 | 5,322 → 5,224 | 14,119 → 5,079 |
| DOC_CAP | 24,596 → 5,293 | 9,114 → 8,059 | 19,490 → 10,606 |
| AppState fields | 26,891 → 5,413 | 9,144 → 6,617 | 14,613 → 5,678 |

Notes on round 3:

- The mount agents first had no shell. Agents here have no Grep tool, so a mount agent
  could not search, and the folder task failed ("which file explains `?`"). The table uses
  a rerun with a read-only shell for the epub, docx, go and folder tasks. The python task
  is from the no-shell run.
- The mount prompt is about 200 tokens longer than the plain one. That is in its numbers.
- The CLI listed the 9 fields of AppState right but called them 10.
- About 4.5k tokens of "content" is the same in every arm (the question, one tool call,
  the answer), so the floor for a one-call task is about 4.5k.

Things found in duckeye along the way, worth fixing whatever happens to the mount:

1. The skill is 19 KB. A fresh agent pays about 5k tokens for it before it reads anything.
   A short cheat sheet did the same job here.
2. `-Q '.func#x' -t md` on code prints only the front matter (file, counts), not the code.
3. `-s` and `-Q` on a Rust `const` drop its doc comment. The agent had to print the file
   with line numbers to see it.
4. DOCX output keeps Word paragraph styles as `::: {.body-text}` divs (see above).
5. panduck refuses a whole EPUB when one chapter is not well-formed XML. Pandoc wrote such
   an EPUB from the Rust book's raw HTML; 22 of 26 chapters failed a strict parse. Readers
   such as e-book apps are lenient, so real-world EPUBs will hit this.

### Agent A/B, round 4: questions with no word to search for

Teague asked two things after round 3: whether the tasks favoured grep, and whether the
agents were using the tools well. Round 4 asks four questions that need structure, not a
search term, and each agent lists every command it ran.

The mount gained `search/WORDS`: `cat 'X@/search/reference+count'` lists the lines that hold
all the words, each tagged with its section (documents) or innermost definition (code). The
mount prompt said to search when a word is known and read the outline only for structure.

| Task | File | Plain | Mount | CLI |
|---|---|---|---|---|
| chapter with the most headings | rust-book.docx | 3 / 6,000 | 2 / 5,322 | 2 / 5,216 |
| sections of chapter 15 | rust-book.epub | 3 / 20,838 | 3 / 6,567 | 3 / 7,179 |
| 3 longest ArgumentParser methods | argparse.py | 2 / 5,723 | 3 / 5,737 | 3 / 6,419 |
| 3 longest functions | server.go | 1 / 4,809 | 1 / 4,865 | 3 / 5,983 |
| **Total** | | **9 / 37,370** | **9 / 22,491** | **11 / 24,797** |

All 12 answers were right. What the command lists showed:

- Nobody read a whole outline. Every mount and CLI agent piped the outline into grep or awk.
  Plain agents did the same with `awk` on the source and got the Go answer in one call.
- The mount's lead comes almost all from the EPUB task. The plain agent printed the EPUB's
  `nav.xhtml` (about 15k tokens). Without that task the three arms are within 7%.
- The CLI agents lost calls to my cheat sheet. It said to always add `-t md`, and
  `-T -t md` is an error, so 4 of 4 CLI agents spent a call on it. `-T` on code also shows
  no line numbers, so the Go agent fell back to awk.
- The mount beat the CLI by 9%. The kill line is 20%.

Two more duckeye fixes from this round: let `-t` go with `-T` (or ignore it), and print line
ranges in `-T` for code, as the mount's outline does.

### Agent A/B, round 5: named paths and search (Teague's pick)

Teague asked for paths an agent can guess, so it can skip the outline. `DUCKEYEFS_NAMED=1`
gives each file:

```text
X@/sec/<key>.md        a heading and everything under it; key = the heading's {#id}, else its
                       title in lowercase with dashes; a repeated key gets its parent's in front
                       (getting-started.summary)
X@/ast/fn/<name>       a function or method with line numbers; Go methods carry the receiver
                       (conn.serve), so the 33 name clashes in server.go are gone
X@/ast/fn/<name>.md    a header and the code;  <name>.go / .py: the bare code
X@/ast/type/<name>     classes, structs, interfaces
X@/search/WORDS        each hit names the file to read: "L2031 ast/fn/conn.serve: ..."
```

Part of a name works when only one thing matches (`ast/fn/serve`, `sec/refutability`).
When several match, the file lists their paths. `.md` and `.go`/`.py` forms are made when
first read, so `ls` shows each definition once.

8 lookups that name a function or a heading but not where it is: 4 in Go and Python, 4 in
EPUB, DOCX and markdown. One agent per question per approach, 24 agents in all.

| | Right | Calls | Content tokens | Code (4) | Docs (4) |
|---|---|---|---|---|---|
| Plain files | 8 / 8 | 9 | 42,577 | 21,320 | 21,257 |
| Mount, named paths | 8 / 8 | 8 | 45,986 | 21,598 | 24,388 |
| CLI | 8 / 8 | 8 | 45,876 | 22,015 | 23,861 |

- **The named paths worked.** All 8 mount agents read the right file on their first guess,
  with no outline read. Two guessed only part of a key (`reference-counted-smart-pointer`,
  `refutability`), and it resolved.
- **But plain tools did as well.** When the question names the thing, one `grep -A` or
  `sed` finds and prints it in one call. 23 of 24 agents used one call. Plain needed a
  second call once.
- **Plain read less on documents.** One mount agent read the whole 4.8 KB refutability
  section. The other grepped the Rc section with 2 to 4 lines of context and got 3.7 KB.
  The plain agent on the same question used `grep -o` on the unzipped EPUB and got 0.4 KB,
  only the sentence it needed.
- **The prompts were not the same length.** The mount's instructions were about 180 tokens
  longer than plain's, and the CLI's about 90. Taking that out leaves the mount at about
  44.6k and the CLI at about 45.1k, against plain's 42.6k. The order does not change.

Named paths make the mount as good as the CLI's `-Q` and `-S`, not better. For lookups by
name, neither beats a well-prompted grep. The 20% line is not met.

### Agent A/B, round 6: composition with .json and .tsv views (Teague's pick)

Teague's idea: views in `.json` and `.tsv` make jq and awk useful at once, and composing
them should cut tokens and time. New views on the mount (`DUCKEYEFS_NAMED=1`):

- `X@/outline.tsv` and `X@/outline.json` for documents (key, level, title, words, path) and
  code (name, kind, start, end, lines, path). The .json has one object per line.
- A plain-text log reader for `X.log`: `X@/outline.md` (counts by level and source) and
  `X@/as/tsv`, `X@/as/json` (line, time, level, source, message, with stack lines joined
  to their entry).

Four tasks, each run once with the mount, the CLI and plain tools (12 agents). T1 and T2
span several files, where one glob pipeline should win. The CLI has no log reader in this
build (duck_hunt is not built), so its T3 and T4 agents used plain tools on the log.

| Task | Mount | CLI | Plain |
|---|---|---|---|
| T1 five longest functions, argparse.py + server.go | 1 call, 5.4 s | 2 calls, 19.7 s | 1 call, 12.5 s |
| T2 headings per level, 2 .md + 2 .docx | 1 call, 5.4 s | 1 call, 6.7 s | 1 call, 6.6 s |
| T3 ERROR entries per hour, app.log | 1 call, 5.4 s | 2 calls, 9.5 s | 2 calls, 11.7 s |
| T4 source with most WARN+ERROR, app.log | 1 call, 4.9 s | 2 calls, 6.5 s | 2 calls, 5.5 s |
| **Right answers** | 4 of 4 | 4 of 4 | 4 of 4 |
| **Calls** | 4 | 7 | 6 |
| **Wall-clock, summed** | 21.1 s | 42.4 s | 36.4 s |
| **Total billed tokens** | 629,789 | 631,442 | 631,677 |
| **Content tokens** (billed minus a do-nothing agent) | 22,429 | 24,082 | 24,317 |

- **Time and calls: the mount won.** Every mount agent answered in one pipeline, with no
  look at the file first. The others spent a call on `head` to learn the format, or (CLI
  T1) on a sample of the JSON. Summed time was half the CLI's and 58% of plain's.
- **Tokens: the mount won, but by less than 20%.** Content tokens were 7% under the CLI and
  8% under plain. The mount's prompt was about 135 tokens longer than plain's; taking that
  out makes it about 10% under plain. Total billed tokens differ by 0.3%, because each
  agent's fixed overhead (about 152k) is far larger than the work.
- **Plain got T1 right with a fragile script.** Its one call was a 600-character awk that
  guessed function ends from Python indentation and Go closing braces. It matched here.
  The mount's T1 was `awk` over two `outline.tsv` files and needed no guess.
- **The log trap caught no one.** `grep -c ' ERROR '` counts 270, because 43
  "Caused by: ERROR 1205" stack lines also hold the word. All agents split fields with awk
  and got 227. The CLI and plain agents checked for this with extra calls; the mount
  agents did not need to, because stack lines are joined to their entry.
- **One run each, run at the same time.** Times are noisy, and 12 agents ran at once. The
  call counts and the T1 script are the firmer evidence.

Composition makes the mount faster and simpler, which supports Teague's idea. It does not
reach the 20% token line on these tasks, because the tasks are small next to the fixed
cost of an agent. The saving should grow with the number of files a glob covers, which
these tasks did not test (2 to 4 files each).

### Agent A/B, round 7: composition across 10 to 25 files (Teague's pick)

The same views as round 6, on more files: 22 Rust files and 25 markdown files from this
repo (flattened into one folder), and 12 daily logs (53k lines, made by a script with a
seed). Four tasks, one agent per task for each approach, 12 agents.

| Task | Mount | CLI | Plain |
|---|---|---|---|
| M1 five longest functions, 22 .rs | right, 1 call, 7.7 s | right, 3 calls, 84.6 s | **wrong**, 1 call, 11.6 s |
| M2 three longest ## sections, 25 .md | order right, **word counts 1.6 to 2.3x too high**, 1 call, 11.2 s | **wrong**, 1 call, 67.4 s | right, 1 call, 7.4 s |
| M3 three days with most ERROR, 12 logs | right, 1 call, 5.6 s | right, 2 calls, 9.5 s | right, 2 calls, 8.3 s |
| M4 source with highest ERROR share, 12 logs | right, 1 call, 5.8 s | right, 3 calls, 12.9 s | right, 3 calls, 13.6 s |
| **Right answers** | 3.5 of 4 | 3 of 4 | 3 of 4 |
| **Calls** | 4 | 9 | 7 |
| **Wall-clock, summed** | 30.3 s | 174.4 s | 41.0 s |
| **Content tokens** | 21,992 | 24,479 | 22,545 |
| **Total billed tokens** | 629,352 | 631,839 | 629,905 |

- **Tokens: no real gap from plain tools.** The mount used 2.5% fewer content tokens than
  plain, about 5% with its longer prompt taken out, and 10% fewer than the CLI. More files
  did not widen the gap, because a pipeline that aggregates prints a few lines whatever
  the number of files. Plain tools compose too.
- **Correctness: this is where the mount's structure paid.** Plain M1 tracked braces with
  awk and was thrown by raw strings: it gave 218 lines to a 3-line test. The mount's
  `lines` column needed no guess. The CLI's M1 was right but took 85 s, one process per
  file.
- **The mount's M2 miss was my naming.** `words` already includes subsections. The agent
  assumed it did not, added the subsections again, and got 1.6 to 2.3 times the real
  counts. The order happened to stay right. A column name like `words_total` would have
  stopped this.
- **The CLI's M2 miss:** `-S 'Design'` matched the document's title, "Android App Design",
  and returned the whole file (3,039 words).
- **Time: the mount was fastest** (30 s), plain next (41 s); the CLI was slow (174 s)
  because it starts duckeye once per file.

Composition is the right way to work on many files, but it does not need the mount to save
tokens: plain awk over raw files used about as many. What the mount adds is a parsed table
that is right without a fragile script, and speed. Teague's token hypothesis is not
supported by this test.

### Agent A/B, round 8: the new layout, and a many-file table in the CLI (Teague's pick)

Teague asked for two changes, then the round 7 test again on the same files and questions.

**The mount's new layout** (`DUCKEYEFS_LAYOUT=2`). Each `X@/` now holds one file per model,
named by model and format, plus small scripts:

```
README.md@/                    app-2026-11-07.log@/       duckeye-core-viz.rs@/
  doc.md                         log.tsv                    outline.tsv
  outline.tsv  outline.json      log.json                   outline.json
  outline.md                     outline.md                 ast/fn/<name>
  sec/<key>.md                   bin/search                 bin/search
  bin/search  bin/select         bin/select                 bin/select
```

- The model names are `doc`, `data`, `ast`, `log` and `transcript`. `as/md` is now `doc.md`,
  `as/tsv` and `as/json` are now `log.tsv` and `log.json`.
- `X@.md` and `X@.tsv` are short names for the first model with that format. They resolve
  on lookup but are not listed, so **globs do not match them**: `ls *.md@.md` finds nothing.
  Use `*.md@/doc.md` in a glob, or a loop over the files.
- `bin/search WORDS...` reads the hidden `search/` view; `bin/select SELECTOR` runs
  `duckeye -Q` on the source file. Both are mode 0555.
- The outline's `words` column is now `words_incl_subsections`, after the round 7 miss.

**The CLI's table.** `duckeye -T --tsv FILE...` (or `--jsonl`) gives one outline table over
any number of files in one DuckDB process: `file kind level name start end lines
words_incl_subsections`. Documents give headings with word counts; code gives definitions
with line ranges. It is about 1.2 s for 47 files.

| Task | Mount | CLI | Plain |
|---|---|---|---|
| M1 five longest functions, 22 .rs | right, 1 call, 7.8 s | right, 1 call, 8.4 s | **wrong**, 1 call, 12.7 s |
| M2 three longest ## sections, 25 .md | right, 1 call, 6.1 s | right, 1 call, 6.4 s | right, 1 call, 9.5 s |
| M3 three days with most ERROR, 12 logs | right, 1 call, 5.3 s | right, 2 calls, 11.0 s | **wrong**, 1 call, 6.2 s |
| M4 source with highest ERROR share, 12 logs | right, 1 call, 5.7 s | right, 2 calls, 10.1 s | right, 3 calls, 15.2 s |
| **Right answers** | 4 of 4 | 4 of 4 | 2 of 4 |
| **Calls** | 4 | 6 | 6 |
| **Wall-clock, summed** | 24.9 s | 35.9 s | 43.5 s |
| **Content tokens** | 22,471 | 23,637 | 45,096 |
| **Total billed tokens** | 629,831 | 630,997 | 652,456 |

- **The CLI table closed the gap on documents and code.** M1 and M2 were one call each for
  both the mount and the CLI, with about the same tokens and time. In round 7 the CLI took
  85 s and 67 s on these, and got M2 wrong.
- **The rename fixed M2 for the mount.** All three counts match the answer key.
- **The mount's remaining edge is logs**, and only because this CLI build has no log
  reader. The CLI agents used awk on the raw logs for M3 and M4, and were right with one
  extra call each.
- **Plain tools missed two.** M1: brace matching broken by raw strings again (218 lines for
  a 3-line test). M3: `grep -c ' ERROR '` also counted `Caused by: ERROR` stack lines and
  gave 11-03 711, 11-07 710, 11-10 683. The real counts are 11-07 337, 11-03 326, 11-10 310, so the first day was wrong too.
- **Plain M4 used 3 calls and 21,000 more tokens** looking at the log format first. That one
  agent makes most of the plain total; with it set aside, tokens are level across all three.
- Against the CLI, the mount used 33% fewer calls and 31% less time, which passes the 20%
  line on calls. But the whole difference comes from M3 and M4, the log questions, where
  the CLI has no reader. On tokens it was 5% better, under the line.

Round 8 says the table is what matters, not where it comes from. With `-T --tsv`, the CLI
equals the mount on documents and code. A `--log` reader in the CLI (duck_hunt) would
likely close the last gap.

### Agent A/B, round 9: a log reader in the CLI (Teague's pick)

Round 8 left the mount ahead only on logs, because the CLI had no log reader. So I built
duck_hunt (commit ce4c47a, from source, statically linked into the same DuckDB build) and
added `duckeye -f log --tsv FILE...` (or `--jsonl`): one table over many logs, one row per
entry, `file line time level source message`, in one DuckDB process (about 1 s for the 12
logs). `-f log:FORMAT` picks any duck_hunt format. With none, it tries duck_hunt's `auto`,
and where that finds nothing (as for these logs), a plain `TIME LEVEL source: message` line
pattern. Then the two log questions again, one agent per question for each approach.

| Task | Mount | CLI | Plain |
|---|---|---|---|
| M3 three days with most ERROR, 12 logs | right, 1 call, 4.6 s | right, 1 call, 5.7 s | right, 2 calls, 8.4 s |
| M4 source with highest ERROR share, 12 logs | right, 1 call, 4.9 s | right, 1 call, 6.0 s | right, 2 calls, 11.9 s |
| **Calls** | 2 | 2 | 4 |
| **Wall-clock, summed** | 9.6 s | 11.7 s | 20.4 s |
| **Content tokens** | 10,607 | 10,273 | 11,721 |

- **The CLI now ties the mount on logs.** Same calls, 3% fewer tokens, about 1 s slower in
  total. Each CLI agent wrote one pipeline, like the mount agents.
- **With rounds 8 and 9 together, the gap is gone.** On all four many-file questions the
  mount and the CLI both used one call per question and got every answer right.
- **Plain tools were right this time.** Both plain agents looked at the format first, so
  they took 2 calls each. In round 8 the plain M3 agent used grep and got it wrong. One
  run each, so this is noise in how carefully a plain agent checks.
- One difference stays: the mount's `log.tsv` joins stack-trace lines to their entry, and
  the CLI's table drops them (duck_hunt's line pattern skips lines that do not match). It
  did not matter for these questions.

The useful product is the table, not the mount: `-T --tsv` and `-f log --tsv` in the CLI
give agents the same one-pipeline answers. The mount adds nothing on these tasks that the
CLI does not.

### Agent A/B, round 10: block search and short prompts, rounds 3 and 5 again (Teague's pick)

Teague asked to improve the search-first and lookup-by-name cases, then rerun rounds 3
and 5. Two changes:

- **Search returns the block, not the section.** The mount's `bin/search WORDS` prints
  each block (paragraph, list, code fence) that holds all the words, with its section file
  and line range: `sec/installer-options.md L3-21:` and then the block. On code it prints
  each line with its definition and range: `L1033 ast/fn/Server.maxHeaderBytes (L1029-1034)`.
  The CLI got the same as `duckeye -s 'WORDS' --blocks FILE...`: each matching block with
  its heading (`§ Ownership Rules: ...`), or each code line with its definition and range,
  over many files in one DuckDB process (about 1 s for the 10 files).
- **Short prompts.** Each approach got about 60 words: what its tools do, nothing more.
  The CLI prompt no longer says to add `-t md`.

The round 3 and round 5 questions and prompts were not saved word for word, so I rebuilt
them: 8 search-first questions (the file is not named) and 8 lookups by name, over the
same files (the round 3 mixed folder, plus `installation.md`, `reader.rs` and the app's
`lib.rs`). I checked every answer by hand first. Compare the three approaches inside this
round, not with the old rounds. One agent per question for each approach, 48 in all, run
16 at a time. The questions, answer keys, prompts and results are in `bench/round10/`.

| | Mount | CLI | Plain |
|---|---|---|---|
| **Round 3 questions right** | 8/8 | 7.5/8 | 8/8 |
| **Round 5 questions right** | 8/8 | 8/8 | 8/8 |
| **Calls** | 22 | 29 | 28 |
| **Wall-clock, summed** | 81.7 s | 133.2 s | 90.3 s |
| **Content tokens** | 99,773 | 98,685 | 94,522 |

- **Every approach now answers these questions.** The one miss: a CLI agent listed the 9
  `AppState` fields and then called them 10.
- **The mount is fastest and uses the fewest calls**: 1.4 calls per question, and 12 of 16
  questions in one call. The block search gave the answer and its place in one read.
- **The CLI is slowest.** Its calls are about as many as plain tools, and each `duckeye`
  run starts DuckDB and loads extensions (about 1 to 2 s each).
- **Plain tools used the fewest tokens, by about 5%.** These questions all have a word to
  grep for, which is where plain tools are strongest. The token differences are small
  next to the prompt and system cost every agent pays.
- **Where the places differ:** for DOCX and EPUB, plain agents gave line numbers in the
  unzipped XML ("paragraph 1734 of word/document.xml"). Mount agents gave the section
  file and its lines, and CLI agents the heading. Only the last two help a person find it.

So block search and short prompts fixed what Teague asked about: no wrong answers from
the mount, fewer calls, no whole sections read. They did not make duckeye cheaper than
grep on questions that grep can answer.

### Round 11: the v0.1.0 layout (G2 gate) and a data round

Teague asked to rerun the round 10 test on a build of the v0.1.0 spec
(`docs/dev/duckeyefs-v0.1.0.md` on `spec/duckeyefs-v0.1.0`), and to add a separate round
over data files to find duckeye features worth adding. `src/main.rs` now builds that
layout: one hidden `.@/` folder per directory (decision D8), with `.@/F/` for file `F` and
`.@/.@/` for the folder itself. Each holds `README.md`, `outline.tsv`, the kind folders
(`ast/fn`, `ast/type`, `ast/var`, `ast/mod`, `doc/sec`, `doc/code`, `log/...`, `data/...`),
`dynamic/` and `bin/` (`search`, `select`, `duckeye`, `duckdb`). Questions, keys, prompts
and results are in `bench/round11/`.

**G2: round 10's 16 questions again.** The same 16 questions and answer keys, on
`/tmp/r10`. CLI and plain were run again in the same hour, because agent run times moved a
lot between sessions. The mount was run with three prompts:

- **A**: "Start with `.@/F/README.md`", then the main views.
- **B**: the main views named directly, plus "each folder's README.md lists more".
- **C**: the round 10 mount prompt with the new paths, nothing about README.md.

| | Mount A | Mount B | Mount C | CLI | Plain | Round 10 mount |
|---|---|---|---|---|---|---|
| **Right** | 15.5/16 | 15.5/16 | 15.5/16 | 16/16 | 16/16 | 16/16 |
| **Calls** | 27 | 27 | 24 | 25 | 28 | 22 |
| **Content tokens** | 104,334 | 89,155 | 92,655 | 100,845 | 108,999 | 99,773 |
| **Wall-clock, summed** | 214.2 s | 89.3 s | 68.7 s | 151.9 s | 99.2 s | 81.7 s |

- **G2 does not pass as written.** The bar was "no worse than round 10's mount: 22 calls,
  16/16". The best prompt (C) got 24 calls and 15.5/16.
- **The half point is the same slip three times.** Every mount agent on 3.8 listed the 9
  `AppState` fields and then said 10. CLI and plain agents said 9 this time. In round 10 a
  CLI agent made this slip. The struct view shows 20 lines with comments between the
  fields; a field count in the view would stop it.
- **The extra calls are mostly from the prompt.** Telling agents to start with README.md
  (A) costs about one call per question it is used on. With the round 10 wording (C) the
  mount is 2 calls behind round 10, and 1 call and 8% of tokens ahead of the CLI. One run
  per question, so a difference of 2 calls is inside the noise (B and C differ by 3).
- **The CLI got better.** 25 calls against 29 in round 10, from `-s --blocks` and `-T
  --tsv` (PR #85).
- **Wall-clock is not comparable between runs.** Mount A took 214 s and Mount C 69 s with
  the same mount; it is agent and host time, not the tool.

**Data round: 12 questions over 8 data files.** The files are made up and the answers were
checked with DuckDB and Python first: `sales.csv` (120 orders), `inventory.tsv` (a
`units/case` column), `suppliers.csv` (Latin-1, with "Zürich"), `events.parquet`,
`users.json` (nested `address.city`, `tags` list), `logs.jsonl` (nested `http.status`),
`config.yaml` (a list of services), `budget.xlsx` (sheets Q1 and Q2, `Total` rows that are
formulas with no stored value).

| | Mount | CLI | Plain |
|---|---|---|---|
| **Right** | 12/12 | 12/12 | 12/12 |
| **Calls** | 17 | 21 | 18 |
| **Content tokens** | 60,226 | 69,746 | 69,201 |
| **Wall-clock, summed** | 59.4 s | 78.9 s | 99.8 s |

- **The mount did best on every measure**: 13% fewer tokens than the other two, and 11 of
  12 questions in one or two calls (8 in one). `bin/duckdb` and `dynamic/in:COL/text:WORDS/hits` did
  most of the work.
- **The CLI got there by leaving duckeye** on 3 questions: Latin-1 CSV (D6), YAML (D11)
  and XLSX (D12). The last two are this container's fault: the yaml and excel DuckDB
  extensions cannot be downloaded here. The mount reads YAML and XLSX through a Python
  stand-in (`tools/data_stand_in.py`) for the same reason; installing the build
  dependency `libyaml-cpp-dev` was refused, and I did not build the extensions instead.
- **Plain tools were slow on Parquet**: no Parquet library, so one agent read the file
  footer by hand (D7, 32 s; D8, 17 s).

**Gaps found, as candidate features** (each with the question that showed it):

1. **CLI: fall back from UTF-8 for CSV** (D6). `duckeye -d suppliers.csv` stops with
   "This file is not utf-8 encoded". The app and the mount already retry as Latin-1.
2. **CLI: a query over the file** (D1, D7, D10). The CLI filters rows (`-w`) and columns
   (`-c`) but cannot group or count, so agents piped its JSON into jq or Python. A
   `--sql 'SELECT ... FROM data'` option, like the mount's `bin/duckdb`, would make these
   one call.
3. **Nested fields as paths** (D9, D10, D11). `data.tsv` shows a struct as
   `{'city': Lisbon, 'zip': 96506}`, `data/col/` has `address` but not `address.city`, and
   `dynamic/in:address.city/...` does not exist. Flattening to dotted columns
   (`address.city`, `http.status`) in the tables, `data/col/` and `in:` would cover it.
4. **Lists in YAML and JSON documents as rows** (D11). `config.yaml` reads as one row with
   a `services` list. A view per top-level list (`data/list/services`) with one row per
   item would answer "which service is on port 8443" with one read.
5. **Spreadsheet formulas** (D12). A formula cell with no stored value reads as empty in
   every approach, so the `Total` row is blank and agents add the column up themselves.
   Showing the formula text (`=SUM(C2:C6)`), or marking the cell as a formula, would at
   least say why it is empty.
6. **Clearer error for a missing extension** (D11, D12). The CLI shows DuckDB's "Extension
   not found"; it could say "run `duckeye --init`".
7. **A field count in type views** (G2, 3.8). See above.

#### Round 11b: G2 fix and rerun

Teague chose to fix and rerun. Two changes, then the 16 round 10 questions again, one fresh agent each:

- **A field count in type views.** `ast/type/AppState` now starts with
  `# AppState: struct, lines 32-51, 9 fields: conn, last, ...`. The `.md` view says the same.
- **Prompt MOUNT-D** (in `bench/round11/arms.txt`): the round 10 wording with three facts added. It names
  `ast/type/<Name>` and says its first line counts the fields, gives method keys as `Type.name`, and says
  the first words of a heading are enough for `doc/sec/<slug>`.

| Arm | Right | Calls | Time, summed |
|---|---|---|---|
| Round 10 mount (the bar) | 16 / 16 | 22 | 81.7 s |
| Round 11 mount C | 15.5 / 16 | 24 | 68.7 s |
| **Round 11b mount D** | **16 / 16** | **23** | **74.8 s** |

- **Right answers: fixed.** The AppState agent read the count from the type view's first line.
- **Calls: one over the bar.** 5.6 guessed `doc/sec/rc<t>,-the-reference`, which missed, because the key
  drops the `<` and `>` (`rct-the-reference-...`). After the run, a last-try match on letters and digits
  only was added to key lookup, so that guess now opens the section. It was not rerun, so 22 is likely
  but not measured. 3.5 (3 calls) is a search across files with no name to guess, the same as round 10's 2
  give or take one.
- **Tokens are not compared.** The agent wrapper for 11b was not the same text as round 10's, and every
  one-call answer cost about 1.5k more, including the minimum. Content tokens were 113,433 (results in
  `bench/round11/results-rerun.tsv`).
- **One run each.** A one-call difference on 16 single runs is within noise; round 10 and round 11 C
  differ by 2 on the same layout ideas.

#### Round 11c: rerun on the key-fix build

Teague chose to rerun all 16 on the build with the letters-only key fallback. Same prompt (MOUNT-D), same
mount, one fresh agent each. Results in `bench/round11/results-rerun2.tsv`.

| Arm | Right | Calls | Content tokens | Time, summed |
|---|---|---|---|---|
| Round 10 mount (the bar) | 16 / 16 | 22 | 99,773 | 81.7 s |
| Round 11b mount D | 16 / 16 | 23 | 113,433 | 74.8 s |
| **Round 11c mount D, key fix** | **16 / 16** | **19** | **118,277** | **122.4 s** |

- **G2 passes:** 16 of 16 right in 19 calls, against 22.
- **The key fix was not what saved the calls.** The Rc agent (5.6) used `bin/search strong_count` this
  time, not a section key. The 4 calls saved were 3.5 (3 to 1), 3.8 (2 to 1) and 5.6 (2 to 1).
  The same prompt on the same files gave 23 and then 19. That spread is noise.
- **Time and tokens are not a fair comparison.** All 16 ran at once and each took about 7 s even for one
  call, against 3 to 5 s in 11b, so the machine was busier. 3.5 read a 12.7k search result in one call
  where 11b read less over three.

#### Round 11d: G2 in linked mode

The spec (decision D9) put linked mode in the beta, so G2 had to pass again on it. The 16
files were copied to a real folder, `/tmp/g2l`, and `duckeyefs link /tmp/g2l` wrote one `.@`
link to the per-user server. The prompt was MOUNT-D with `/tmp/g2l` in place of `/tmp/m12`.
One fresh agent each, all 16 at once, on a cold server. Results in `bench/round11/results-linked.tsv`.

| Arm | Right | Calls | Content tokens | Time, summed |
|---|---|---|---|---|
| Round 10 mount (the bar) | 16 / 16 | 22 | 99,773 | 81.7 s |
| Round 11c mount D, key fix | 16 / 16 | 19 | 118,277 | 122.4 s |
| **Round 11d linked, real folder** | **16 / 16** | **21** | **110,709** | **160.0 s** |

- **G2 passes in linked mode:** 16 of 16 right in 21 calls, against 22. The agents read the
  same paths through a link in a real folder; none had trouble with the link.
- **Calls are counted from the tool-use count**, as in 11c. The agents' own CALLS lines
  counted their final reply as well, one more each.
- 3.1, 3.2, 3.3, 3.5 and 5.2 took 2 calls; the rest took 1.

## Limits of this spike

- extensions.duckdb.org and community-extensions.duckdb.org are blocked from this
  container, so DuckDB and three extensions were built from source. cmark-gfm 0.29.0.gfm.13
  (the markdown extension's dependency) was built from source into the container for that.
- panduck was built later, on Teague's yes, with pugixml 1.14 and minizip-ng 4.0.7 from
  source (yyjson is DuckDB's own copy). webbed (HTML) and read_lines were not built. duck_hunt (commit ce4c47a) was built for round 9 on
  Teague's pick.
- The DOCX and EPUB files were made by pandoc from this repo's markdown docs, so they are
  short and cleanly styled. Real Word files will be longer and messier.
- 55 tasks over nine rounds, 16 questions in round 10 and 28 in round 11, mostly one run each. Only one task asked the agent to find the
  file. Real sessions ask many questions per agent, which spreads the fixed costs.
- Single-threaded FUSE session: one slow parse blocks every other request on the mount.

## Next steps

1. **Review and merge PR #85** (CLI `-T --tsv`, `-s --blocks`, `-f log --tsv`). These give
   agents with a shell most of what the mount gave, with no mount. Teague's review.
2. **Beta publish of the v0.1.0 mount and linked mode.** G2 passed in both (rounds 11c and 11d). It also waits on G3 (the
   parity PRs merged), G4 (CI) and Teague's yes.
3. **Data-round features**, in the order that helps the CLI and the mount alike:
   Latin-1 retry for CSV in the CLI, a `--sql` query over the file, nested fields as dotted
   paths, top-level lists as rows, spreadsheet formulas or a mark on cells with no saved
   value, and a missing-extension error that points to `duckeye --init`. The field count in
   type views is built (round 11b).
4. **Cut the CLI's start-up time.** Each run starts DuckDB and loads extensions, about 1 to
   2 s, which made it the slowest arm in round 10.
5. **Ship a short cheat-sheet form of the duckeye skill**, and put "search first, then read
   only what you need" in agent prompts that read large files.
6. **Later (Teague's idea, not for the beta): plugins.** Let other tools add their own
   views and `bin/` programs to a companion folder, as duckdb_mcp lets tools add their
   own functions.
7. **Still open:** a round with Read-only agents (no shell), the one case where the mount
   should win clearly, and repeats of each question to measure noise.

The round-by-round notes that used to be here are in each round's section above.

## Build and run

```sh
export DUCKDB_LIB_DIR=... DUCKDB_INCLUDE_DIR=... LD_LIBRARY_PATH=...   # libduckdb 2.0 with the extensions
cargo build --release   # libduckdb with panduck linked in, for DOCX/EPUB
DUCKEYEFS_LOG=1 target/release/duckeyefs SOURCE MOUNTPOINT   # --show lists the F@ folders
DUCKEYEFS_COMPACT=1 target/release/duckeyefs SOURCE MOUNTPOINT   # short outlines, sections/NNN.md
DUCKEYEFS_NAMED=1 DUCKEYEFS_COMPACT=1 target/release/duckeyefs SOURCE MOUNTPOINT   # sec/<key>.md, ast/fn/<name>
target/release/duckeyefs SOURCE MOUNTPOINT   # round 11 and later: the v0.1.0 .@/ layout
python3 bench/measure.py MOUNTPOINT SOURCE
umount MOUNTPOINT
```

With a stock libduckdb, duckeyefs runs `LOAD markdown; LOAD duck_block_utils; LOAD
sitting_duck; LOAD panduck;` beside the mount, so the extensions must be installed for that DuckDB
version. The mount is ready at once; the first build waits for the loads.

## Writing (`--write`)

Writes are off unless the server starts with `--write=edit` or `--write=views`. Without one of them
the mount is read-only:

- `--write=edit`: `.@/FILE/edit/` holds one file for each unit, with its exact source lines.
- `--write=views`: the `fn/`, `type/` and `sec/` views show the exact source lines.

Write a unit file in place, and close it. The new text replaces the unit in the source file.
Units: Python, Rust and Go functions, methods, classes and structs, and Markdown sections.
A refused write fails the `close`, and the source does not change. The log says why.

| Error | Cause |
|---|---|
| `EINVAL` | more syntax errors, the unit is gone or changed kind, an open code fence, a changed heading level |
| `ESTALE` | the source changed after the open |
| `ELOOP` | the source, or a folder on its path, is a symbolic link |
| `EACCES` | this view takes no writes |
| `EROFS` | no `--write`, a real file, or a new or removed name |

The server keeps one copy of the old file in its cache folder. The new file does not keep
the old owner or extended attributes, and it has a new inode. `sed -i` fails, because it
needs a new file in a read-only folder.

### Known limits

- A shell redirect (`>`) exits 0 when the mount refuses the write, so a script cannot tell. The source is unchanged. (measured)
- A grouped redirect can commit its first part. (measured)
- After a Rust rename, the old unit path gives `ENOENT` although the write landed. (measured)
- Two writers at once: the later commit is refused (`ESTALE`). Under a redirect it is lost silently. No corruption. (measured)
- A crash between the temp file and the rename leaves a `.duckeyefs-<pid>-<fh>.tmp` in the folder. (inferred, not run)
- An external write in the short window before the rename is lost. (inferred)
- `touch` on a writable view returns success and has no effect. (measured)

## Folder layouts (`--layout ab|a|b|c`)

For a direct mount; `serve`, `link` and `mount` use `a`. `ab` is the default.

**`ab`** (default) shows the same companions twice. `DIR/.@/FILE/` is the short, hidden name. `DIR/@parsed/FILE/` is a visible
name for the same folders, with the same names inside. The mount root also shows a generated `AGENTS.md`, so an agent that
reads that file first learns where the parsed copies are. A real `AGENTS.md` or a real `@parsed` in the source wins: the
generated one is not listed (a real `@parsed` does not turn `.@` off). The reason: in the naming test (2026-12-23) a visible
folder name made no measured difference, while a root `AGENTS.md` and one told sentence raised discovery. The `AGENTS.md` text
(109 words):

> # Parsed copies of files
>
> Every folder here has an `@parsed/` entry. For each raw file it holds a folder of parsed copies, for example `@parsed/FILE/`. The parts of the file are plain text: sections of a document, sheets of a workbook, levels of a log, functions of a source file. Read `@parsed/FILE/outline.tsv` first.
>
> The raw file may be hard to read, or read-only. Read the parsed copy instead. To change a file, edit its parsed copy, not the raw file. The change is applied to the raw file for you. If the mount is read-only, the write is refused.
>
> `.@/` is a short name for the same folders.

**`a`** is `.@/` only, as before. **`b`** uses `DIR/_views/FILE/`, with the folder's own views in `_views/folder/`. **`c`** uses
`DIR/FILE.views/`, with the folder's views in the hidden `DIR/.views/`. `b` and `c` (experimental) use plain folder names
(`sections/`, `functions/`, `query/`), do not list `as/`, and have a `README.md` in every folder.

In `b`, a real entry named `folder` wins that name, as a real `README.md` does: `_views/folder/` then holds the views of that file or
folder, and the folder's own tables are at `.@/.@/`. `.@` answers by name in `b`, and is not listed. In `c`, a real file `X.views` hides the
views of `X`, as a real `.@` does in `a`.

### Known limits of the layouts

- `@parsed` (and `.@`, and every entry of `b` and `c`) is a link, so `ls` and `tree` show it, but `rg --files`, `find` and
  `grep -r` do not enter it. Name the folder to search it: `rg TEXT @parsed` works. (measured: `rg --files` listed the
  root `AGENTS.md` and the source files, no file below `@parsed`.)
- `AGENTS.md` is a plain file, so file lists show it. It sits at the mount root only.
