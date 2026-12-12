# How to work with logs

A `.log` file gets the `log` model. Each entry is one row: `file line time level source
message`. Lines with no time of their own, such as a Python traceback, join the entry
above them.

## Read all entries

```sh
cat logs/.@/app.log/log.tsv
```

```text
file	line	time	level	source	message
app.log	1	2026-11-07T09:00:01	INFO	server	listening on 8080
app.log	2	2026-11-07T09:02:14	WARN	store	slow write took 1200 ms
app.log	3	2026-11-07T09:05:40	ERROR	store	write failed for key w-17 | Traceback (most recent call last): | File "server.py", line 18, in add | KeyError: 'w-17'
app.log	7	2026-11-07T10:11:02	INFO	server	request GET /widgets
app.log	8	2026-11-07T10:14:55	ERROR	client	timeout after 30 s
app.log	9	2026-11-07T11:00:00	INFO	server	shutting down
```

`log.json` holds one JSON object per line.

## Count and group

`log.md` gives the counts:

```sh
cat logs/.@/app.log/log.md
```

```text
6 entries

| level | entries |
|---|---|
| error | 2 |
| info | 3 |
| warn | 1 |
```

A count by source follows. `log/level/` and `log/source/` hold one table per value, in
lower case:

```sh
cat logs/.@/app.log/log/level/error
cat logs/.@/app.log/log/source/client
```

To count errors by hour with `awk`, use the parsed columns, not a text match:

```sh
awk -F'\t' '$4=="ERROR" {print substr($3,1,13)}' logs/.@/app.log/log.tsv | sort | uniq -c
```

A traceback line can contain the word `ERROR`, so `grep -c ERROR` on the raw file can
count too much.

## Search

```sh
cat 'logs/.@/app.log/dynamic/level:ERROR/text:timeout/hits'
```

```text
log L8:
app.log	8	2026-11-07T10:14:55	ERROR	client	timeout after 30 s
```

`source:store` works the same way.

## Many logs

`.@/.@/log.tsv` holds the entries of every log under the folder, with the path in the
`file` column.

## A different log format

The default reader expects `TIME LEVEL source: message`. For another format, read the
file as a `duck_hunt` format under `as/`:

```sh
cat logs/.@/app.log/as/log/fmt/pytest_json/log.tsv
```

`ls logs/.@/app.log/as/log/fmt` lists the format names. A format that does not match the
file gives a table with its header only, as this example does for a plain log.

## A log with another name

A file such as `build.txt` has no model. Pin one:

```sh
duckeyefs set -f log build.txt
cat .@/build.txt/log.tsv
duckeyefs set --clear build.txt
```

The pin is a line in `.duckeye-formats` in the current folder. See
[Modes](modes.md#pin-a-format).
