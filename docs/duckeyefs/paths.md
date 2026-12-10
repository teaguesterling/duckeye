# Paths

## Where the views are

- `P/.@/F/` holds the views of the file `F` in the folder `P`.
- `P/.@/D/` holds the views of the subfolder `D`: folder-wide tables such as
  `.@/docs/outline.tsv` (one row per unit, every file under `docs`).
- `.@/.@/` holds the views of the top folder itself.
- A real file or folder named `.@` in your project wins. duckeyefs leaves it alone.

## The grammar

```text
.@/FILE/README.md                       what is here, with real paths
.@/FILE/outline.tsv                     one row per unit (also .json, .md)
.@/FILE/MODEL.FMT                       the whole file: doc.md, log.tsv, data.csv
.@/FILE/MODEL/KIND/KEY[.FMT]            one unit: doc/sec/installer-options.md
.@/FILE/MODEL/KEY[.FMT]                 short form, any kind: ast/conn.serve
.@/FILE/dynamic/TERM/.../hits           a query (see Queries and verbs)
.@/FILE/bin/VERB                        search, select, duckeye, duckdb
.@/FILE/error.txt                       only when the file could not be read
```

## Models and kind folders

| Model | Files | Kind folders | Fixed tables |
|---|---|---|---|
| `doc` | `.md`, `.markdown`, `.rst`, `.docx`, `.odt`, `.epub` | `sec/` sections, `code/` code blocks, `table/` tables | `links.tsv`, `images.tsv`, `metadata.tsv` |
| `ast` | source code in the languages sitting_duck reads | `fn/` functions and methods, `type/` classes and other types, `var/` variables and fields, `mod/` modules | `imports.tsv` |
| `log` | `.log` | `level/LEVEL`, `source/SOURCE` | |
| `data` | `.csv`, `.tsv`, `.parquet`, `.json`, `.jsonl`, `.yaml`, `.xlsx` | `col/` columns, `sheet/` sheets | `schema.tsv`, `summary.tsv` |

A kind folder that would be empty is not listed.

## Keys

A key is the chain of names from the outermost unit to the unit, joined with `.`:

- A section: its `{#id}`, else its title in lower case with `-` between words.
  "Installer options" is `installer-options`.
- A code block: the key of its section; the second in a section is `~2`.
- A table: panduck's view name, so `doc/table/prices` and `FROM prices` in
  `bin/duckdb` are the same table.
- A definition: its name, after its type for a method: `conn.serve`,
  `ArgumentParser.exit`.
- A column or sheet: its name as DuckDB reports it. `/` is `%2F`, `%` is `%25`.

You can give part of a key. duckeyefs tries an exact match, then a suffix (`serve`
finds `conn.serve`), then a part of the name with case ignored. Several matches give a
list of paths to choose from.

## Formats

The bare name always works. Add an extension for another format:

| View | Formats |
|---|---|
| `doc.FMT`, `doc/sec/KEY` | `.md`, `.txt`, `.html`, `.json` |
| `doc/table/KEY`, `data/sheet/NAME` | `.md`, `.json`, `.tsv`, `.csv` |
| `ast/KIND/KEY`, `doc/code/KEY` | `.md`, `.json`, and the source extension (`.py`, `.go`, `.sh` ...) for the code with no line numbers |
| tables (`outline`, `log`, `schema`, `summary`) | `.tsv`, `.json`, `.md` |

`.json` on a table means JSON Lines: one object a line.
