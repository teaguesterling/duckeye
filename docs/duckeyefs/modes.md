# Modes, options and errors

## Linked mode

```sh
duckeyefs serve [--foreground] [--log FILE] [--cache-mb N] [--max-file-mb N] [--bin | --no-bin] [--hide]
duckeyefs link [--all] [--no-git-exclude] SRC
duckeyefs unlink SRC
duckeyefs mount [link and serve options] [DIR]
duckeyefs unmount [DIR]
duckeyefs status
```

The short way, from the `duckeye` CLI:

```sh
duckeye --fs mount [DIR]     # DIR defaults to .; starts the server if needed, then links
duckeye --fs unmount [DIR]   # removes the links; the server keeps running
```

`duckeye --fs` gives every argument after it to the `duckeyefs` program unchanged, so
`duckeye --fs status` is `duckeyefs status`. If `duckeyefs` is missing, `--fs` says so and
ends with status 127. `install.sh --eyesup` adds the short name `eyesup` (`eyesup [DIR]`,
and `eyesup -d [DIR]` to remove).

`duckeyefs mount [DIR]` does `serve` when no server runs, then `link DIR`. It takes the
options of both. `duckeyefs unmount [DIR]` is `unlink DIR`.

```text
$ duckeye --fs mount
duckeyefs: serving at /run/user/1000/duckeyefs
duckeyefs: linked 5 folders under /home/you/proj (0 already linked, 0 kept, 0 not writable)
```

`serve` starts one server for your user at `$XDG_RUNTIME_DIR/duckeyefs`. `link` puts a
symbolic link in each folder of `SRC`:

```text
~/proj/docs/.@ -> /run/user/1000/duckeyefs/home/you/proj/docs/.@
```

- Your files are not touched. Editors, builds and Git work as before.
- `link` makes a `.@` only where there is none. It never replaces something that is not its
  own link. It reports the file as `kept`:
  `duckeyefs: kept .../docs/.@: it is not a duckeyefs link`
- Run `link` again to link new folders.
- It skips `.git` and folders that Git ignores, such as `target/`. `--all` links those
  too.
- In a Git work tree it adds `.@` to `.git/info/exclude`, once, so `git status` stays
  clean. `--no-git-exclude` skips this.
- `unlink` removes only its own links.
- When the server is not running, the links point at nothing and your files work as
  usual. `duckeyefs status` shows whether it runs and lists the linked folders.
- The links are absolute. A container that sees only the project sees broken links. Use
  mount mode there.

`duckeyefs serve` refuses to run as root, because root would show any user's files.

## Mount mode

```sh
duckeyefs [--bin | --no-bin] [--hide] [--cache-mb N] [--max-file-mb N] [--log FILE] [--foreground] SOURCE MOUNTPOINT
```

This mounts a read-only copy of `SOURCE`. Real files pass through unchanged. Each
folder's `.@` is a relative link into a hidden store, `.__duckeye/`, at the mount root, so
the mount works at any path. Without `--foreground`, duckeyefs prints `mounted at` and
goes to the background. Unmount with `fusermount3 -u MOUNTPOINT`.

A `SOURCE` folder named `serve`, `link`, `unlink`, `mount`, `unmount`, `status` or `set`
is written `./mount`, for example, so duckeyefs reads it as a folder.

## Options

| Option | Does | Default |
|---|---|---|
| `--bin` / `--no-bin` | each companion has `bin/` or not | `--bin` |
| `--hide` | companions list nothing at their top; every view still answers by name | off |
| `--cache-mb N` | memory for built views | 256 |
| `--max-file-mb N` | larger files get `error.txt` only | 64 |
| `--log FILE` | a line per build and per error | none |
| `--foreground` | do not detach | off |
| `--all` | `link`, `mount`: link folders that Git ignores too | off |
| `--no-git-exclude` | `link`, `mount`: do not edit `.git/info/exclude` | off |

`--help` prints the usage.

Environment variables: `DUCKEYEFS_CLI` names the `duckeye` program and `DUCKEYEFS_DUCKDB`
the `duckdb` program that `bin/` uses. When `DUCKEYEFS_LOG` is set, a `--foreground` run
also writes the log lines to stderr.

## Pin a format

```sh
duckeyefs set -f FORMAT FILE|GLOB...
duckeyefs set --clear FILE|GLOB...
duckeyefs set --list
```

A pin makes duckeyefs read a file as a format, whatever its extension. `FORMAT` is `log`,
`log:FORMAT`, `doc:FORMAT`, `data:FORMAT` or `ast:LANGUAGE`, for example `data:csv`.

```sh
duckeyefs set -f data:csv stock.dat
duckeyefs set -f log build.txt
duckeyefs set --list
```

```text
# /home/you/proj/.duckeye-formats
stock.dat data:csv
build.txt log
```

The pins live in `.duckeye-formats` in the current folder. The nearest file up the tree
with a matching line wins. A pattern with no `/` matches a file name at any depth.
`--clear` removes lines; an empty file is deleted. `.@/.duckeye/config` shows the pins that
apply in a folder.

## Read-only and safety

- Every view is read only. A write returns `Read-only file system`. duckeyefs never
  writes to your files. (`link` and `unlink` write only the `.@` links and the one exclude
  line; `set` writes `.duckeye-formats`.)
- The server runs as you. Only you can reach it.
- A view shows nothing that you cannot already read.
- duckeyefs attaches a database file read only, with extension autoloading off.
- `bin/duckeye` and `bin/duckdb` run your own programs, as you.

## Freshness

A view is built the first time you read it and kept in memory. After you edit a file, the
old view can answer for up to about 1 second.

## Errors and exit status

| Case | Result |
|---|---|
| A view, format or key that does not exist | `No such file or directory` |
| Several units match a key | the file is a list of paths to choose from |
| The file could not be read, or is over `--max-file-mb` | `.@/F/error.txt` says why |
| A query term could not be read | the query folder holds `error.txt` |
| A needed DuckDB extension is missing | `error.txt` holds DuckDB's "does not exist" message |
| Unknown option, or a wrong number of folders | usage on stderr, status 2 |
| `SOURCE` does not exist | `No such file or directory`, status 2 |
| `XDG_RUNTIME_DIR` is not set (linked mode) | a message, status 2 |
| `set`: a bad format or pattern | a message, status 64 |
| `set`: `.duckeye-formats` cannot be written | status 1 |

## Limits

- Linux with FUSE only. Read only: there is no write-back.
- Not supported: PDF, HTML, ZIP archives, and search by meaning.
- A slow parse of one large file can delay other reads.
- `dynamic/` gives at most 60 matches for each file.

## What walks skip

`.@` is a symbolic link, and tools that walk a tree do not follow a link they meet on the
way down. So `find`, `grep -r`, `rg` (also with `--hidden`), `fd`, `du`, `tar` and Python's
`os.walk` see one link per folder and never build a view. `ls .@/`, `cd .@`, `cat` and
globs go through it.

Tools that follow links walk every companion: `find -L`, `grep -R`, `rg -L`, `rsync -L`,
and VS Code's search by default. For those, use `--hide`, or exclude `.@`.
