# Troubleshooting

## DuckDB setup for bin verbs

`bin/duckdb` runs your own `duckdb` program. It does not load extensions for `doc` and
`ast` files. In this version, a stock DuckDB gives errors such as these:

```text
Catalog Error: Table Function with name read_ast does not exist!
Invalid Input Error: panduck: ... needs the markdown extension
```

Add these lines to `~/.duckdbrc`, after `duckeye --init`:

```sql
LOAD markdown;
LOAD duck_block_utils;
LOAD sitting_duck;
LOAD panduck;
```

`data` and `log` files do not need this.

## A view is `error.txt` only

Read it: `cat .@/F/error.txt`. Common causes follow.

### A DuckDB extension is missing

The text says that a table function "does not exist", for example
`read_markdown_blocks` or `read_ast`. Run `duckeye --init` for the DuckDB version of your
libduckdb, then start duckeyefs again. Extensions are found under your `HOME`.

### YAML or XLSX gives error.txt

These files use Python 3 with `PyYAML` (YAML) or `openpyxl` (XLSX). The text says
`ModuleNotFoundError: No module named 'openpyxl'`. Install the module for the `python3` on
the server's `PATH`, then start duckeyefs again.

### The file is too large

The text says `the file is N MB, more than --max-file-mb M`. Start duckeyefs with a larger
`--max-file-mb`.

## FUSE is missing

duckeyefs needs `/dev/fuse` and, for a normal user, `fusermount3` or `fusermount`:

```sh
ls -l /dev/fuse
command -v fusermount3 fusermount
```

Install your system's FUSE 3 package. Containers usually need the device and extra
permission; if you cannot get them, use the `duckeye` CLI.

## The mount does not come up

duckeyefs prints `the server stopped (...); run with --foreground to see why`, or `the
mount did not come up in 5 s`. Run it with `--foreground`:

```text
$ duckeyefs --foreground ~/proj /no/such/mnt
duckeyefs: mount at /no/such/mnt: No such file or directory (os error 2)
```

The mount point must exist. `serve` refuses a second server.

### Linked mode with a symlinked `XDG_RUNTIME_DIR`

If `XDG_RUNTIME_DIR` is a symlink, `duckeyefs mount` says `the mount did not come up in
5 s`. The server is in fact mounted, at the resolved path. `duckeyefs status` says `not
running`, and a second `mount` says `the server stopped`.

Unmount the stray server. Then use the resolved path for every `duckeyefs` call:

```sh
fusermount3 -u "$(realpath "$XDG_RUNTIME_DIR")/duckeyefs"
export XDG_RUNTIME_DIR="$(realpath "$XDG_RUNTIME_DIR")"
duckeyefs mount ~/proj
```

## "Transport endpoint is not connected"

The duckeyefs process ended and left a stale mount. Clear it, then start again:

```sh
fusermount3 -u ~/mnt/proj             # a mount
fusermount3 -u "$XDG_RUNTIME_DIR/duckeyefs"   # the linked-mode server
```

## Linked files are missing

- `.@` shows nothing: the server is not running. Run `duckeyefs status`, then
  `duckeyefs serve`.
- A folder has no `.@`: Git ignores it (use `--all`), or a real `.@` is there. Run
  `duckeyefs link` again for new folders.
- A container shows broken links: use mount mode.

## Permissions

The server shows only what your user can read, and only to you. `link` reports
folders it cannot write as `not writable`. duckeyefs refuses to run `serve` as root.

## `bin/duckeye` or `bin/duckdb` says "command not found"

duckeyefs warns at start when `duckeye` or `duckdb` is not on its `PATH`. Put both on your
`PATH`, or set `DUCKEYEFS_CLI` and `DUCKEYEFS_DUCKDB`.
