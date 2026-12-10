# Queries and verbs

## `dynamic/`

Each companion has a `dynamic/` folder. A query is a path of `field:value` terms, then a
result file:

```sh
cat '.@/server.go/dynamic/kind:fn/text:timeout/hits'
cat '.@/installation.md/dynamic/in:installation/text:sudo/hits.md'
cat '.@/server.go/dynamic/.fn:async/units.tsv'
cat '.@/docs/dynamic/text:max header/hits'          # every file under docs
```

| Term | Matches |
|---|---|
| `text:WORDS` | blocks that hold every word, case ignored |
| `sel:SELECTOR` | a duckeye CSS selector; a term that starts with `.`, `#` or `[` is one |
| `kind:K` | one kind folder: `fn`, `type`, `var`, `mod`, `sec`, `code`, `table`, `col`, `sheet` |
| `name:GLOB` | units whose key matches the glob |
| `in:KEY` | only inside one unit, or one column or sheet |
| `lines:A-B` | units or blocks that overlap lines A to B (rows, for data) |
| `level:L`, `source:S` | log entries |

| Result | Holds |
|---|---|
| `hits` | each match: a header line, then its text |
| `hits.md`, `hits.json` | the same as Markdown or JSON Lines |
| `units.tsv` | one row per unit with a match, with the outline's columns |
| `error.txt` | why a term could not be read |

Rules:

- Terms can come in any order.
- In a value, `/` is `%2F` and `%` is `%25`. Spaces are literal; quote the path.
- A part with no field is an error, not a search: `dynamic/timeout/hits` gives
  `error.txt` that says to use `text:timeout`.

## `bin/`

Each companion has a `bin/` folder of short scripts that run as you:

| Verb | Does |
|---|---|
| `bin/search WORDS...` | `cat dynamic/text:WORDS/hits`. `-f md`, `-f json`, `-f units`; `-k KIND` |
| `bin/select SELECTOR` | `cat dynamic/sel:SELECTOR/hits`, same flags |
| `bin/duckeye ARGS...` | the `duckeye` CLI on this file |
| `bin/duckdb [ARGS...]` | DuckDB with this file attached as `f`, with views named like the folders |

```sh
.@/server.go/bin/search timeout
.@/server.go/bin/duckdb -c "FROM fn WHERE name LIKE 'serve%'"
.@/report.md/bin/duckdb -c 'FROM prices'
```

`bin/duckeye` and `bin/duckdb` need `duckeye` and `duckdb` on your `PATH`. They can do
anything those programs can. `--no-bin` leaves `bin/` out.
