# duckeye reference

The full reference behind `SKILL.md`. Read the part you need; `SKILL.md` covers the
common reads.

duckeye renders documents and source code ASTs in the terminal. One bash script, no build step — it
dispatches to DuckDB extensions for parsing and renders via `duck_block_utils`.

`duckeye --init` installs it onto `PATH` along with the DuckDB extensions it dispatches to.

---

## Quick Reference

### Reading documents & source code

`FILE` is positional; `-i FILE` / `--input FILE` is the same thing named, for when a
wrapper builds the argument list and wants every argument to carry a flag.

```sh
duckeye FILE                        # render to stdout, unpaged (alias: de FILE)
duckeye -p FILE                     # paged (alias: dep FILE)
der FILE                            # force raw data / tabular AST output
duckeye 'git://README.md@v0.12.0'   # read historical version from git
duckeye -P 1-5 manual.pdf           # page range of a PDF
duckeye main.py                     # render Python AST with syntax code blocks
duckeye -n main.py                  # same, each line prefixed with its FILE line (cat -n)
duckeye -n -Q 'return_statement' main.py   # statement matches, cited as file:line
cat FILE | duckeye -                # read from stdin (sniffs format, shebangs, & PDF magic)
duckeye -f html page.txt            # override format detection
duckeye -d -D FILE                  # -D undoes an earlier -d (e.g. set by der)
duckeye -V                          # print duckeye's version, then exit
duckeye -f log:pytest_text ci.log   # a log as blocks (-f log alone finds the format)
duckeye -d -f log ci.log -w "severity = 'error'"   # the event table, filtered
duckeye -f transcript s.jsonl       # a session transcript: speakers and tool calls
duckeye -t unparse -Q '.func' app.py   # source code rebuilt and formatted (-t unparse:black)
```

`-f FAMILY:SUB` names a reader family: `ast:LANG`, `log[:FORMAT]`, `transcript[:RUNTIME]`, `doc:FMT`, `data:FMT`.
`-f log` needs `duck_hunt` (`duckeye --update` installs it). `-f transcript` needs
`quackie_stack`, which is not on the community registry; build it from its repository.
`-t unparse` is for source code only. A run on a file needs no writable temp folder; stdin and code files
with no suffix still use one.

### Navigating & AST CSS Selectors

```sh
duckeye -T FILE                     # table of contents / code definition outline
duckeye -S 'Section Name' FILE      # extract one section or function (+ its children)
duckeye -s 'search term' FILE       # find innermost sections/functions containing term
duckeye -Q '.func' FILE             # query code AST by CSS selector (all functions)
duckeye -Q '.class#Calculator' FILE # extract specific class & methods
duckeye -Q '.func:async' FILE       # extract async functions
duckeye -Q '.func[name^=test_]' FILE # extract test functions
duckeye -T 'src/**/*.py'            # glob outline across multiple source files
duckeye -d 'data/*.parquet'         # aggregate raw data over multiple files
```

**Many files: one call, not a loop.** FILE takes a glob or several paths
(`duckeye -d -c file_path,element_type DIR/*.md`, or `duckeye -d a.md b.md`). Where the mode has a
`file_path` column, `-c file_path,...` says which file each row came from. Measured on main:
`-T` over a glob prints each file's outline one after the other, **without file names**, so use
`-d -c file_path,name -Q '.func'` when you need to know the file. `-n -Q` over several files
prints a heading per file.

`-T`, `-S`, `-s`, `-d`, `-z`, and `-Z` are **mutually exclusive** (`-t` is not: it composes with `-S`/`-s`/`-Q`).
Input files support glob patterns (e.g. `'src/**/*.rs'`, `'data/*.parquet'`).
Matching for `-S` and `-s` is case-insensitive substring; standard Unix glob wildcards (`*`, `?`) work. Underscores (`_`) and percent signs (`%`) match literally.
`-S` also matches heading slug IDs exactly.

### Converting (after extraction or AST selection)

```sh
duckeye -t text FILE                # plain text (no ANSI escapes)
duckeye -t md -S Install FILE       # extract a section as markdown
duckeye -t md -Q '.func' FILE       # export all functions as markdown API docs
duckeye -t html -S Usage FILE       # extract a section as HTML
duckeye -t pandoc FILE              # Pandoc AST JSON
duckeye -t blocks FILE              # duck_blocks JSON
```

`-t` applies **after** `-S`/`-s`/`-Q`, so it converts only the selected content.
On `-T` it writes the outline in that format (`-T -t md` is a markdown outline). It does
not apply to an archive's corpus listings. On code, each `-T` line ends with the lines
the definition spans (`parse(s) -> u32  L8-10`); `-S` takes the line with or without it.

**`-t` and `-o` are different things.** `-t FMT` names the output *format*; `-o FILE`
names an output *file*. Writing to a file strips ANSI escapes, so `-o out.txt` and
`-t text` both get you clean text, but only `-t` changes the serializer.

```sh
duckeye -t md -S Install FILE > install.md   # -t picks the format
duckeye -o install.txt -S Install FILE       # -o picks the destination
```

### Data files & Tabular AST Exploration

Data files (`.parquet`, `.csv`, `.tsv`, `.json`, `.yaml`, `.toml`, `.xlsx`, `.zip`, `.git`) automatically default to raw table mode without needing `-d`!

`-d` on a **document** gives that document's duck_blocks as rows — `kind`, `element_type`,
`content`, `level`, `encoding`, `attributes`, `element_order`, `section` (the nearest heading above the row; NULL above the first) — which is how you query a
page's structure with SQL rather than read it. `-z` and `-Z` read a document the same way,
so `duckeye -z notes.md` summarizes those columns and `duckeye -Z notes.md` profiles them.
`.pdf` under `-d` stays pages, not blocks.

```sh
duckeye data.parquet                # auto-detects data mode (DuckDB box renderer)
duckeye data.csv
duckeye data.json                   # JSON data table (Pandoc AST JSON is auto-detected as doc)
duckeye -z data.parquet             # quick column summary (min, max, avg, quantiles, nulls)
duckeye -Z data.parquet             # smart column profile (sparklines, category frequencies, null %)
duckeye -Z -w "category = 'tools'" products.parquet  # profile filtered subset
der app.js                          # force raw AST table mode
duckeye -d notes.md                 # a document's duck_blocks, one row per block
duckeye -d -w "element_type = 'heading'" notes.md  # just its headings
duckeye -d -Q '.call#eval' app.js   # query code AST nodes: file_path, name, type, start_line, end_line (-c '*' for all 28 columns)
duckeye config.yaml                 # YAML as data table
duckeye spreadsheet.xlsx            # Excel spreadsheet
duckeye -d report.pdf               # inspect PDF pages as data table
duckeye archive.zip                 # inspect zip archive contents
duckeye .git                        # inspect git commit log
duckeye -d -f lines script.sh       # inspect file with line numbers & offsets
duckeye -w "score > 90" data.parquet  # -w implies data mode, full SQL WHERE syntax
duckeye -l 20 huge.csv              # limit rows
duckeye -c 'Name,Model ID' data.csv # keep only these columns (names quoted for you)
```

#### A document's tables as data

`-E` selects a block and reads it as data, so a markdown or HTML table becomes rows with
its header as column names, and the cells are typed. `-x` does the same for a `-Q`
selection. With no selection, `-x` reads the document's only table, and fails loud on
zero or several (`-d` still gives every block). A document with no table and one
`csv`/`tsv`/`json`/`jsonl` fence reads as that fence's rows. Tables need panduck 0.15.0. `-w`, `-c`, `-l`, `-z` and `-t`
then work on those rows exactly as on a csv. FILE may come before or after the flags.

```sh
duckeye -E table:1 -t csv report.md                 # first table as CSV
duckeye report.md -E table:2 -w "status='PASS'" -c test,status
duckeye -E 'table#my-info' -t json page.html        # a table by its id
duckeye -E code:1 notes.md                          # a ```csv fence as rows
duckeye -x -t json one-table.md                     # the document's only table
cat page.html | duckeye -E table:1 -f html -        # stdin needs -f
duckeye -d -Q table report.md                       # the table BLOCKS, one row each
```

Over many files, one call reads them all; do not loop. `-E table:N` unions the tables by
column name and puts `file_path` first:

```sh
duckeye -E table:1 -t csv 'docs/*.md'               # file_path,k,v ... one row per table row
duckeye -d -c file_path,element_type,content -w "element_type='heading'" 'docs/*.md'
duckeye -n -Q '.call#print' 'src/*.py'              # a heading per file, then its matches
```

Under `-d`, `element_type='code'` holds inline code (`kind='inline'`) **and** code blocks
(`kind='block'`). To count or list code blocks only, filter on both:

```sh
duckeye -d -c file_path,content -w "element_type='code' AND kind='block'" 'docs/*.md'
```

`-x` refuses a selection holding more than one table: two tables have no shared columns.
Pick one with `-E table:N`. `KIND:N` counts block-level elements only, so an inline
`` `code` `` span is never `code:1`; select an inline element with `-Q`. `-w`, `-x`, `-E` and
`-c` do not combine with `-T`, `-S` or `-s` yet, and say so rather than being ignored.

`.toml` is in the table above but **does not read on the shipped DuckDB** — the `toml`
extension is unpublished for it (duckeye tracks this in `DUCKEYE_UNPUBLISHED`), so
`duckeye Cargo.toml` fails with `Extension "toml" ... not found`. `--init` reports it as
unpublished rather than dying, and will say when it becomes available.

#### What a data mode writes, and where

Data modes (`-d`, `-z`, `-Z`) pick their output by **destination**, not by colour:

| Destination | Output |
|---|---|
| terminal, or `-p` through a pager | the DuckDB box |
| a pipe | JSONL |
| `-o FILE` | JSONL — a file is read by programs, like a pipe |

`--color` and `$NO_COLOR` affect **escapes only**. They never change which format comes
out, so `duckeye -d --color never data.csv` in a terminal is still the box, and
`duckeye -d --color always data.csv | …` is still JSONL.

`-t` names the format explicitly on either path. Under `-d`, `-z` or `-Z` it names a
DuckDB **writer** — the mirror of `-f` naming a reader there — not a document format:

```sh
duckeye -d -t csv data.parquet      # CSV to a terminal
duckeye -d -t md data.parquet       # markdown table
duckeye -d -t box data.csv > t.txt  # force the box into a file
duckeye -z -t json data.csv         # JSON summary, for a tool to parse
```

Writers: `box`, `csv`, `tsv`, `json`, `jsonl`, `md`, `html`, `latex`, `line`, `list`,
`ascii`, `column`, `table`, `insert`, `quote`. A document format (`ansi`, `pandoc`,
`blocks`, …) under a data mode is a usage error, not a silent fallback.

### ZIM archives (offline Wikipedia, Gutenberg, etc.)

```sh
duckeye wiki.zim                    # archive info
duckeye -T wiki.zim                 # list all articles
duckeye -s 'photosynthesis' wiki.zim  # full-text Xapian search
duckeye -S 'Chlorophyll' wiki.zim   # open an article
duckeye -T 'zim://wiki.zim/Chlorophyll'  # TOC within one article
duckeye 'zim://wiki.zim/_assets_/doc.pdf' # read embedded PDFs in ZIM
```

### Style sheets (`--sheet`)

```sh
# Apply a DCS sheet (dmb extension) before -T, -S, -s, -Q and -t. The file is not edited.
printf '#changelog { -dcs-prune: section; }\n' > trim.dcs
duckeye --sheet trim.dcs -t md README.md
# A rule dmb cannot use warns on stderr with line:column; the document still renders.
# Missing, not a regular file or no read permission: exit 64. Not UTF-8 or DuckDB cannot read it: exit 1.
# Exit 64 with a second --sheet, -d, -r, -z, -Z, -x, -E, -w, -c, a data file,
# an archive listing, or -R on source code.
```

### Piping and scripting

```sh
# Exit codes: 0=ok, 1=no match/error, 2=unsupported format or a needed extension does not load, 64=usage
duckeye -s 'BREAKING' CHANGELOG.md || echo 'safe to upgrade'

# Interactive fuzzy section picker
duckeye -T spec.md | fzf | xargs -I{} duckeye -S {} spec.md

# Convert a section of a DOCX to markdown
duckeye -S Results -t md paper.docx > results.md

# Query AST definitions programmatically
duckeye -Q '.func#process' -t md src/worker.rs

# Find a key in YAML or JSON with #key (a bare word matches nothing): each match prints its own key and value
duckeye -Q '#strength' config.yaml
```

### Code & Document Intelligence (Natural Language & Cross-Encoder Reranking)

```sh
# Natural language code discovery (no "find" prefix needed)
duckeye -F "async websocket handlers" src/server.rs
duckeye -F "execute method" src/worker.py
duckeye --find "authentication middleware" --dialect python src/app.py

# Combine discovery with semantic cross-encoder re-ranking (-F + -R)
duckeye -F "request handlers" -R "handles token validation and auth headers" src/auth.py

# Semantic cross-encoder re-ranking on structural slices or documents
duckeye -Q '.func' -R "handles token validation and auth headers" src/auth.py
duckeye -R "security requirements and rate limits" docs/api_spec.md --top-k 3

# --threshold sets the score cutoff (default 0.70, or 0.0 when --top-k is given,
# because --top-k is already a limit and two limits at once hide each other)
duckeye -Q '.func' -R "parses user input" --threshold 0.4 src/parse.py

# Document structure discovery
duckeye -F "major section headings" docs/architecture.md

# Agent / MCP integration via structured JSON
duckeye -F "allocator functions" -R "optimizes memory usage" src/alloc.c --json
duckeye -T --json docs/architecture.md
```

---

## Agent Usage Guidelines

1. **For programmatic reads, just pipe the default output — do not reach for `-t text`.**
   duckeye strips SGR escapes itself whenever stdout is not a terminal, so piped
   default output is already clean *and* keeps the structure the renderer computed:
   bullets, nesting, quote bars, table rules.

   `-t text` is a different thing: it is **text extraction**, not a plain-text
   renderer. It calls `duck_blocks_to_text`, which duck_block_utils documents under
   "Extraction Functions" as *"extract plain text content from elements"* — so list
   markers, indentation and item grouping are deliberately gone. On a nested list the
   two differ like this:

   ```
   duckeye doc.md            duckeye -t text doc.md
     • alpha                 alpha
       • nested one          nested one
     • beta                  beta
   ```

   Reach for `-t text` when you want prose and nothing else — word counts, search
   terms, embeddings. For reading a document, the default is strictly better.

   Don't reach for `--color never` either: colour and format are independent, so it
   removes escapes without changing the serializer. (`-o FILE` also strips them, but
   it names a destination, not a format.)

2. **Use `-T` first to discover structure**, then `-S` or `-Q` to extract specific
   sections or functions. This avoids dumping entire large files or codebases into context.

3. **Prefer duckeye over `cat` for non-plaintext files** — PDF, DOCX, EPUB, HTML,
   LaTeX, notebooks, and source code files (Python, Rust, Go, JS/TS, etc.)
   are all parsed into clean, structured blocks.

4. **Use `-Q` for code exploration** — CSS selectors (`.func`, `.class#Name`, `.func:async`, `.func[name^=test_]`)
   allow precision extraction without scrolling or manual regex.

5. **For PDFs, use `-P 1-5`** to read specific page ranges, or `-S` to jump
   to specific sections based on the document's outline.

6. **For data inspection, use `-d`** rather than raw `duckdb` commands — duckeye
   handles extension loading automatically and adapts column widths to terminal dimensions.

7. **Stdin requires `-f` under `-d`** — data format cannot be safely sniffed.
   Document and code formats (md, html, pdf, docx, shebangs) are sniffed automatically.

8. **`-S` and `-s` exit 1 on no match** — use this in conditionals.

9. **A piped data mode already gives you JSONL** — no `-t` needed, and it escapes the
   newlines and tabs that document cells hold, so `grep` and `wc -l` stay honest. Reach
   for `-t json` only when you want one array rather than a line per row.

10. **`duckeye -V` reports the version** — the only version surface there is. Quote it
    when a behaviour you observed may be version-specific.

---

## Supported Formats

| Extension | Parser |
|---|---|
| `.md` `.markdown` | `markdown` DuckDB extension |
| `.htm` `.html` | `webbed` DuckDB extension |
| `.pdf` | `pdf` DuckDB extension |
| `.json` | Pandoc AST |
| `.zim`, `zim://…` | `zim` DuckDB extension (handles HTML, markdown, and embedded PDFs) |
| `.py` `.rs` `.go` `.c` `.cpp` `.js` `.ts` `.java` `.kt` `.cs` `.swift` `.rb` `.php` `.lua` `.r` `.sh` `.zig` `.dart` `.sql` `.gql` `.tf` `.css` (27 languages) | `sitting_duck` DuckDB extension (Tree-sitter AST to duck_blocks & CSS selector engine) |
| `.docx` `.odt` `.epub` `.org` `.tex` `.rtf` `.textile` `.mediawiki` `.ipynb` `.rst` | `panduck` — native, no `pandoc(1)` |
| anything under `-d` | DuckDB reader (parquet, csv, json, yaml, xlsx, pdf, zip, git, lines, ast, …; `toml` is unpublished — see above) |

---

## Environment Variables

| Variable | Default | Purpose |
|---|---|---|
| `DUCKEYE_PAGER` | `less -R` | Pager for `-p` |
| `DUCKEYE_BASE` | `duck_block_utils` | Base extension always loaded |
| `DUCKEYE_EXTS` | _(empty)_ | Extra extensions to `LOAD` |
| `DUCKEYE_THEME` | `auto` | `dark` or `light` theme override |
| `DUCKEYE_OFFICIAL` | _(list)_ | Extensions `--init` installs from the core repo |
| `DUCKEYE_COMMUNITY` | _(list)_ | Extensions `--init` installs from the community repo |
| `COLUMNS` | `auto` | Column width for table rendering & profiling |
| `NO_COLOR` | _(unset)_ | Set to disable colour. Escapes only — never the output format |
| `DUCKEYE_AGENT` | _(unset)_ | Pass DuckDB's agent mode through instead of clearing it. See below |

**`DUCKEYE_AGENT` — agent mode is opt-in, and off is the right default for most agents.**
DuckDB 2.0 turns on its own agent mode whenever `AI_AGENT` or `CLAUDECODE` is set and
stdout is not a terminal, which is every call duckeye makes. duckeye clears those two
variables by default, so **its output is the same bytes for a human and for an agent** —
that determinism is what lets you compare a run against a colleague's, or against CI.

Set `DUCKEYE_AGENT=1` to let it through. Then `duckdb` renders as it would if you had
called it yourself: `-t md -d` labels columns with their types (`| id:BIGINT |` rather
than `| id |`), and errors arrive as JSON you can parse rather than as prose. Nothing
else changes — `box`, `jsonlines`, `csv` and `json` are byte-identical either way, and
document rendering is untouched. `0`, `no`, `false` and `off` read as off. Needs
DuckDB 2.0+.

### Configuring `-F` and `-R`

Each reaches one HTTP endpoint, with a local default: `http://localhost:11434` (Ollama) for
`-F` and `http://localhost:8001` for `-R`. If nothing answers, `-F` refuses with `could not
connect to LLM daemon for --find … Set DUCKEYE_LLM_ENDPOINT` — so if you see that, this table
is the answer.

| Variable | Purpose |
|---|---|
| `DUCKEYE_LLM_ENDPOINT` | HTTP server for `-F` / `--find`. A URL containing `/v1` is OpenAI-shaped (`/chat/completions`); anything else is Ollama-shaped (`/api/generate`) |
| `DUCKEYE_LLM_MODEL` | Model name to request for `-F` |
| `DUCKEYE_RERANK_ENDPOINT` | HTTP server for `-R` / `--rank`. A URL containing `/v1` gets `/embeddings`; anything else gets `<endpoint>/v1/rerank` |
| `DUCKEYE_RERANK_MODEL` | Model name to request for `-R` |
| `DUCKEYE_LLM_KEY` / `DUCKEYE_API_KEY` | Bearer token for `-F` and `-R`. Goes only to an endpoint you set: a default gets no key |

`-F` and `-R` are independent: configuring one does not configure the other, and a selector
query (`-Q`) needs neither.

The old socket, `DUCKEYE_LLM_API` and `DUCKEYE_TIINY_HOST` settings are gone. With any of them set, `-F` and `-R` exit 64 and name the replacement.

### Test hooks

| Variable | Purpose |
|---|---|
| `DUCKEYE_MOCK_ASTCSS` | Return this selector from `-F` without calling a model; one selector per line, line N answers attempt N (the retry is attempt 2) |
| `DUCKEYE_MOCK_RERANK` | Return this JSON score array from `-R` without calling a model |

Useful for exercising `-F` / `-R` paths in a test with no model available; not for normal use.

## Setup & Updates

If duckeye is not yet initialized or you want to update extensions and duckeye:
```sh
duckeye --init      # installs DuckDB extensions
duckeye --update    # updates DuckDB extensions and duckeye
```

Requires `duckdb` on `PATH`. `pandoc` is not needed: DOCX, ODT, EPUB, LaTeX, Org, RTF,
Textile, MediaWiki, `.ipynb` and `.rst` all read natively through `panduck`.

`duckeye -V` prints the running version — check it against the `version:` in `SKILL.md` if
something here does not match what you observe.
