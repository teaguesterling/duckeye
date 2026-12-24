# CLI Reference

```
usage: duckeye [OPTION]... [FILE]
```

## Command Aliases

| Alias | Command | Purpose |
|---|---|---|
| `de` | `duckeye` | Short, fast invocation for interactive terminal work |
| `dep` | `duckeye -p` | Automatically pages output through `$DUCKEYE_PAGER` (`less -R`) on interactive ttys |
| `der` | `duckeye -r` | Forces raw data / tabular AST output mode |

---

## Options

| Flag | Long Flag | Description |
|---|---|---|
| `-p` | `--page` | Page output through `$DUCKEYE_PAGER` (default: `less -R`) |
| `-P` | `--pages RANGE` | PDF page or page range (e.g. `3`, `1-5`, `1..5`, `-10`, `5-`) |
| `-T` | `--toc` | Print table of contents / outline, indented by level |
| `-S` | `--section NAME`| Print only the section whose heading matches NAME |
| `-s` | `--search TEXT` | Search and print only innermost sections matching TEXT |
| `-T --tsv` | `FILE...` | One outline table over many files, for awk and sort: `file kind level name start end lines words_incl_subsections` (headings carry words, definitions carry lines). `--jsonl` gives one JSON object a row |
| `-s WORDS --blocks` | `FILE...` | Only the matching block (paragraph, list, code fence) with its heading, or each matching code line with its definition and line range. Every word must be in the block, in any case. With more than one FILE, each hit starts with the file name. At most 60 hits; no match exits 1 |
| `-f log --tsv` | `FILE...` | One log table over many files, one row per entry: `file line time level source message`, through duck_hunt. `-f log:FORMAT` picks a duck_hunt format; `--jsonl` gives one JSON object a row |
| `-Q` | `--select SEL` | Query by CSS selector — code (`.func`, `.class#Name`) or documents (`heading`, `h2`, `li`, `code[language=sh]`). In YAML and JSON, `#key` picks a key (`#strength`) |
| `-F` | `--find QUERY` | **Experimental.** Natural language query compiled to ASTCSS or document selector. Its flags, settings and requests can change |
| `-R` | `--rank EXPR` | **Experimental.** Re-rank matching sections or code blocks with a cross-encoder. Its flags, settings and requests can change |
| | `--threshold SCORE` | Minimum acceptable rank score cutoff (default: `0.0` with `--top-k`, else `0.70`) |
| | `--top-k N` | Limit output to top N highest-scoring results |
| | `--dialect LANG` | Dialect hint for ASTCSS compilation (`auto`, `python`, `rust`, `cpp`, `bash`, etc.) |
| | `--json` | Emit machine-readable JSON array |
| | `--reader` | Reading mode: drop page chrome (header, nav, aside, footer, and all outside `<main>` or the `<article>`s). Keep only the title, author and description from the page metadata |
| | `--sheet FILE` | Apply a DCS style sheet (dmb) to the document's blocks, after `--reader` and before `-T`, `-S`, `-s`, `-Q` and `-t`. Exit 64: missing, not a regular file, or unreadable by permission. Exit 1: not UTF-8 or DuckDB cannot read it. Refused (64) with a second `--sheet`, `-d`, `-r`, `-z`, `-Z`, `-x`, `-E`, `-w`, `-c`, a data file, an archive listing, `-R` on code. See the README |
| `-d` | `--data` | Read file as a data table (auto for parquet, csv, json, yaml, toml, xlsx, ...). Piped, emits JSONL |
| `-D` | `--document` | Undo an earlier `-d`. Data files still route to data — use `-f` to name a document reader |
| `-r` | `--raw` | Deprecated alias for `-d`; warns on stderr |
| `-z` | `--summary` | Quick DuckDB `SUMMARIZE` breakdown; implies data mode |
| `-Z` | `--profile` | Smart column profile with sparklines & category frequencies |
| `-i` | `--input FILE` | Input file; same as giving FILE positionally. Both is an error |
| `-o` | `--output FILE` | Write to FILE instead of stdout. **Names a FILE, not a format** — use `-t` |
| `-t` | `--to FMT` | Output format for a document: `ansi` (default), `text`, `md`, `html`, `pandoc`, `blocks`. Under `-d`, `-z` or `-Z`, a DuckDB writer: `box`, `csv`, `tsv`, `json`, `jsonl`, `md`, `html`, `latex`, `line`, `list`, `ascii`, `column`, `table`, `insert`, `quote`. Not for `-T` |
| `-f` | `--from FMT` | Override format detection, or name the DuckDB reader under `-d`. `FAMILY:SUB` names a reader family: `ast:LANG`, `log[:FORMAT]`, `transcript[:RUNTIME]`, `doc:FMT`, `data:FMT`. See [Format families](formats.md#format-families) |
| `-w` | `--where EXPR` | SQL `WHERE` expression for filtering; implies data mode |
| `-c` | `--columns A,B` | Keep only these columns, in order, after `-w` and `-l`. Each name is quoted for you (`-c 'Name,Model ID'`); implies data mode. `-Q`/`-F` on source code keep `file_path,name,type,start_line,end_line` unless you give `-c`; `-c '*'` keeps all columns |
| `-x` | `--as-data` | Read a selection (`-Q`, `-E`) as data: a lone table block, or a `csv`/`tsv`/`json`/`jsonl` code block, becomes its rows. With no selection, reads the document's only table, or else its only embedded data block |
| `-E` | `--extract SPEC` | Select and read as data: `KIND:N` is the Nth block of that type from 1 (`table:2`, `code:1`); `KIND#ID` and `KIND` are `-Q` selectors (`table#my-info`). Implies `-x`. On a database file, `-E table:SCHEMA.OBJECT` is `--table` |
| | `--table SCHEMA.OBJECT` | Read one table or view of a database file (`.duckdb`, `.sqlite`, `.sqlite3`, or a `.db` whose first bytes say it is one), attached read-only with no extension autoloaded. `OBJECT` alone is in schema `main`. Then `-w`, `-c`, `-l`, `-t`, `-z`, `-Z` apply as to a data file. With no `--table`, a database file prints its overview (the same text as the duckeyefs `data/overview.md`), and `-T` lists each schema and its objects as `SCHEMA.OBJECT`. A name the file does not have exits 64 and lists the names it has. `.sqlite` needs the `sqlite` extension (`duckeye --init`) |
| `-n` | `--number` | Number lines by file line, like `cat -n`: code views, and markdown or text files (plain view and `-S`). DOCX, ODT, EPUB and HTML get block numbers (`¶N`) instead, also with `-S`, `-s` and `-Q` |
| `-l` | `--limit N` | Cap row count in data modes or ZIM search listings (was `-n` before 0.26) |
| | `--color WHEN` | Color handling: `auto` (default), `always`, `never` |
| | `--init` | Install DuckDB extensions and exit |
| | `--update` | Update DuckDB extensions and duckeye script, then exit |
| | `--emit-sql` | Print duckeye's SQL macros, grouped by the extensions each group needs, then exit |
| `-V` | `--version` | Print duckeye's version, then exit |
| `-h` | `--help` | Show help message |

---

## Node Keys (`-Q`)

`-Q` on a document or a log runs on a node table, built by the `duckeye_doc_nodes(rel, file)` macro.
A log has its own node types and keys: see [`-Q` on a log](formats.md#-q-on-a-log). The rest of
this section is about documents.
`rel` names a table of duck_blocks, one block a row. Each node has `domain` (`doc`), `file`
and `key`. No `-Q` output prints them yet. The key is `doc/KIND/KEY`.

| Node | Key |
|---|---|
| Document root | `doc` |
| Heading | `doc/sec/KEY`. KEY is an explicit `{#id}`, else a slug of the title (see below). A KEY used by two headings takes its parent heading's KEY in front, joined with `.` |
| Code block | `doc/code/SEC`, where SEC is the key of its section (the last heading before it), else `_top` |
| Table | `doc/table/NAME`: the KEY of the nearest heading, without its parent, else `table-N` (the N-th table) |
| Inline element | `doc/inline/TYPE/SEC` |
| Any other block | `doc/TYPE/SEC`, for example `doc/paragraph/SEC` |

The KEY of a heading is the duckeyefs rule. The slug is the title in lower case, with `-` for
each run of characters that are not letters, numbers or vowel signs (48 characters at most,
else `section`). The id that a reader generates for a heading is not used. An explicit
`{#id}` that is the same as that generated id cannot be seen, so the slug applies.
SQL has no exact copy of the duckeyefs letter test. Some rare marks, and characters that are
newer than DuckDB's Unicode tables, can give a different slug.

A second node with the same path takes `~2`, the third `~3`. A second table name takes `-2`.
A number is skipped when the suffixed path is the path of another node, so keys are unique.
In a KEY, `/` is `%2F` and `%` is `%25`.

Keys are not stable across every edit. A `~N`, `-N` or `table-N` is a count in document
order, so an edit above can change it. A section key changes when its title changes, or when
another heading takes the same title.

---

## Environment Variables

| Variable | Default | Purpose |
|---|---|---|
| `DUCKEYE_BASE` | `duck_block_utils` | DuckDB extensions always loaded for document rendering |
| `DUCKEYE_EXTS` | `""` | Extra DuckDB extensions to `LOAD` on startup |
| `DUCKEYE_PAGER`| `less -R` | Pager binary executed when `-p` is active |
| `DUCKEYE_OFFICIAL` | `http aws excel sqlite` | Official extensions installed by `--init` |
| `DUCKEYE_COMMUNITY` | `duck_block_utils markdown webbed zim pdf yaml toml read_lines duck_tails zipfs sitting_duck panduck dmb duck_hunt` | Community extensions installed by `--init` |
| `DUCKEYE_QUERYFARM` | `textplot http_client` | Extensions `--init` installs from Query.Farm's repository, a third-party source. Set it empty to decline: `-Z` then has no sparklines, and `-F` and `-R` do not work |
| `DUCKEYE_QUERYFARM_URL` | `https://duckdb-extensions.query.farm` | Prefix of Query.Farm's repository |
| `DUCKEYE_AGENT` | off | Pass DuckDB's agent mode through instead of clearing it. Off by default, so the output is the same for a human and an agent. `0`, `no`, `false` and `off` read as off |
| `DUCKEYE_THEME` | `auto` (`dark` / `light`) | Overrides terminal color scheme (default: probes OSC 11 with 50ms timeout) |
| `DUCKEYE_LLM_ENDPOINT` | `http://localhost:11434` | HTTP server for `-F`. A URL with `/v1` is OpenAI-shaped (`/chat/completions`); anything else is Ollama-shaped (`/api/generate`) |
| `DUCKEYE_LLM_MODEL` | `qwen3.5-0.8b-astcss` / `default` | Model identifier for natural language discovery compilation (`-F`) |
| `DUCKEYE_LLM_KEY` / `DUCKEYE_API_KEY` | `""` | Bearer token for `-F` and `-R`. Goes only to an endpoint you set: a default gets no key |
| `DUCKEYE_RERANK_ENDPOINT` | `http://localhost:8001` | HTTP endpoint for cross-encoder (`/v1/rerank`) or embedding similarity (`/v1/embeddings`) |
| `DUCKEYE_RERANK_MODEL` | `Qwen3-Reranker-0.6B` / `Qwen/Qwen3-Embedding-0.6B` | Model identifier for cross-encoder scoring or dense vector embeddings |
| `DUCKEYE_LOCAL_HOSTS` | `""` | Host patterns that count as local, so a key sent over `http://` to them gets no warning. Globs, split by spaces or commas, case-insensitive: `'*.home.arpa box.invalid'` |
| `COLUMNS` | `auto` (from `tput cols`) | Overrides terminal column width for table rendering and profiling |
| `NO_COLOR` | `""` | Standard convention: when set, disables ANSI color output |

The old socket, `DUCKEYE_LLM_API` and `DUCKEYE_TIINY_HOST` settings are gone. With any of them set, `-F` and `-R` exit 64 and name the replacement.

---

## Exit Codes

| Code | Meaning |
|---|---|
| `0` | Success |
| `1` | General error (no section or `-Q` match, unreadable file, SQL error) |
| `2` | Unsupported format, or a needed extension does not load or is too old (for example `-f log` without duck_hunt) |
| `64` | Command line usage error (invalid flag or argument) |
