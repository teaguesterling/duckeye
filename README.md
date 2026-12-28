# duckeye

Read documents in the terminal. Markdown, HTML, PDF, DOCX, EPUB, LaTeX, Jupyter notebooks,
an offline Wikipedia — parsed by [DuckDB](https://duckdb.org), rendered by
[`duck_block_utils`](https://github.com/teaguesterling/duckdb_duck_block_utils).

```console
$ duckeye README.md                         # render, unpaged (shorthand: de README.md)
$ dep README.md                             # same, paged through $DUCKEYE_PAGER
$ der test.py                               # force raw data/AST table mode
$ curl -s $URL | duckeye -T -               # or read a pipe, format sniffed
$ duckeye -T spec.md                        # outline a document
$ duckeye -T server.go                      # outline classes, functions & methods
$ duckeye -S 'Runbook Steps' spec.md        # one section
$ duckeye -S handle_request server.go       # extract a single function definition & body
$ duckeye -P 1-5 manual.pdf                 # page range of a PDF
$ duckeye -s tmux spec.md                   # every section mentioning tmux
$ duckeye data.parquet                      # data files default to raw table mode!
$ duckeye -Q .fn#foo test.py                # Display the foo function (using ast_select)
$ duckeye -s photosynthesis wikipedia.zim   # search 19M offline articles
```

One bash script. No build step and no runtime beyond `duckdb` — every format is a DuckDB
extension. `pandoc(1)` is not needed.

## duckeyefs (beta): duckeye views as plain files

duckeyefs is a separate program for Linux, in [`prototypes/duckeyefs/`](prototypes/duckeyefs/). It puts a hidden `.@` folder in each folder, with duckeye's views of each file: outlines, sections, functions and columns, so `cat`, `ls` and coding agents can read them. See the [duckeyefs docs](docs/duckeyefs/index.md).

```sh
cd ~/proj
duckeye --fs mount        # link this folder's views as .@ folders
cat .@/README.md          # what is here
duckeye --fs unmount      # take the links out
```

### Install duckeyefs

duckeye does not need duckeyefs. Without it, `duckeye --fs` exits 127.

You need:

- Linux with FUSE (`/dev/fuse`) and `fusermount`
- a Rust toolchain (`cargo`)
- libduckdb 2.0.1 (the shared library, not only the CLI)
- the extensions that duckeye uses: run `duckeye --init` first

Build duckeyefs from the same checkout as your `duckeye`. `duckeye --fs mount` needs
duckeyefs from duckeye v0.28.0 or later; the duckeyefs-v0.1.0-beta.1 tag does not have
`mount` and `unmount`.

```sh
# libduckdb 2.0.1 (skip if you have it)
mkdir -p ~/.local/lib/libduckdb
curl -fsSL https://github.com/duckdb/duckdb/releases/download/v2.0.1/duckdb-shared-libs-linux-amd64.tar.gz \
  | tar -xz -C ~/.local/lib/libduckdb

export DUCKDB_LIB_DIR=~/.local/lib/libduckdb DUCKDB_INCLUDE_DIR=~/.local/lib/libduckdb
export LD_LIBRARY_PATH=~/.local/lib/libduckdb${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}

cd duckeye/prototypes/duckeyefs
cargo build --release
install target/release/duckeyefs ~/.local/bin/
```

duckeyefs loads libduckdb at run time, so keep `LD_LIBRARY_PATH` in your shell profile
(or put `libduckdb.so` where the loader finds it). Do not run duckeyefs as root.

`./install.sh --eyesup` also creates `eyesup`: `eyesup` is `duckeye --fs mount`, and
`eyesup -d` is `duckeye --fs unmount`.

## Install & Update

Quick install via `curl`:

```sh
curl -fsSL https://raw.githubusercontent.com/teaguesterling/duckeye/main/install.sh | bash
```

Or from a local checkout:

```sh
git clone https://github.com/teaguesterling/duckeye.git
./duckeye/install.sh
```

The install script links the `duckeye` binary into `~/.local/bin`, creates the `de`, `dep` (paged), and `der` (raw data) alias symlinks, runs
`--init` to install the DuckDB extensions, and auto-detects any AI agent
configs to install the [skill](#ai-agent-integration) into. Use `--global` for
`/usr/local/bin`, `--no-bin` to skip the binary, `--no-aliases` to skip creating aliases, or `--help` for the full list
of flags.

### Updating duckeye and extensions

Keep DuckDB extensions, the duckeye binary, and agent skills up to date with a single command:

```sh
duckeye --update
```

This executes DuckDB's `UPDATE EXTENSIONS;`, verifies required extensions, and pulls the latest `duckeye` release (via `git pull` or remote update).

Or install manually:

```sh
ln -s "$PWD/duckeye/duckeye" ~/.local/bin/duckeye
ln -s "$PWD/duckeye/duckeye" ~/.local/bin/de
ln -s "$PWD/duckeye/duckeye" ~/.local/bin/dep
ln -s "$PWD/duckeye/duckeye" ~/.local/bin/der
duckeye --init
```

---

## Reading things you couldn't `cat`

The point of duckeye is that a DOCX, an EPUB and a Jupyter notebook stop being opaque.

```console
$ duckeye proposal.docx                     # a Word document, in the terminal
$ duckeye -T book.epub                      # what's in this book?
$ duckeye -S 'Results' paper.tex            # one section of a LaTeX paper
$ duckeye analysis.ipynb                    # notebook prose and code, no Jupyter
$ duckeye notes.org                         # org-mode without Emacs
```

Jumping straight to the part you wanted works on any format duckeye reads:

```console
$ duckeye -T notes.rst                      # the outline
$ duckeye -S Installation notes.rst         # one section
```

**Man page source is not a format.** `.man` and the numbered sections `.1`–`.9` were
read through `pandoc(1)` until they were removed; roff has no reader anywhere in the
stack, so nothing was left for them to fall back to and both spellings now refuse with
`unsupported extension`. A roff file piped in is no longer sniffed either; with the arm
gone it falls through to markdown like any other unrecognised text.

## Standard input, git revisions, and telling duckeye what it's looking at

`-` means standard input, and so does a bare pipe with no FILE at all. `duckeye` also natively speaks `git://` URIs (`git://<path>@<ref>`) to read historical versions directly from git without checking them out:

```console
$ curl -s https://example.com | duckeye -             # sniffed as HTML
$ pandoc notes.txt -t json | duckeye -T -             # sniffed as a Pandoc AST
$ duckeye 'git://README.md@v0.12.0'                   # read a doc at a git tag
$ duckeye -T 'git://spec.md@HEAD~2'                   # outline a doc at a past commit
$ duckeye -S Install 'git://README.md@HEAD~1'         # extract section from past revision
$ duckeye -Q '.func' 'git://src/main.rs@main'         # AST query code at git branch
$ unzip -p archive.zip doc.docx | duckeye -T -        # sniffed as DOCX
```

Sniffing reads magic bytes first (`%PDF`, and the zip container that `.docx`, `.epub`
and `.odt` all really are — told apart by their manifests), then falls back to text
markers: an HTML doctype, a Pandoc AST's `pandoc-api-version`, a shebang. Anything
else is treated as markdown, which degrades into legible plain text.

When the guess is wrong, or a filename lies, `-f` settles it:

```console
$ duckeye -T -f rst notes.txt               # a format name is just its extension
$ duckeye -T -f html page.txt               # extension says otherwise
$ cat data.parquet | duckeye -d -f parquet -    # under -d it names a DuckDB reader
$ cat log.csv | duckeye -f csv -w "level = 'ERROR'" -
```

`-f` also takes a reader family, as `FAMILY:SUB`. duckeye splits on the first `:` and
lower-cases only the family, so a sub such as `log:regexp:^ERR` keeps its case:

```console
$ duckeye -f ast:py script                  # code via sitting_duck, language py
$ duckeye -f ast:html page.html             # the HTML syntax tree, not the HTML reader
$ duckeye -f log:pytest_text ci.log         # a log via duck_hunt, as blocks
$ duckeye -f log ci.log                     # duck_hunt finds the log format itself
$ duckeye -d -f log:cargo_build build.log -w "severity = 'error'"   # the event table
$ duckeye -f transcript:claude-code s.jsonl # a session transcript via quackie_stack
$ duckeye -f doc:html page.txt              # the same as -f html
$ duckeye -f data:json events.json          # the same as -d -f json
```

`ast:LANG` is duckeye's own sitting_duck route and needs no panduck. `log` reads
through duck_hunt, with no panduck call. `duckeye --init` and `duckeye --update`
install duck_hunt; without it `-f log` exits 2. `transcript` needs no panduck: duckeye
calls quackie_stack directly. quackie_stack is on the community registry, but duckeye does not install it:
run `INSTALL quackie_stack FROM community`.
`-Q` works on `ast` and `log`, not yet on `transcript`. On a log it selects `tool`, `file` and
`event` nodes (`-Q 'event[level=error]'`); see [docs/formats.md](docs/formats.md#-q-on-a-log).
An unknown family exits 64 and lists the five.

Under `-d` the input is data rather than prose, and the candidates are too easily
confused for guessing to be safe, so stdin there requires `-f` rather than picking for
you.

Input is spooled to a temporary file rather than streamed, because a reader needs to seek
(a `.docx` is a zip), the section and search queries read the document more than once,
and sniffing has to look at the first bytes without consuming them.

## Navigating instead of scrolling

`-T` prints the outline, one heading per line, indented by depth. It's plain text with no
escape sequences, so it pipes straight back into `-S`:

```console
$ duckeye -T spec.md | fzf | xargs -I{} duckeye -S {} spec.md
```

`-S` takes a section through to the next heading of the **same or higher** level, so
asking for a chapter gives you its subsections too:

```console
$ duckeye -S 'Runbook Generation' spec.md   # h2 → carries all five of its h3s
$ duckeye -S 'Runbook Steps' spec.md        # h3 → stops at the next h3
```

`-s` does the opposite. It reports the **innermost** section holding each match, so a hit
lands on the subsection that contains it rather than wrapping the whole chapter around
it:

```console
$ duckeye -s systemd spec.md
▍ Future Possibilities (not in v1)

  • ffs watch — periodic auto-save via systemd timer or tmux hook
```

Search reaches into code blocks and inline markup, not just paragraph prose — a term that
only ever appears inside `**bold**` or a fenced block is still found.

Both match case-insensitively as substrings and support standard Unix glob wildcards (`*` and `?`).
Literal underscores and percent signs (e.g. `duck_block_utils`, `100%`) are matched literally without
SQL wildcard confusion. `-S` also matches a heading's slug id exactly.

Input file paths support glob patterns across document, AST, and raw modes:

```console
$ duckeye -T 'src/**/*.py'             # outline all Python files in a directory tree
# Known issue (v0.29.1): use one file at a time; a glob mixes the outlines.
$ duckeye -Q '.func' 'src/**/*.rs'      # extract all Rust functions across files
$ duckeye -d 'data/*.parquet'          # query across parquet shards
```

For the AST selectors, consult the [sitting_duck](https://sitting-duck.readthedocs.io/en/latest/reference/css-selectors/) 
documentation for syntax and supported features.

## Style sheets (`--sheet`)

`--sheet FILE` applies a DCS sheet to the document with the
[dmb](https://github.com/teaguesterling/duckdb_dmb) extension, which `duckeye --init`
installs. The sheet runs after `--reader` and before `-T`, `-S`, `-s`, `-Q` and `-t`,
so every view shows the changed document.

```console
$ cat anchors.dcs
#changelog { -dcs-prune: section; }   /* drop that section */
h2#install { -dcs-id: setup; }        /* give a heading a new id */
$ duckeye --sheet anchors.dcs -t md README.md
```

- A problem in the sheet goes to stderr as `duckeye: FILE:line:column: severity: message`.
  The document still renders, with the rules that dmb accepted.
- A sheet that is missing, not a regular file or without read permission exits 64. A sheet
  that is not UTF-8, or that DuckDB cannot read, exits 1 with no document.
- `--sheet` is refused (exit 64) with a second `--sheet`, `-d`, `-r`, `-z`, `-Z`, `-x`,
  `-E`, `-w`, `-c`, a data file, an archive listing, and `-R` on source code.
- With `--sheet`, an HTML file or web page keeps `class`, so `.name` selectors match. An
  HTML article from a ZIM archive does not keep `class`.
- On source code, `-Q` selects from the syntax tree first, and the sheet applies to the
  result.
- `-t md`, `-t html` and `-t text` write the changed document. The input file is not edited.

## Converting, not just reading

`-t` writes the document through duck_blocks' own serializers rather than the terminal
renderer (`-o` names an output FILE):

| `-t` | Output |
|---|---|
| `ansi` | styled terminal text (default) |
| `text` | plain text |
| `md` | markdown, via `duck_blocks_to_md` |
| `html` | HTML, via `duck_blocks_to_html` |
| `pandoc` | a Pandoc AST, ready to pipe into `pandoc -f json` |
| `blocks` | the duck_blocks structures themselves, as JSON |

The point is that it runs **after** `-S` and `-s`, so it converts what you selected
rather than the whole file — which is the thing pandoc alone cannot do:

```console
$ duckeye -S Usage -t md proposal.docx
## Usage

usage body

$ duckeye -s 'rate limit' -t md api-spec.epub > excerpt.md
$ duckeye -S Install -t html README.md
$ duckeye -t pandoc spec.rst | pandoc -f json -t docx -o spec.docx
```

`-t pandoc` builds its AST with panduck, which reports the api version it emits, so
the stamp is right without consulting the local pandoc. `-t` doesn't apply to `-T` (already
plain text) or to an archive's corpus listings — but it does apply to `-S` on an archive,
which opens a document. Under `-d`, `-z` and `-Z` it still applies, but the formats above
are document formats and those modes emit a data table, so there `-t` names a DuckDB
*writer* instead (`box`, `csv`, `json`, `jsonl`, `md`, …) — the mirror of `-f` naming a
reader. See [Data files and profiling](#data-files-and-profiling).

**`-t unparse` reformats source code.** sitting_duck rebuilds the code from its syntax
tree with the language's default style, and duckeye prints it as plain code. Use it on
badly formatted code. The output is not the file's bytes: whitespace and layout change.
Today (sitting_duck v1.19.0 and v1.20.0) it adds spaces and fixes indentation but adds
no line breaks, so a one-line minified file stays one line. With `-Q`, only the selected
code is printed (`duckeye -t unparse -Q '.func' app.py`). It is for source code only, and
the `duckdb` language does not unparse; use `-f ast:sql` there. `-t unparse:PRESET` picks
sitting_duck's style (`black`, `pep8`, `gofmt`, `prettier`, `rustfmt`, `llvm`, `google`,
`tabs`, `2spaces`, `4spaces`); an unknown name is a usage error.

**`-t md` does not shell out.** It calls `duck_blocks_to_md`, one of the
duck_blocks writers, so *writing* markdown needs no `pandoc` binary and takes no
round trip through a Pandoc AST. `-t pandoc` is the only format that builds one.

That matters for more than a dependency. A Pandoc AST has no representation for a
block that cannot stand at the top level, and `duck_blocks_to_pandoc_ast` drops
those silently rather than failing:

| fragment | `-t pandoc` | `-t md` |
|---|---|---|
| paragraph, heading, code | converts | converts |
| `list_item` on its own | **dropped — `blocks: []`** | `- macOS supported` |
| an inline (`link`, `bold`) | **dropped — `blocks: []`** | `[link](https://example.com)` |

Whole documents are unaffected in either writer: measured, an 11-block document
produces 11 top-level AST blocks. It is fragments — exactly what `-Q` produces —
where the AST loses content, which is why `-t md` no longer goes through one.

## Querying documents by CSS selector (`-Q`) — **experimental**

> **Experimental.** `-Q` on *documents* is newer than `-Q` on code and the syntax
> may still change. duckeye projects the document's blocks into a node table and
> `sitting_duck` evaluates the selector against it (`ast_select_from`); what is
> hard-coded here is the projection, not the selector engine, and the intent is to
> move the projection upstream once the shape settles
> ([sitting_duck#117](https://github.com/teaguesterling/sitting_duck/issues/117)).
> `-Q` on source files is **not** experimental and is unaffected.
>
> **`-Q` needs the `sitting_duck` extension — including on documents.** It is
> served and loads on **2.0.0**, measured 2026-10-27 by calling
> `LOAD` and not by reading `INSTALL`'s exit code;
> [community-extensions#2855](https://github.com/duckdb/community-extensions/pull/2855)
> merged 2026-09-30. This paragraph said the opposite for a month.
>
> **Two** extensions have no build for DuckDB v2.0.1: `toml`, so `.toml` does not
> read, and `pdf`, so `.pdf` does not read and a PDF inside a `.zim` does not render.
> `duckeye --init` prints each as `UNAVAILABLE for this DuckDB version` with the
> capability you lose rather than failing. Reading a `.pdf` without the extension
> prints `extension pdf did not load on this DuckDB (VERSION)` and exits 2; `-Z`
> does the same for `textplot`.
>
> Where `pdf` loads, `.pdf` reads and a PDF inside a `.zim` renders. The scalar it
> exposes was RENAMED between DuckDB lines -- `pdf_to_text` before 2.0.0, `pdf_text`
> on 2.0.0 -- which is why the `.zim` reader resolves the name from the loaded catalog
> instead of naming one. **`textplot`** and **`http_client`** are served
> from [Query.Farm's own repository](https://query.farm/products/extensions/),
> which `--init` now registers; the community registry still serves copies whose
> init throws. `-F` and `-R` send their requests with `http_client`, so they need no
> curl. duckeye exports `QUERY_FARM_TELEMETRY_OPT_OUT=1` for every DuckDB process it
> starts, `--init` and `--update` included: without it, each load of `http_client`
> also connects to `duckdb-in.query-farm.services`.
> An unset `DUCKEYE_QUERYFARM` gets the default list (`textplot http_client`).
> That is a THIRD-PARTY binary source: set `DUCKEYE_QUERYFARM=` to
> decline it and lose `-Z` sparklines and profile histograms, and `-F` and `-R`. Everything else — rendering, `-T`, `-S`, `-s`, `-Q` and every writer — is
> unaffected.

The same `-Q` that addresses a syntax tree also addresses a document, because
every reader produces the same `duck_block` vocabulary. Reading, querying and
writing are independent stages, so the input format, the selector and the output
format can all differ — you can read a `.docx`, query it as if it were HTML, and
write markdown.

The examples below are run against a `.docx` and a `.md` built from the same
source, and the output shown is what they actually print.

**1 — Read one format, write another.** HTML aliases work whatever the reader was:

```console
$ duckeye -Q 'h2' -t md guide.docx
## Installation

## Usage
```

**2 — Match on an attribute.** Aliases are shorthand for these; `h3` and
`heading[heading_level=3]` are the same query:

```console
$ duckeye -Q 'heading[heading_level=3]' -t md guide.docx
### Advanced
```

**3 — Pull every code block out of prose**, which is the thing `grep` cannot do
because it has no idea where a fence begins:

```console
$ duckeye -Q 'code' -t text guide.md
curl -sL example.com/i.sh | sh

print("nested code")
```

Attribute predicates narrow that to one language:

```console
$ duckeye -Q 'code[language=python]' -t text guide.md
print("nested code")
```

**4 — Container children carry their container.** A `list_item` is not
well-formed outside a `list`, so selecting one brings the real list along —
with its own attributes, bullet vs ordered:

```console
$ duckeye -Q 'li' -t html guide.docx
<ul><li>macOS supported</li><li>Linux supported</li></ul>
```

**5 — Descendant combinators work**, so you can scope a type to its parent:

```console
$ duckeye -Q 'list li' -t md guide.md
- macOS supported
- Linux supported
```

**6 — Write the result to a file** with `-o` (`-t` picks the format, `-o` picks
the destination):

```console
$ duckeye -Q 'blockquote' -t md -o warning.md guide.docx
$ cat warning.md
> A quoted warning.
```

### More involved queries

**Headings do not contain their content.** This is the thing to internalise: in
the `duck_block` tree a heading and the prose after it are *siblings*, both at
level 1. So "everything under the *Install* heading" is not a descendant
selector — it is a **span**, from the heading to the next heading of the same or
higher level, and that is what `-S` computes. `-Q` walks the tree; `-S`/`-s`
walk the document. Reach for whichever one matches the question.

**7 — Everything under headings containing a phrase.** `-S` matches a substring,
case-insensitively, and carries the whole section including its subsections:

```console
$ duckeye -S 'Install' -t text guide.md
Installation

Run the installer:

curl -sL example.com/i.sh | sh

macOS supported

Linux supported
```

**8 — The same phrase across a whole tree**, converted on the way out. Globs work
for `-T`, `-S`, `-s` and `-Q` alike:

```console
$ duckeye -S 'Setup' -t md 'docs/**/*.md'
## Setup Notes

## Setup Details

```python
setup_a()
```

```python
setup_b()
```
```

**9 — An exact heading rather than a phrase.** `#name` matches the block's text
**or its id**, each exactly and case-sensitively, and returns only the heading —
where `-S` matches loosely and returns the body too. Use it when a phrase would
be ambiguous:

```console
$ duckeye -Q 'heading#Installation' -t text guide.md
Installation
```

markdown gives every heading a slug id, so the lowercase, hyphenated spelling
reaches the same heading. It is also the only `#` spelling available for a
heading whose text contains a space:

```console
$ duckeye -Q 'heading#installation' -t text guide.md
Installation
```

In HTML the id is whatever the author wrote, so `-Q 'section#week'` reaches
`<section id="week">`. Neither key is matched loosely — `heading#install` and
`heading#INSTALLATION` both exit 1 — which is still what distinguishes `#` from
`-S`.

**10 — Narrow to a section, then select inside it.** `-S`/`-s` run **first** and
`-Q` selects within what is left, so the two compose in one command:

```console
$ duckeye -S 'Install' -Q 'code' -t text guide.md
curl -sL example.com/i.sh | sh
```

They still compose through a pipe when you want a format change in between,
since `-S` emits a document `-Q` can read back:

```console
$ duckeye -S 'Install' -t md guide.md | duckeye -Q 'code' -t text -f md -
curl -sL example.com/i.sh | sh
```

**11 — One node type across a tree**, which is the query `grep` cannot express
because it does not know where a fence starts:

```console
$ duckeye -Q 'code[language=python]' -t text 'docs/**/*.md'
setup_a()

setup_b()
```

**12 — The innermost section holding a term.** `-s` reports the smallest section
that contains a match, so a hit lands on the subsection rather than wrapping the
whole chapter around it:

```console
$ duckeye -s 'installer' -t text guide.md
Installation

Run the installer:
...
```

**13 — The subsection headings under one chapter**, which is the outline of a
part of the document rather than the whole of it:

```console
$ duckeye -S 'Usage' -Q 'h3' -t text guide.md
Advanced
```

**14 — One node type inside matching sections, across a whole tree.** This is the
composition that motivates the ordering: sections chosen by phrase, nodes chosen
by type, over many files, converted on the way out:

```console
$ duckeye -S 'Setup' -Q 'code' -t md 'docs/**/*.md'
```python
setup_a()
```

```python
setup_b()
```
```

**15 — The scoping is real, not cosmetic.** `-Q 'a'` finds the link in this
document, but not when the search is confined to a section that does not contain
it — the same selector, a different document:

```console
$ duckeye -Q 'a' -t html guide.md
<a href="https://example.com">link</a>

$ duckeye -S 'Install' -Q 'a' -t html guide.md
duckeye: no blocks matching 'a' inside 'Install' in guide.md
       The section is there; nothing in it matched the selector. Drop -Q to see
       the section, or widen the selector.
```

Note which half it blames. A composed query can come back empty because the
phrase matched no section, or because the section held nothing matching the
selector — so on a miss (and only on a miss) duckeye re-runs the span alone to
find out which, and says so:

```console
$ duckeye -S 'Nonexistent' -Q 'a' guide.md
duckeye: no section matching 'Nonexistent' in guide.md
```

Child (`>`) and descendant (` `) combinators both work, and differ as in CSS:
`list > list_item` takes only direct children, `list li` takes any depth.

### What doesn't work yet

These are measured limits, not guesses:

| Form | Result |
|---|---|
| `-Q 'h2 code'` | refused — an attribute on a *context* node is unsupported, and `h2` is shorthand for one. Use `heading code`. |
| `-Q 'code, blockquote'` | the union of both groups from sitting_duck v1.19.0. Before it, a group matches nothing ("Nothing matched", exit 1): run the two queries separately |
| `-Q 'heading:contains(Install)'` | pseudo-class predicates are not supported; `-S Install` is the substring query |

A `-Q` that matches nothing prints **nothing** on stdout, writes a message to
stderr and exits non-zero — the same in every `-t`, so it is safe to test in a
pipeline. Earlier versions printed the four characters `NULL` and exited 0 under
`-t ansi`, `-t text` and `-t blocks`.

A *writer* can also flatten structure the selector needs: pandoc's RTF writer
turns lists into bullet-prefixed paragraphs, so an `.rtf` produced that way holds
no `list_item` for `-Q li` to find. That is a property of the file, not the query.

## Code & Document Intelligence (Natural Language & Semantic Re-ranking)

> **Experimental.** `-F` and `-R`: their flags, settings and requests can change.

`duckeye` provides local, decoupled machine learning capabilities for semantic code and document discovery:
1. **Natural language AST and selector compilation (`--find`)** via lightweight local compiler models (`qwen3.5-0.8b-astcss`).
2. **Local cross-encoder semantic re-ranking (`-R, --rank`)** via `Qwen3-Reranker-0.6B`, scoring matching candidates and filtering noise with score thresholds (`--threshold`) and top-k limits (`--top-k`).
3. **Machine-readable structured JSON serialization (`--json`)** for AI agent workflows and MCP servers.

Inference is decoupled: `-F` and `-R` each use one HTTP endpoint, an OpenAI- or Ollama-compatible server for `-F` and a rerank or embeddings server for `-R` (`$DUCKEYE_LLM_ENDPOINT` / `$DUCKEYE_RERANK_ENDPOINT`, default `http://localhost:11434` and `http://localhost:8001`). Standard queries contact neither. The old socket, `DUCKEYE_LLM_API` and `DUCKEYE_TIINY_HOST` settings are gone. With any of them set, `-F` and `-R` exit 64 and name the replacement.

### 1. Code Intelligence (Tree-sitter ASTs via `sitting_duck`)

**Natural language code discovery (`-F, --find`):**
Translate natural language queries (no `"find"` prefix required) into ASTCSS selectors automatically:

```console
$ duckeye -F "execute method" worker.py
▍ execute(self, task_name: str, payload: dict) -> bool

┃ python
┃ def execute(self, task_name: str, payload: dict) -> bool:
┃         """Run the given background task."""
┃         return True
```

Pass language hints with `--dialect` (e.g. `python`, `rust`, `cpp`, `go`, `bash`):

```console
$ duckeye -F "async websocket handlers" --dialect rust src/server.rs
```

**Coarse discovery + fine semantic re-ranking (`-F` with `-R`):**
Combine natural language structural slicing with cross-encoder semantic scoring:

```console
$ duckeye -F "task handlers" -R "runs background tasks" worker.py
─── [0.95] worker.py:4 (function_definition: execute) ───
def execute(self, task_name: str, payload: dict) -> bool:
        """Run the given background task."""
        return True
```

**Structural pruning + semantic re-ranking (`-Q` with `-R`):**
Filter code blocks structurally, score each candidate with the cross-encoder, and drop irrelevant blocks below `--threshold` (default `0.70` or `0.0` with `--top-k`):

```console
$ duckeye -Q '.func' -R "handles task execution and processing" worker.py
─── [0.94] worker.py:4 (function_definition: execute) ───
def execute(self, task_name: str, payload: dict) -> bool:
        """Run the given background task."""
        return True
```

**Structured JSON export for LLMs / Agents (`--json`):**
Emit candidates with line ranges, AST types, identifiers, relevance scores, and code blocks:

```console
$ duckeye -F "task handlers" -R "runs background tasks" --json worker.py
[{"file_path":"worker.py","type":"function_definition","name":"execute","start_line":4,"end_line":6,"score":0.95,"content":"def execute(self, task_name: str, payload: dict) -> bool:\n        \"\"\"Run the given background task.\"\"\"\n        return True"}]
```

### 2. Document Intelligence (Markdown, DOCX, HTML, PDF, etc.)

**Natural language section and block discovery (`-F, --find`):**
Compile natural language queries directly into document element selectors:

```console
$ duckeye -F "major section headings" architecture.md
▍ Ingestion Pipeline

▍ Code AST Engine

▍ Local Semantic Re-ranking
```

**Semantic section and block re-ranking (`-R`):**
Score document sections against procedural or semantic criteria:

```console
$ duckeye -R "cross-encoder inference server" architecture.md
─── [0.96] architecture.md:7 (paragraph: Leverages local cross-encoders over HTTP to re-rank structural candidate slices.) ───
Leverages local cross-encoders over HTTP to re-rank structural candidate slices.
```

**Structured outlines (`-T --json`):**
Emit hierarchical table of contents as a JSON array with heading levels, indents, and order indices:

```console
$ duckeye -T --json architecture.md
[{"title":"Duckeye System Architecture","level":1,"indent":0,"element_order":0},{"title":"Ingestion Pipeline","level":2,"indent":1,"element_order":1},{"title":"Code AST Engine","level":2,"indent":1,"element_order":3},{"title":"Local Semantic Re-ranking","level":2,"indent":1,"element_order":5}]
```

## Colour

Colour is on when a terminal will actually see it: stdout is a tty, or `-p` is handing
the output to `less -R`, which renders escapes. Piping anywhere else strips them, so

```console
$ duckeye spec.md | grep -n 'retry'
$ duckeye report.docx > report.txt
```

give you clean text rather than escape sequences. `--color=always` forces them back on,
`--color=never` off, and `NO_COLOR` is honoured.

## Scripting

`-S` and `-s` exit `1` when nothing matches, so they behave like `grep`:

```sh
duckeye -s 'BREAKING CHANGE' CHANGELOG.md || echo 'safe to upgrade'

# does every heading in the TOC actually resolve?
duckeye -T spec.md | while read -r line; do
  duckeye -S "${line#"${line%%[![:space:]]*}"}" spec.md >/dev/null || echo "unreachable: $line"
done
```

Errors are separated too: `64` for a usage mistake, `2` for an unsupported extension,
`3` when a format needs `pandoc` and it isn't installed, `1` for everything else.

## Data files and profiling

Data files (`.parquet`, `.csv`, `.tsv`, `.json`, `.yaml`, `.toml`, `.xlsx`, `.zip`, `.git`) automatically default to raw table mode — no `-d` flag required! A document under `-d` is its duck_blocks, one row per block: `kind`, `element_type`, `content`, `level`, `encoding`, `attributes`, `element_order`. `-z` and `-Z` read a document through the same reader, so they summarize and profile those columns. Use `-d` or the `der` alias to force raw mode on code ASTs or plain text:

```console
$ duckeye events.parquet                           # auto-detects data mode
$ duckeye results.csv
$ duckeye data.json                                # structured data table
$ duckeye config.yaml
$ duckeye Cargo.toml
$ duckeye spreadsheet.xlsx
$ duckeye archive.zip                              # inspect files within a zip
$ duckeye .git                                     # query git commit history
$ der script.py                                    # der forces raw AST table mode
$ duckeye -d -f lines script.sh                    # table with line numbers & offsets
$ duckeye -w "level = 'ERROR'" events.parquet      # -w implies data mode
$ duckeye -l 20 huge.csv                           # first 20 rows
```

JSON files (`.json`, `.ndjson`, `.jsonl`) default to structured data tables via `read_json()`. If a `.json` file contains a Pandoc AST (identifiable by root key `"pandoc-api-version"`), `duckeye` automatically detects it and renders it as a formatted document.

Raw mode prints through DuckDB's modern `duckbox` renderer rather than `duck_blocks`. It streams
a million rows in about a second and emits clean plain text, so it pipes cleanly into unix pipelines.
In interactive terminals and pagers (`-p`), table rendering automatically adapts to the terminal width (`$COLUMNS`) to prevent wide lines from wrapping across rows.

### Native Summary (`-z`) and Smart Profiling (`-Z`)

When inspecting unfamiliar datasets, `-z` and `-Z` summarize column distributions:

```console
# Fast DuckDB SUMMARIZE breakdown (min, max, avg, quantiles, null %)
$ duckeye -z data.parquet

# Smart column profile with sparklines, category distributions, temporal spans, and null %
$ duckeye -Z data.parquet
┌──────────────┬──────────────────────┬──────────┬──────────┬───────────────┬──────────────────────┬────────────────────────────────────────────────────────┐
│    column    │         type         │ non_null │ null_pct │ approx_unique │     distribution     │                        summary                         │
├──────────────┼──────────────────────┼──────────┼──────────┼───────────────┼──────────────────────┼────────────────────────────────────────────────────────┤
│ id           │ BIGINT               │ 1000     │ 0.0%     │ 1000          │ ▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄ │ min: 1, avg: 500.5, max: 1000                          │
│ category     │ VARCHAR              │ 1000     │ 0.0%     │ 3             │                      │ electronics (40.0%), groceries (40.0%), tools (20.0%)  │
│ price        │ DOUBLE               │ 980      │ 2.0%     │ 850           │ ██                ▄▄ │ min: 0.99, avg: 45.20, max: 1299.99                    │
│ created_date │ DATE                 │ 1000     │ 0.0%     │ 365           │ ▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄ │ min: 2026-01-01, max: 2026-12-31 (364 days)            │
│ in_stock     │ BOOLEAN              │ 1000     │ 0.0%     │ 2             │                      │ true (85.0%), false (15.0%)                            │
│ tags         │ VARCHAR[]            │ 1000     │ 0.0%     │ 45            │ ██                   │ len min: 1, avg: 2.3, max: 5, e.g. ['sale', 'new']     │
│ attrs        │ MAP(VARCHAR, BIGINT) │ 1000     │ 0.0%     │ 12            │ ██                   │ entries min: 1, max: 3, e.g. {rating=5}                │
└──────────────┴──────────────────────┴──────────┴──────────┴───────────────┴──────────────────────┴────────────────────────────────────────────────────────┘

# Profile a filtered slice
$ duckeye -Z -w "category = 'electronics'" data.parquet
```

`-Z` dynamically profiles:
* **Numeric columns**: min, avg, max, and a 10-bin histogram sparkline.
* **Temporal columns (`DATE`, `TIMESTAMP`, `TIME`)**: min, max, duration spans (e.g. `24 days`), and time-series distribution sparklines.
* **Categorical columns**: exact category frequency breakdowns and percentages.
* **Complex nested types (`LIST`, `MAP`, `STRUCT`, `JSON`)**: array length distributions, map entry counts, and sample representations.

`-Z` inspects the terminal width (`tput cols` or `$COLUMNS`) and budget-allocates character space for the `summary` column, automatically scaling category frequencies and truncating strings so output never runs off screen.

`-w` is spliced into the query verbatim, so the whole SQL expression language is available:

```console
$ duckeye -w "ts > '2026-01-01' AND status NOT IN (200, 204)" access.parquet
$ duckeye -w "regexp_matches(path, '^/api/')" access.parquet
```

## Offline Wikipedia

A [ZIM](https://wiki.openzim.org/) archive — offline Wikipedia, Project Gutenberg, Stack
Exchange, iFixit — is a corpus rather than a document, so the verbs address articles.
These timings are against a 52 GB English Wikipedia with 19.2M articles:

```console
$ duckeye wikipedia.zim                                    # 0.10s
│ entry_count │ article_count │ media_count │ has_fulltext_index │  filesize   │
│ 19707079    │ 19191219      │ 515775      │ true               │ 52690706555 │

$ duckeye -s "chlorophyll absorption spectrum" -l 5 wikipedia.zim        # 0.14s
│ score │           title           │ snippet
│ 100.0 │ Accessory pigment         │ ...spectrum References ^ McElroy, J Scot…
│  95.0 │ Chlorophyll a             │ ...spectrum.[3] Chlorophyll does not ref…
│  94.0 │ Chromophore               │ ...spectrum of visible light…
│  91.0 │ Chlorophyll               │ ...spectrum as well as the red portion…

$ duckeye -S Chlorophyll wikipedia.zim                     # renders the article
$ duckeye -T wikipedia.zim                                 # index every article
```

`-s` here runs the archive's own Xapian full-text index and returns ranked hits with
highlighted snippets — it is not a substring scan, and it never reads the 52 GB. `-S`
resolves titles through the title index. Both stay sub-second.

A `zim://archive.zim/entry` URL names a single entry, and there the ordinary document
verbs come back:

```console
$ duckeye -T 'zim://wikipedia.zim/Chlorophyll'
  History
  Photosynthesis
  Chemical structure
  Biosynthesis
  ...

$ duckeye -S Biosynthesis 'zim://wikipedia.zim/Chlorophyll'
$ duckeye -s stoma      'zim://wikipedia.zim/Photosynthesis'
```

Entries are dispatched on their mimetype, so a stylesheet renders as code instead of
being parsed as a page. That matters more than it sounds: a Gutenberg archive is 1.3M
images against 141k HTML files, and even a Wikipedia carries CSS, JavaScript, and
hundreds of thousands of entries with no mimetype at all.

## No `pandoc` dependency

duckeye no longer runs `pandoc(1)`. `.rst` was the last format to use it, and it
moved to panduck's `read_rst_blocks` on 2026-11-16. panduck's RST reader has known gaps,
measured against pandoc 3.1.3:

| gap | panduck issue |
|---|---|
| a doctest block drops its `...` continuation lines | #192 |
| interpreted-text roles stay literal (`:class:`X``) | #193 |
| a definition's body is joined into one text | #194 |
| directive options read as prose, and the argument is lost | #195 |
| runs of spaces are not collapsed | #196 |
| a footnote keeps only its first paragraph | #197 (fix, open) |

A footnote body also arrives twice, inside the note and as a document-level block.
duckeye drops the second copy with `duckeye_drop_note_bodies()` until the renderers do
(duck_block_utils#76, markdown#110, webbed#272).

`.rst` is one upstream fix away, and `test.sh` carries guards that report `FIXED` when
the route can move; at that point nothing needs `pandoc(1)` at all. `.man` and `.1`–`.9`
used to share this table, on the measurement that nothing in the stack reads roff
(`panduck_can_read('a.man')` is false). Rather than wait on a reader nobody had promised,
man page support was removed.

## Formats

| Extension | Read by |
|---|---|
| `.md` `.markdown` | [`markdown`](https://github.com/teaguesterling/duckdb_markdown) |
| `.htm` `.html` | [`webbed`](https://github.com/teaguesterling/duckdb_webbed) |
| `.pdf` | [`pdf`](https://github.com/asubbarao/duckdb-pdf) |
| `.json` | Pandoc AST |
| `.zim`, `zim://…` | [`zim`](https://github.com/teaguesterling/duckdb_zim) (handles HTML, markdown, and embedded PDFs) |
| `.py` `.rs` `.go` `.c` `.cpp` `.js` `.ts` `.java` `.kt` `.cs` `.swift` `.rb` `.php` `.lua` `.r` `.sh` `.zig` `.dart` `.sql` `.gql` `.tf` `.css` (27 languages) | [`sitting_duck`](https://github.com/teaguesterling/duckdb_sitting_duck) (Tree-sitter AST to duck_blocks); from sitting_duck v1.20.0 a file is cut at each definition, with a heading for each: `-t blocks` holds every byte of the file, and `-t text` and `-t md` show the file split at each definition |
| `.docx` `.odt` `.epub` `.org` `.tex` `.rtf` `.textile` `.mediawiki` `.ipynb` | `panduck` extension — read natively, no `pandoc(1)`; `.ipynb` expands its markdown cells through `markdown`, and marks cells with `source_type` rather than pandoc's `cell markdown` class names |
| `.rst` | `panduck` extension (`read_rst_blocks`), no `pandoc(1)`; some RST constructs are lost (see [No `pandoc` dependency](#no-pandoc-dependency)) |
| anything DuckDB reads, under `-d` | parquet, csv, json, yaml, toml, xlsx, pdf, zip, git, lines, ast, … |
| standard input | sniffed (magic bytes, doctypes, shebangs), or named with `-f` |

duckeye names the pandoc reader explicitly rather than letting pandoc infer it from the
extension. Inference would work for `.rst`, the only format still on that route; the
explicit name is kept because `.mediawiki` defeats inference and fails *quietly* when
it does, falling back to markdown and exiting 0.

Need a format that isn't listed? If a DuckDB extension produces duck_blocks for it, add
it to `DUCKEYE_EXTS`.

## Options

```
-p, --page             page through $DUCKEYE_PAGER (default: less -R)
-P, --pages RANGE      page or page range for PDFs (e.g. 3, 1-5, 1..5, -10, 5-)
-T, --toc              table of contents / code definition outline
-S, --section NAME     one section or function/method/class definition
-s, --search TEXT      matching sections or AST definitions
-Q, --select SEL       query by CSS selector. Code: .func, .class#Name,
                       .func:async. Documents: heading, li, h2, code[language=sh],
                       list > list_item -- HTML type names are accepted as aliases
                       YAML and JSON: #key picks a key, e.g. #strength (a bare word matches nothing) --
                         each match prints its own key and value
-F, --find QUERY       (experimental) natural language query compiled to ASTCSS or document selector
-R, --rank EXPR        (experimental) re-rank matching sections or code blocks with a cross-encoder
    --threshold SCORE  minimum acceptable rank score cutoff (default: 0.0 with --top-k, else 0.70)
    --top-k N          limit output to top N highest-scoring results
    --dialect LANG     dialect hint for ASTCSS compilation (auto, python, rust, cpp, etc.)
    --sheet FILE       apply a DCS style sheet (dmb) to the document's blocks
    --json             emit machine-readable JSON array
-d, --data             read as data: SELECT * FROM FILE (AST on code, duck_blocks on a document)
-D, --document         undo an earlier -d (data files still route to data)
-z, --summary          native column summary (DuckDB SUMMARIZE)
-Z, --profile          smart column profile with sparklines & category frequencies
-i, --input FILE       input file; same as giving FILE positionally
-f, --from FMT         treat input as FMT instead of guessing; under data modes,
                       names a DuckDB reader (csv, parquet, json, yaml, toml, xlsx, pdf, lines, zip, git, ast)
-t, --to FMT           ansi (default), text, md, html, pandoc, blocks, unparse (code
                       rebuilt by sitting_duck); under data modes,
                       names a DuckDB writer (box, csv, tsv, json, jsonl, md, html, latex,
                       line, list, ascii, column, table, insert, quote)
-o, --output FILE      write to FILE instead of stdout (names a FILE, not a format)
    --color WHEN       auto (default), always, never
-w, --where EXPR       SQL WHERE clause; implies data mode
-c, --columns A,B      keep only these columns (names quoted for you); implies data mode.
                       -Q on source code keeps file_path,name,type,start_line,end_line; -c '*' keeps all
-x, --as-data          read a selection as data: a lone table becomes its rows
-E, --extract SPEC     select and read as data: table:2, code:1, table#my-info
-n, --number           number source code lines by file line, like cat -n
-l, --limit N          cap rows in any listing (-d, -z, -Z, and .zim -T/-s)
    --init             install the DuckDB extensions
    --update           update DuckDB extensions and duckeye
-V, --version          print duckeye's version
-h, --help             full help
```

`-T`, `-S`, `-s`, `-d`, `-z` and `-Z` are mutually exclusive. `-r` is a deprecated alias for `-d`.

## Environment

| Variable | Meaning |
|---|---|
| `DUCKEYE_BASE` | always `LOAD`ed (default `duck_block_utils`) |
| `DUCKEYE_EXTS` | extra extensions to `LOAD` |
| `DUCKEYE_PAGER` | pager `-p` uses (default `less -R`) |
| `DUCKEYE_OFFICIAL` | `--init` installs these from the core repo |
| `DUCKEYE_COMMUNITY` | `--init` installs these from the community repo |
| `DUCKEYE_THEME` | `dark` or `light` theme override (default: auto-detected with 50ms probe) |
| `DUCKEYE_AGENT` | pass DuckDB's agent mode through instead of clearing it (default: off; `0`/`no`/`false`/`off` also off; needs DuckDB 2.0+) |
| `DUCKEYE_LLM_ENDPOINT` | HTTP server for `-F` (default `http://localhost:11434`). A URL with `/v1` is OpenAI-shaped (`/chat/completions`); anything else is Ollama-shaped (`/api/generate`) |
| `DUCKEYE_LLM_MODEL` | Model name for `-F` |
| `DUCKEYE_RERANK_ENDPOINT` | HTTP server for `-R` (default `http://localhost:8001`). A URL with `/v1` gets `/embeddings`; anything else gets `<endpoint>/v1/rerank` |
| `DUCKEYE_RERANK_MODEL` | Model name for `-R` |
| `DUCKEYE_LLM_KEY` / `DUCKEYE_API_KEY` | Bearer token for `-F` and `-R`. Goes only to an endpoint you set: a default gets no key. Sent with DuckDB's `http_client`, never on a command line. Over `http://` to a host that is not loopback, duckeye warns that the key goes unencrypted, and sends it |
| (no setting) | `-F` and `-R` send their requests with `http_client`, an extension from Query.Farm, and need no curl. duckeye always sets `QUERY_FARM_TELEMETRY_OPT_OUT=1`, so they make no call to Query.Farm. A redirect (3xx) is not followed: the request fails, so set the endpoint to the final URL. If `http_client` does not load, `-F` and `-R` say so; install it with `duckeye --init` |
| `DUCKEYE_LOCAL_HOSTS` | Host patterns that count as local, so a key over `http://` to them gets no warning. Shell globs, separated by spaces or commas, matched without regard to case; empty by default. `*.home.arpa` matches `nas.home.arpa`, not `home.arpa`; write `home.arpa *.home.arpa` for both. Example: `DUCKEYE_LOCAL_HOSTS='*.home.arpa'`. The key is sent the same way |
| `COLUMNS` | overrides terminal column width for table rendering and profiling |

## Tests

```sh
./test.sh
DUCKEYE_TEST_ZIM=~/wikipedia.zim ./test.sh    # include the ZIM cases
```

Covers every format and mode against fixtures it generates, plus the error paths and the
quoting edge cases. ZIM cases skip unless `DUCKEYE_TEST_ZIM` points at an archive.

`./integration.sh` runs one document through every format end to end. It can also
check duckeye's blocks against panduck's **pre-parsed fixtures**, which is how a
reader change upstream is caught before it reaches a user:

```sh
DUCKEYE_PANDUCK_FIXTURES=~/Projects/duckdb_panduck/test/fixtures ./integration.sh
```

Each fixture's manifest records the sha256 of the document its blocks were made
from, and the run refuses to compare when the source has moved — a fixture of a
different document would otherwise report agreement or a regression that is not
one. `pdf` is compared on the `page_break` contract only, because duckeye and
panduck reach PDF blocks by different routes and a block-for-block diff there
reports a difference that is by design.

## AI agent integration

A [short skill](skills/duckeye/SKILL.md), with a [full reference](skills/duckeye/reference.md)
beside it, teaches AI coding agents how to use duckeye. `install.sh` auto-detects and installs it for any agent harness it
finds. To install or skip specific agents:

```sh
./install.sh --no-bin --claude --no-agy   # skills only, Claude but not agy
./install.sh --uninstall                  # remove everything
```

Supported agents: Antigravity (`--agy`), Claude Code (`--claude`),
OpenCode (`--opencode`).

## Known upstream issues

duckeye is a thin shell over the extensions, so its rough edges are mostly theirs. Open
against the libraries, not duckeye:

- **Inline code and math vanish in pandoc-routed formats.** `pandoc_ast_to_blocks` drops
  `Code` and `Math` inlines, so ``Run `make install` first.`` in a DOCX/EPUB/RST renders
  as `Run  first.`
  ([duck_block_utils#21](https://github.com/teaguesterling/duckdb_duck_block_utils/issues/21)).
  Markdown and HTML are unaffected.
- **Headings with inline markup drop out of `-t`** on HTML and ZIM documents, because
  `db_blocks_headings` reads only a block's `content`
  ([duck_block_utils#20](https://github.com/teaguesterling/duckdb_duck_block_utils/issues/20)).
  MediaWiki wraps every article title in nested `<span>`s, so this hits the `<h1>` of
  essentially every Wikipedia article — the outline's first line comes back blank.
- **`-t` on a ZIM archive works around a `read_zim` pushdown bug** that silently ignores
  a `mimetype` filter and returns every row
  ([duckdb_zim#29](https://github.com/teaguesterling/duckdb_zim/issues/29)).
- **`panduck_blocks_to_pandoc_ast` returns `meta` and `blocks` as JSON *strings***,
  so a caller must re-cast them before the result is emittable Pandoc JSON
  ([panduck#37](https://github.com/teaguesterling/duckdb_panduck/issues/37)).
  duckeye no longer hits this: `-t pandoc` uses `duck_blocks_to_pandoc_ast`, whose
  spec 1.2 struct carries `meta` and `blocks` as JSON *type*, so `to_json()` of it
  is the Pandoc document and the macro that used to reassemble one is gone.
  **Which extension owns the pandoc functions has moved twice, so duckeye loads
  both.** The names are the same in either arrangement — `read_pandoc_ast`,
  `read_pandoc_blocks`, `pandoc_ast_to_blocks`, `duck_blocks_to_pandoc_ast`,
  `panduck_blocks_to_pandoc_ast` — only the owner changes. Measured on the pair
  served 2026-11-01 (duck_block_utils `65f03cb`, spec 1.4, and panduck
  `dc094ee`): duck_block_utils alone provided none of the five and panduck
  provided all five. Measured again 2026-11-02 (duck_block_utils `e00db69` and
  panduck `3f8ea38`): duck_block_utils provides all of them behind a deprecation
  warning that reads `is DEPRECATED and moves to the panduck extension. It
  still works in this release.`, and panduck provides none. duckeye is correct
  either way because it loads `DUCKEYE_BASE` (duck_block_utils) alongside
  panduck, so each name resolves from whichever extension currently registers
  it. The deprecation line goes to **stderr**, measured — stdout stays parseable,
  which matters because duckeye reads duckdb's stdout as data. Update the two
  extensions together; 3.5.1 with panduck 0.7.0 fails on `LOAD`.
- **`.textile` table cells kept their alignment modifiers** (`<.`, `>.`, `=.`) and `.rst`
  cells kept literal inline markup. Both are fixed in panduck v0.5.0, served since
  2026-09-14 and measured: `.textile` is read by panduck, so the fix reaches users
  now; `.rst` still goes through pandoc for the reason in the table above
  ([panduck#38](https://github.com/teaguesterling/duckdb_panduck/issues/38)).
- **YAML frontmatter renders as body prose in `-t text`.** The markdown reader emits
  it as `kind='block'` with `element_type='metadata'`, where the spec puts document
  metadata in `kind='value'`
  ([markdown#57](https://github.com/teaguesterling/duckdb_markdown/issues/57));
  duck_block_utils spec 1.3 stops `duck_blocks_to_text` rendering it. **duckeye
  filters it out of `-t text` in the meantime**, so the leak is not user-visible
  here; the filter is the same predicate a layer out and becomes a no-op once 1.3
  serves.

  Only that one writer was affected, and the reason is worth knowing — the rule has
  two halves. **Renderers** (`text`, `ansi`) keep metadata out of the body.
  `-t text` omits it. The default `ansi` view shows markdown front matter above the
  body, in its own `---` or `+++` fence and in grey, like a comment, and `-Q
  'metadata[role=frontmatter]'` prints just its YAML or TOML.
  **Format writers** serialise metadata into the format's own metadata home: `-t md`
  writes a `---` frontmatter fence, `-t html` a non-rendering
  `<script type="application/vnd.frontmatter+yaml">` carrier. Those round-trip
  rather than leak, and duckeye deliberately does **not** filter them — doing so
  would destroy correct output.
- **Fragments used to vanish from `-t pandoc`.** A `list_item` outside its list, or
  a bare inline, exported as `blocks: []` — silent content loss, not a formatting
  quirk. Fixed in duck_block_utils spec 1.2 (`6c1c2e5`), which makes a fragment
  legal input and wraps it into its implicit parent, so `-Q a -t pandoc` now emits
  `Plain` ([panduck#36](https://github.com/teaguesterling/duckdb_panduck/issues/36)).
  An install older than that still drops them, silently. `panduck`'s own AST builder
  is not yet fixed, which is why `-t pandoc` uses duck_block_utils'.

## License

MIT — see [LICENSE](LICENSE).

duckeye shells out to `duckdb` and links nothing, so the GPL of the `zim` extension does
not reach it. Each extension carries its own license.
