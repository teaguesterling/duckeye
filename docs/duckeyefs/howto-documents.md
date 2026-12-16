# How to work with documents

Markdown (`.md`, `.markdown`), reStructuredText, DOCX, ODT and EPUB files get the `doc`
model. The examples use a file `docs/guide.md` with these headings: Widget service,
Install, Configure (with Ports and Limits) and Troubleshoot.

## Read the outline

```sh
cat docs/.@/guide.md/outline.md
```

```text
guide.md
  - heading Widget service L6-34 → doc/sec/widget-service
    - heading Install L10-17 → doc/sec/install
    - heading Configure L19-30 → doc/sec/configure
      - heading Ports L21-23 → doc/sec/ports
      - heading Limits L25-30 → doc/sec/limits
    - heading Troubleshoot L32-34 → doc/sec/troubleshoot
```

`outline.tsv` and `outline.json` hold the same rows as a table.

## Read one section

```sh
cat docs/.@/guide.md/doc/sec/ports        # with source line numbers
cat docs/.@/guide.md/doc/sec/ports.md     # markdown only
cat docs/.@/guide.md/doc/sec/con          # part of a key: here, "configure"
```

`configure` includes its subsections, so the last command prints Ports and Limits too.

## Read a code block or a table

```sh
cat docs/.@/guide.md/doc/code/install.sh
```

```text
pip install widget-service
widget --version
```

```sh
cat docs/.@/guide.md/doc/table/limits
```

```text
name	default	unit
max_body	1	MB
timeout	30	s
```

The same table is `limits.md`, `limits.csv` and `limits.json`.

## Links, images and metadata

`doc/links.tsv`, `doc/images.tsv` and `doc/metadata.tsv` appear only when the file has
rows for them. In our test, a DOCX file made from the guide had `metadata.tsv`; the
markdown file with the same front matter did not.

```sh
cat docs/.@/guide.md/doc/links.tsv
```

```text
text	address	title
API notes	api.md	
```

## Search

```sh
cat 'docs/.@/guide.md/dynamic/text:timeout/hits'
```

```text
doc/sec/limits L27-30:
27	| name | default | unit |
28	|---|---|---|
29	| max_body | 1 | MB |
30	| timeout | 30 | s |

doc/sec/troubleshoot L34:
34	If a request fails with a timeout, raise `timeout` in the limits table.
```

To search every file under a folder, use the folder's companion:
`cat '.@/docs/.@/dynamic/text:timeout/hits'`. Each header then starts with the file name.

## Query a document with SQL

`bin/duckdb` opens DuckDB with the file attached. First do the
[setup for `bin/duckdb`](troubleshooting.md#duckdb-setup-for-bin-verbs).

```sh
docs/.@/guide.md/bin/duckdb -c 'FROM limits'
```

```text
│   name   │ default │  unit   │
│ varchar  │  int64  │ varchar │
├──────────┼─────────┼─────────┤
│ max_body │       1 │ MB      │
│ timeout  │      30 │ s       │
```

`SHOW TABLES` lists `blocks`, `code`, `headings`, `images`, `links`, `metadata`,
`sections`, `tables` and one view for each table in the document.

## DOCX, ODT, EPUB and RST

The paths are the same. Two differences:

- A DOCX, ODT or EPUB file has no source lines, so its blocks are numbered instead. Each
  block that holds text starts with `¶N`, its place in the document from 1, in
  `doc/lines` and in the bare `doc/sec/KEY` views. `outline.tsv` gives `start` and `end`
  as block numbers, and `lines` counts blocks. `duckeye -n` prints the same numbers.
- A DOCX section keeps Word's paragraph styles as `::: {.first-paragraph}` blocks.
