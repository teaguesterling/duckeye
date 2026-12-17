# Paths

## Where the views are

- `P/.@/F/` holds the views of the file `F` in the folder `P`.
- `P/.@/D/` is the subfolder `D` again: it lists the companions of the files in `D`, and
  its own subfolders, the same as `P/D/.@/`. So `.@/docs/sub/guide.md/outline.tsv` works
  from the root.
- `P/.@/.@/` holds the views of the folder `P` itself: tables and queries over every file
  under it. At the root, `.@/.@/` is the whole project, and `.@/docs/.@/outline.tsv` is
  every file under `docs`.
- `.@/` itself lists only companions and subfolders. There is no `.@/README.md`; read
  `.@/.@/README.md`.
- Listing `.@/` or `.@/D/` builds nothing. The first read of a folder's own views
  (`.@/D/.@/`) reads every file under it.
- A real file or folder named `.@` in your project wins. duckeyefs leaves it alone.
- A file whose name starts with `.` has no companion.

## The grammar

```text
.@/FILE/README.md                       what is here, with real paths
.@/FILE/outline.tsv                     one row per unit (also .json, .md)
.@/FILE/MODEL.FMT                       the whole file: doc.md, log.tsv, data.csv
.@/FILE/MODEL/KIND/KEY[.FMT]            one unit: doc/sec/ports.md
.@/FILE/MODEL/KEY[.FMT]                 short form, any kind: ast/add.py
.@/FILE/KIND/KEY                        short form for some kinds: col/email
.@/FILE/dynamic/TERM/.../RESULT         a query (see Queries and verbs)
.@/FILE/bin/VERB                        search, select, duckeye, duckdb
.@/FILE/as/MODEL/...                    read the file as another model
.@/DIR/                                 the subfolder DIR: its files and subfolders
.@/.@/outline.tsv                       every file under this folder (also bin/, dynamic/)
.@/FILE/error.txt                       only when the file could not be read
.@/.duckeye/config                      the format pins that apply here
.@/.duckeye/bin/set-format              pin a format
```

## Models and kind folders

| Model | Files | Kind folders | Fixed files, under `.@/FILE/` |
|---|---|---|---|
| `doc` | `.md`, `.markdown`, `.rst`, `.docx`, `.odt`, `.epub` | `sec/`, `code/`, `table/` | `doc.md`, `doc/links.tsv`, `doc/images.tsv`, `doc/metadata.tsv` |
| `ast` | source in the languages sitting_duck reads | `fn/`, `type/`, `var/`, `mod/` | `ast/imports.tsv` |
| `log` | `.log` | `log/level/`, `log/source/` | `log.tsv`, `log.json`, `log.md` |
| `data` | `.csv`, `.tsv`, `.parquet`, `.pq`, `.json`, `.jsonl`, `.ndjson`, `.yaml`, `.yml`, `.xlsx`, `.duckdb`, `.sqlite`, `.sqlite3`, `.db` | `data/col/`, `data/sheet/` (databases: `data/SCHEMA/TABLE/`) | `data/schema.tsv`, `data/summary.tsv` (databases: `data/SCHEMA/TABLE/schema.tsv`) |

A kind folder or fixed file with nothing in it is not listed. A `.db` file is data only if
its first bytes say SQLite or DuckDB.

## Keys

A key is the name of the unit:

- A section: its `{#id}`, else its title in lower case with `-` between words.
  "Installer options" is `installer-options`.
- A section key adds the parent name **only when two keys clash**. With `Install` under
  both `Linux` and `macOS`, the keys are `linux.install` and `macos.install`. Without a
  clash, `Ports` under `Configure` is just `ports`.
- A code block: the key of its section; the second in a section is `~2`.
- A table: panduck's view name, so `doc/table/limits` and `FROM limits` in `bin/duckdb`
  are the same table.
- A definition: its name, with its type for a method: `Client.Get`, `WidgetStore.add`.
- A log level or source: its name in lower case.
- A column or sheet: its name as DuckDB reports it. `/` is `%2F`, `%` is `%25`.

You can give part of a key. duckeyefs tries an exact match, then a suffix (`add` finds
`WidgetStore.add`), then a part of the name with case ignored. Several matches give a
list of at most 30 paths:

```text
# 2 units match install; read one of these:
doc/sec/linux.install
doc/sec/macos.install
```

## Formats

The bare name always works. Add an extension for another format:

| View | Extensions |
|---|---|
| the whole document | `doc.md` only |
| `doc/sec/KEY` | `.md`, `.json` (bare: source line numbers) |
| `doc/code/KEY` | `.md`, `.json`, and the language extension, such as `.sh` |
| `ast/KIND/KEY` | `.md`, `.json`, and the source extension, such as `.py` (bare: line numbers) |
| `doc/table/KEY`, `data.`, `data/sheet/NAME` | `.tsv`, `.csv`, `.json`, `.md` |
| `outline`, `log`, `links` | `.tsv`, `.json`, `.md` (where listed) |

`.json` on a table means JSON Lines: one object a line. There is no `.txt` or `.html`
form.

## `as/`

`as/` reads a file as a model you choose:

- `as/log/log.tsv` or `as/log/fmt/FORMAT/log.tsv`
- `as/data/fmt/csv/data.tsv` (also `tsv`, `json`, `jsonl`, `parquet`, `yaml`, `xlsx`)
- `as/ast/fmt/LANG/outline.tsv`
- `as/doc/fmt/markdown/doc.md`

A file with no model, such as `stock.dat`, lists these paths in its `README.md`. When the
reader fails, `as/MODEL/error.txt` says why. `as/doc/fmt/markdown/` works for a file with
any name, such as `notes.txt`.
`as/` has no `dynamic/` or `bin/`.
