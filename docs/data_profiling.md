# Data Exploration & Profiling

`duckeye` turns DuckDB's engine into a CLI data explorer with three dedicated modes: **Data Tables (`-d`)**, **Native Summaries (`-z`)**, and **Smart Profiling (`-Z`)**.

---

## 1. Data Table Mode (`-d`)

`-d, --data` bypasses prose block rendering and displays data files using DuckDB's box renderer. `-r, --raw` is a deprecated alias for `-d` and prints a warning:

```console
$ duckeye -d data.parquet
$ duckeye -d customers.csv
$ duckeye -d config.yaml
$ duckeye -d pyproject.toml
$ duckeye -d accounts.xlsx
$ duckeye -d archive.zip
$ duckeye -d .git
```

### Filtering with `-w` (SQL WHERE)
`-w` applies full SQL expressions to filter rows:

```console
$ duckeye -w "score > 90.0 AND active = true" metrics.parquet
$ duckeye -w "author_name = 'Teague Sterling'" .git
$ duckeye -w "category IN ('tools', 'hardware')" catalog.csv
```

### Choosing columns (`-c`) and limiting output (`-l`)

`-c` keeps only the named columns, in that order. `-l` caps the row count.
`-l` was `-n` before 0.26. `-n` now numbers code lines, and `-n 5` on a data file exits 64.

```console
$ duckeye -w "category = 'tools' AND price > 1000" -c id,price -l 3 products.parquet
┌────┬─────────┐
│ id │  price  │
├────┼─────────┤
│ 30 │ 1073.99 │
│ 33 │ 1184.99 │
│ 36 │ 1295.99 │
└────┴─────────┘
```

The examples on this page use `products.parquet`, which you can make with DuckDB:

```bash
duckdb -c "COPY (SELECT range+1 AS id, ['electronics','groceries','tools'][range%3+1] AS category, round((range*37%1300)+0.99,2) AS price, DATE '2026-01-01' + (range%365)::INT AS created_date, range%7<>0 AS in_stock FROM range(1000)) TO 'products.parquet'"
```

---

## 2. Fast Native Summary (`-z`)

`-z, --summary` runs DuckDB's built-in `SUMMARIZE` statement to return a quick statistical breakdown:

```console
$ duckeye -z products.parquet
┌──────────────┬───────────────┬─────────────┬────────────┬───────────────┬─────────────────────┬────────────────────┬────────────┬────────────┬────────────┬───────┬─────────────────┐
│ column_name  │  column_type  │     min     │    max     │ approx_unique │         avg         │        std         │    q25     │    q50     │    q75     │ count │ null_percentage │
├──────────────┼───────────────┼─────────────┼────────────┼───────────────┼─────────────────────┼────────────────────┼────────────┼────────────┼────────────┼───────┼─────────────────┤
│ id           │ BIGINT        │ 1           │ 1000       │ 977           │ 500.5               │ 288.8194360957494  │ 250        │ 500        │ 750        │ 1000  │ 0.00            │
│ category     │ VARCHAR       │ electronics │ tools      │ 3             │ NULL                │ NULL               │ NULL       │ NULL       │ NULL       │ 1000  │ 0.00            │
│ price        │ DECIMAL(22,2) │ 0.99        │ 1299.99    │ 975           │ 645.19              │ 375.94493558843766 │ 319.57     │ 640.29     │ 971.12     │ 1000  │ 0.00            │
│ created_date │ DATE          │ 2026-01-01  │ 2026-12-31 │ 375           │ 2026-06-19 04:12:00 │ NULL               │ 2026-03-25 │ 2026-06-16 │ 2026-09-07 │ 1000  │ 0.00            │
│ in_stock     │ BOOLEAN       │ false       │ true       │ 2             │ NULL                │ NULL               │ NULL       │ NULL       │ NULL       │ 1000  │ 0.00            │
└──────────────┴───────────────┴─────────────┴────────────┴───────────────┴─────────────────────┴────────────────────┴────────────┴────────────┴────────────┴───────┴─────────────────┘
```

---

## 3. Smart Data Profiler (`-Z`)

`-Z, --profile` provides enhanced column profiling:

* **Numeric Columns**: Computes `min`, `avg`, `max`, and a histogram sparkline via `textplot` (`tp_sparkline()`), which renders a fixed 20 columns. `textplot` is loaded for `-Z` only; `-d` and `-z` draw no sparklines and do not load it.

!!! note "Autoloading is disabled for local sources"
    `-Z` runs with `autoload_known_extensions=false`. DuckDB otherwise autoloads
    `httpfs`, whose OpenSSL shutdown path segfaults at process exit when `textplot`
    is also loaded ([Query-farm/textplot#4](https://github.com/Query-farm/textplot/issues/4)).
    The query completed and printed correct results either way — only the exit
    status was wrong, which is the worse failure, since a caller checking `$?` sees
    a crash after receiving good output.

    Data mode names every extension it needs, so autoload buys nothing here. It
    stays enabled for `http://`, `https://` and `s3://` sources, where `httpfs` is
    what autoload is fetching and is genuinely wanted.

* **Temporal Columns (`DATE`, `TIMESTAMP`, `TIMESTAMPTZ`, `TIME`)**: Computes `min`, `max`, duration span (e.g. `24 days` or `12:00:00`), and time-series distribution sparklines across epoch bins.
* **Categorical / Low-cardinality**: Computes single-pass exact category distributions and percentages using `histogram()`.
* **List & Array Columns (`LIST`, `*[]`)**: Computes length stats (`min`, `avg`, `max`), length distribution sparklines, and sample arrays.
* **Map Columns (`MAP`)**: Computes key-value entry counts (`min`, `max`), cardinality distribution sparklines, and sample maps.
* **Struct & JSON Columns (`STRUCT`, `JSON`)**: Shows schema structure and sample representations.
* **Binary Columns (`BLOB`)**: Profiles by SIZE rather than by value — `octet_length` min/avg/max and a size-distribution sparkline, plus one escaped sample. A BLOB has no useful categories: a frequency table over escaped byte strings is accurate and unreadable.
* **All Columns**: Calculates exact `non_null` and `null_pct`.

```console
$ COLUMNS=120 duckeye -Z products.parquet
┌──────────────┬───────────────┬──────────┬──────────┬───────────────┬──────────────────────┬──────────────────────────────────────────────────────┐
│    column    │     type      │ non_null │ null_pct │ approx_unique │     distribution     │                       summary                        │
├──────────────┼───────────────┼──────────┼──────────┼───────────────┼──────────────────────┼──────────────────────────────────────────────────────┤
│ id           │ BIGINT        │ 1000     │ 0.0%     │ 1000          │ ▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄ │ min: 1, avg: 500.5, max: 1000                        │
│ category     │ VARCHAR       │ 1000     │ 0.0%     │ 3             │                      │ electro... (33.4%), groceries (33.3%), tools (33.3%) │
│ price        │ DECIMAL(22,2) │ 1000     │ 0.0%     │ 1000          │ ████████▃▃▅▅  ▃▃▂▂▃▃ │ min: 0.99, avg: 645.19, max: 1299.99                 │
│ created_date │ DATE          │ 1000     │ 0.0%     │ 365           │ ██▇▇██▇▇▇▇██▇▇▃▃     │ min: 2026-01-01, max: 2026-12-31 (364 days)          │
│ in_stock     │ BOOLEAN       │ 1000     │ 0.0%     │ 2             │                      │ true (85.7%), false (14.3%)                          │
└──────────────┴───────────────┴──────────┴──────────┴───────────────┴──────────────────────┴──────────────────────────────────────────────────────┘
```

### Profiling Filtered Subsets
Combine `-Z` with `-w` to profile specific partitions:

```console
$ duckeye -Z -w "category = 'tools'" products.parquet
```

---

## 4. Terminal Width Adaptation

All tabular modes (`-d`, `-z`, `-Z`) dynamically adapt to the terminal width via `$COLUMNS` or `tput cols`:

* **Data Mode (`-d`) & Summaries (`-z`)**: When rendering to a terminal or through a pager (`-p`), DuckDB's modern `duckbox` renderer constrains table width to `$COLUMNS` (via `.maxwidth $COLUMNS`), cleanly truncating wide columns with ellipses (`…`) and showing column count summaries rather than wrapping text across rows. When piped to standard Unix tools (e.g. `duckeye -d data.parquet | jq ...`), the box is dropped entirely and rows are emitted as JSONL, one record per line, so downstream tools parse rather than scrape. `-Z` is the exception: its output is textplot histograms, so it keeps the box on every path.
* **Smart Profiler (`-Z`)**: Dynamically allocates character space for category distributions, sparklines, and sample values:

| Terminal Width | Category Limit | Text Budget | Formatting Behavior |
|---|---|---|---|
| **$\le$ 85 cols** | 1 (dominant category) | 12 chars | Compact view fitting standard 80-column windows |
| **86–115 cols** | 2 categories | ~25–35 chars | Balanced 2-item distribution |
| **$>$ 115 cols** | 3 categories | $\ge$ 45 chars | Full 3-item frequency breakdown with descriptive labels |

You can explicitly test or constrain rendering width by setting the `COLUMNS` environment variable:

```console
$ COLUMNS=80 duckeye -d data.parquet
$ COLUMNS=80 duckeye -Z data.parquet
$ COLUMNS=140 duckeye -Z data.parquet
```

