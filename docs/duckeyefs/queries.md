# Queries and verbs

## `dynamic/`

Each companion has a `dynamic/` folder. A query is a path of `field:value` terms, then a
result file:

```sh
cat 'src/.@/server.py/dynamic/kind:fn/text:key/units.tsv'
cat 'docs/.@/guide.md/dynamic/in:configure/text:port/hits.md'
cat 'src/.@/server.py/dynamic/.fn#serve/hits'
cat '.@/docs/dynamic/text:timeout/hits'          # every file under docs
```

Terms combine with AND, in any order. Quote the path in a shell.

| Term | Matches |
|---|---|
| `text:WORDS` | blocks that hold every word, case ignored; a space or `+` between words |
| `sel:SELECTOR` | a duckeye CSS selector; a term that starts with `.`, `#` or `[` is one |
| `kind:K` | one kind folder: `fn`, `type`, `var`, `mod`, `sec`, `code`, `table`, `col`, `sheet` |
| `name:GLOB` | units whose key matches the glob (`*`, `?`), case ignored |
| `in:KEY` | only inside one unit, or one column or sheet |
| `lines:A-B` | blocks that overlap lines A to B (rows, for data) |
| `level:L`, `source:S` | log entries |

A block is a paragraph, list item, table or code fence of a document, a line of code, a
log entry, or a row of data.

| Result | Holds |
|---|---|
| `hits` | each match: a header line, then its text |
| `hits.md`, `hits.json` | the same as Markdown or JSON Lines |
| `units.tsv` | one row per unit with a match, with the outline's columns |
| `error.txt` | why a term could not be read |

```sh
cat 'src/.@/server.py/dynamic/lines:14-16/hits'
```

```text
ast/fn/WidgetStore.add L14 (unit L14-18):
14	    def add(self, key, value):

ast/fn/WidgetStore.add L15 (unit L14-18):
15	        """Add one widget."""

ast/fn/WidgetStore.add L16 (unit L14-18):
16	        if key in self.items:
```

Rules:

- In a value, `/` is `%2F` and `%` is `%25`. Spaces are literal.
- A part with no field is an error: `dynamic/timeout/hits` does not exist, and
  `dynamic/timeout/error.txt` says:

```text
`timeout` has no field. Use text:timeout to search for it.
Fields: text: sel: kind: name: in: lines: level: source:. Read dynamic/README.md.
```

- A hits file holds at most 60 matches for each file. A block longer than 600 characters
  is cut with ` ...`.

## `bin/`

Each companion has a `bin/` folder of short scripts that run as you:

| Verb | Does | Usage |
|---|---|---|
| `bin/search` | `cat dynamic/text:WORDS/hits` | `bin/search [-k KIND] [-f md\|json\|units] WORDS...` |
| `bin/select` | `cat dynamic/sel:SELECTOR/hits` (documents, code, folders) | `bin/select [-f md\|json\|units] SELECTOR` |
| `bin/duckeye` | the `duckeye` CLI on this file | `bin/duckeye ARGS...` |
| `bin/duckdb` | DuckDB with this file as database `f` | `bin/duckdb [-c SQL]` |

A wrong option or a missing argument ends `search` and `select` with status 64.

The views in `bin/duckdb` depend on the model:

| Model | Views |
|---|---|
| `doc` | `blocks`, `sections`, `code`, `headings`, `links`, `images`, `metadata`, `tables`, one per table |
| `ast` | `ast`, `outline`, `fn`, `type`, `var`, `mod` |
| `log` | `log` |
| `data` | `data`, `schema`, `outline`, one per sheet; a database gives its own tables |

`bin/duckeye` and `bin/duckdb` need `duckeye` and `duckdb` on your `PATH`. They can do
anything those programs can. For `doc` and `ast`, DuckDB must also load the extensions:
see [the setup](troubleshooting.md#duckdb-setup-for-bin-verbs). `--no-bin` leaves `bin/`
out.
