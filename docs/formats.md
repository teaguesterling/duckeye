# Supported Formats

`duckeye` dispatches files based on their extension or magic bytes to the optimal DuckDB parser or tool.

## Document Formats (Rich Terminal Rendering)

| Format | Extensions | Parser Engine | Capabilities |
|---|---|---|---|
| **Markdown** | `.md`, `.markdown` | `markdown` DuckDB extension | Full block model, nested headings, code blocks, lists, blockquotes |
| **HTML / XML** | `.htm`, `.html`, `.xhtml`, `.xml` | `webbed` DuckDB extension | High-speed DOM parsing, tag sanitization, structured layout |
| **PDF** | `.pdf` | `pdf` DuckDB extension | Text layer extraction, OCR, heading hierarchy, page markers, page range slicing (`-P`) |
| **Pandoc AST** | `.json` | `duck_block_utils` | Native conversion of Pandoc JSON AST into terminal blocks |
| **Word Documents** | `.docx` | `panduck` (native) | Headings, styled text, tables, embedded lists |
| **OpenDocument** | `.odt` | `panduck` (native) | Headings, document hierarchy, formatting |
| **EPUB Books** | `.epub` | `panduck` (native) | Chapter outlines, table of contents, book text |
| **LaTeX** | `.tex`, `.latex` | `panduck` (native) | Mathematical equations, sections, cross-references |
| **reStructuredText**| `.rst` | `panduck` (native) | Python docstrings, Sphinx manuals, section hierarchies (some RST constructs are lost; see the README) |
| **Org-Mode** | `.org` | `panduck` (native) | Emacs outlines, task lists, code snippets |
| **Jupyter Notebook**| `.ipynb` | `panduck` (native) | Markdown cells and executed code cells |
| **MediaWiki** | `.mediawiki` | `panduck` (native) | Wikipedia markup, templates, section headers |
| **RTF / Textile** | `.rtf`, `.textile` | `panduck` (native) | Rich text & Textile document structures |
| **Source Code ASTs**| `.py`, `.rs`, `.go`, `.c`, `.cpp`, `.js`, `.ts`, `.java`, `.kt`, `.cs`, `.swift`, `.rb`, `.php`, `.lua`, `.r`, `.sh`, `.zig`, `.dart`, `.sql`, `.gql`, `.tf`, `.css` (27 languages) | `sitting_duck` DuckDB extension | Tree-sitter AST parsing, class/function hierarchies, definition outlines, doc conversion |
| **openZIM Archives**| `.zim`, `zim://...` | `zim` DuckDB extension | Multi-gigabyte offline archives, Xapian search, embedded PDFs |

### PDF pages

Each page begins with a **page break marker**, rendered as a dimmed labelled rule:

```console
$ duckeye report.pdf
── page 1 ──────────────────────────────────────────

Executive summary ...
```

Pages are a **separate axis from the heading outline**. A page break is a marker —
an `hr` that knows its number — not a section, so `-T` shows only headings the
document actually contains. Markers appear whether or not `-P` is given.

`-P` pushes the range down into the reader, so pages outside it are never parsed;
asking for two pages of four hundred reads two.

### Whole-file code views

The view of a whole source file depends on the `sitting_duck` version.

* **sitting_duck v1.19.0 and older:** the file is one code block. `-t text` prints the
  file as it is, and `-t blocks` holds one `code` block.
* **sitting_duck v1.20.0 and newer:** the file is cut at each definition, with a heading
  for each one. `-t blocks` keeps every byte of the file. `-t text` and `-t md` show the
  file split at each definition.

`duckeye --update` gets the newest `sitting_duck` that the community registry serves.

---

## Data & Config Formats (Automatic Raw / Summary / Profile)

Data files automatically default to data table mode without requiring `-d` (or can be forced with the `der` alias). Under data modes (`-d`, `-z`, `-Z`, `der`), `duckeye` opens files via DuckDB's fast columnar scanner:

| Format | Extensions | Engine | Reader Function |
|---|---|---|---|
| **Apache Parquet** | `.parquet`, `.pq` | Core DuckDB | `read_parquet()` |
| **CSV / TSV** | `.csv`, `.tsv` | Core DuckDB | `read_csv()` |
| **JSON / NDJSON** | `.json`, `.jsonl`, `.ndjson` | Core DuckDB | `read_json()` |
| **YAML** | `.yaml`, `.yml` | `yaml` extension | `read_yaml()` |
| **TOML** | `.toml` | `toml` extension (no build for DuckDB v2.0.1, so `.toml` does not read there) | `parse_toml()` |
| **Excel Spreadsheets** | `.xlsx`, `.xls` | `excel` extension | `read_xlsx()` |
| **ZIP Archives** | `.zip` | `zipfs` extension | `zip_contents()` |
| **Git Repositories**| `.git`, `*.git` | `duck_tails` extension | `git_log()` |
| **Line-Indexed Text**| `-f lines <file>` | `read_lines` extension | `read_lines()` |
| **Source Code AST**| `.py`, `.rs`, `.go`, `-f ast:LANG` | `sitting_duck` extension | `read_ast(..., peek := 'full')` |

---

## Format families

`-f` also takes a reader family, as `FAMILY:SUB`. duckeye splits at the first `:`.
It changes only the family to lower case, so a sub such as `log:regexp:^ERR` keeps its case.

| Family | You type | What you get |
|---|---|---|
| `ast:LANG` | `duckeye -f ast:py script` | The file as code in language `LANG`. A bare `-f ast` finds the language from the content |
| `log[:FORMAT]` | `duckeye -f log:pytest_text ci.log` | A log as blocks. A bare `-f log` finds the log format. Under `-d`, the event table, which `-w` filters |
| `transcript[:RUNTIME]` | `duckeye -f transcript:claude-code s.jsonl` | A session transcript as blocks. Under `-d`, the event table |
| `doc:FMT` | `duckeye -f doc:html page.txt` | The same as `-f FMT`: the document reader for `FMT` |
| `data:FMT` | `duckeye -f data:json events.json` | The data reader for `FMT`. Implies `-d` |

`-Q` works on `ast` only. `log` and `transcript` need extra parts:

* `log` needs a panduck with format families, a release after v0.15.0.
  `duckeye --update` installs the newest one the registry serves.
* `log` also needs `duck_hunt`, which `duckeye --init` installs.
* `transcript` needs no panduck. It needs `quackie_stack`. It is not on the community registry, so build it
  from its repository.

```console
$ duckeye -f ast:py service.py
┃ py
┃ import asyncio
…
$ duckeye -f doc:html page.txt
▍ Page

▍ Part

Body text.
$ duckeye -f data:json events.json | cat
{"level":"ERROR","msg":"disk full"}
{"level":"INFO","msg":"ok"}
```

### Exit codes for `-f`

| Code | When | Example message |
|---|---|---|
| `64` | An unknown family | `duckeye: unknown format family 'bogus' in -f bogus:x; the families are ast, log, transcript, doc, data` |
| `64` | A data format named as a document | `duckeye: -f doc:csv: duckeye reads csv only as data; use -f data:csv` |
| `64` | A document format named as data | `duckeye: -f data:docx: duckeye reads docx only as a document; use -f doc:docx` |
| `64` | `-Q` with `log` or `transcript` | `duckeye: -Q is for ast: -f log reads events, not a syntax tree. Drop -Q, or filter rows with -w` |
| `64` | `data:FMT` with `-T`, `-S` or `-s` | `duckeye: -f data:json reads rows; it does not combine with -T, -S or -s` |
| `64` | `data:FMT` with `-D` | `duckeye: -D reads FILE as a document; -f data:json reads rows. Use -f doc:json` |
| `64` | `doc:FMT` with `-z` or `-Z` | `duckeye: -f doc:html reads a document; -z and -Z summarise data. Use -f data:html` |
| `2` | The panduck has no format families | ``duckeye: -f log needs a panduck with format families (panduck_reader_families); run `duckeye --update` `` |

---

## JSON & Format Sniffing

### JSON Files: Data vs. Pandoc AST
- **Data JSON** (`.json`, `.ndjson`, `.jsonl`): Defaults to structured tabular data via `read_json()`.
- **Pandoc AST JSON**: If the JSON contains the root key `"pandoc-api-version"`, `duckeye` automatically detects it as a document and renders it through the rich document pipeline.

### Input Sniffing
When reading standard input (`cat file | duckeye -` or bare pipes) or extensionless files, `duckeye` inspects initial bytes:

* `%PDF` &rarr; PDF
* Zip magic bytes (`PK\x03\x04`) + internal manifest check &rarr; DOCX, EPUB, or ODT (or raw ZIP)
* `<!DOCTYPE html` or `<html>` &rarr; HTML
* `"pandoc-api-version"` &rarr; Pandoc AST JSON
* Shebangs (`#!...python`, `#!...sh`, `#!...ruby`, `#!...node`) &rarr; Source code AST
* Default fallback &rarr; Markdown

---

## Git URIs (`git://<path>@<ref>`)

`duckeye` supports reading any document, AST, or data file directly from a git commit, tag, or branch using the `git://` protocol:

```bash
# Read markdown at a specific tag
duckeye 'git://README.md@v0.12.0'

# Outline code definitions at HEAD~1
duckeye -T 'git://src/main.rs@HEAD~1'

# Search past version of a document
duckeye -s 'Install' 'git://docs/installation.md@v0.10.0'
```
