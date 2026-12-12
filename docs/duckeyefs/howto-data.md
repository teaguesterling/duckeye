# How to work with data files

CSV, TSV, Parquet (`.parquet`, `.pq`), JSON (`.json`, `.jsonl`, `.ndjson`), YAML
(`.yaml`, `.yml`), XLSX, DuckDB and SQLite files get the `data` model.

YAML and XLSX need Python 3 with `PyYAML` and `openpyxl` respectively, on the `PATH` of
the duckeyefs process. See [Troubleshooting](troubleshooting.md#yaml-or-xlsx-gives-errortxt).

## See the columns

```sh
cat data/.@/users.csv/data/schema.tsv
```

```text
column	type	null
id	BIGINT	YES
name	VARCHAR	YES
email	VARCHAR	YES
plan	VARCHAR	YES
logins	BIGINT	YES
```

`data/summary.tsv` gives the minimum, maximum, distinct count, mean and more for each
column. `outline.tsv` gives one row per column, with the type in the `kind` column.

## Read rows or one column

```sh
cat data/.@/users.csv/data.tsv            # all rows, with a row number
cat data/.@/users.csv/data/col/email      # one column, values only
```

```text
ada@example.com
grace@example.com
alan@example.com
edsger@example.com
```

`data.csv`, `data.json` and `data.md` give other formats.

## Filter

`in:COLUMN` limits a search to one column. `lines:A-B` gives rows A to B.

```sh
cat 'data/.@/users.csv/dynamic/in:plan/text:pro/hits'
```

```text
row	id	name	email	plan	logins
1	1	Ada	ada@example.com	pro	42
3	3	Alan	alan@example.com	pro	19
```

## Query with SQL

```sh
data/.@/users.csv/bin/duckdb -c 'FROM data WHERE logins > 10'
```

```text
│  id   │  name   │      email       │  plan   │ logins │
│ int64 │ varchar │     varchar      │ varchar │ int64  │
├───────┼─────────┼──────────────────┼─────────┼────────┤
│     1 │ Ada     │ ada@example.com  │ pro     │     42 │
│     3 │ Alan    │ alan@example.com │ pro     │     19 │
```

The views are `data`, `schema` and `outline`.

## Nested values

A struct or a list is one value in the table:

```sh
cat data/.@/events.jsonl/data.tsv
```

```text
row	ts	user	http
1	2026-11-07 09:00:00	1	{'status': 200, 'path': /widgets}
2	2026-11-07 09:05:40	2	{'status': 504, 'path': /widgets/w-17}
3	2026-11-07 10:14:55	1	{'status': 504, 'path': /widgets/w-2}
```

A nested field has no column of its own. Use `bin/duckdb`, for example
`SELECT http.status FROM data`.

## Database files

A `.duckdb` or `.sqlite` file (or a `.db` file with the right header) is read only.
`data/overview.md` lists the catalog, and each table has its own folder:

```sh
cat data/.@/shop.duckdb/data/overview.md
ls data/.@/shop.duckdb/data/main/orders
```

```text
col  data.tsv  profile.json  schema.tsv
```

SQLite files need the DuckDB `sqlite` extension.
