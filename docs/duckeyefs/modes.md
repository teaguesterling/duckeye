# Modes and safety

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
eyesup [DIR]                 # optional short name for duckeye --fs mount
eyesup -d [DIR]              # optional short name for duckeye --fs unmount
```

`duckeye --fs` gives everything after it to the `duckeyefs` program, unchanged, so
`duckeye --fs mount` is `duckeyefs mount` and `duckeye --fs status` is `duckeyefs status`.
You install `duckeyefs` separately. If it is missing, `--fs` says so and exits with
status 127. `install.sh` adds `eyesup` only if you ask. `--mount-standalone` and `--mount-shared`
are planned for a later version.

`duckeyefs mount [DIR]` does `serve` when no server runs, then `link DIR`. It takes the
options of both. `duckeyefs unmount [DIR]` is `unlink DIR`.

`serve` starts one server for your user at `$XDG_RUNTIME_DIR/duckeyefs`
(`/run/user/UID/duckeyefs`). `link` puts a symbolic link in each folder of `SRC`:

```text
~/proj/docs/.@ -> /run/user/1000/duckeyefs/home/you/proj/docs/.@
```

- Your files are not touched. Editors, builds and Git work as before.
- `link` makes a `.@` only where there is none, and never replaces anything that is not
  its own link. Run it again to link new folders.
- It skips `.git` and folders that Git ignores, such as `target/` and `node_modules/`.
  `--all` links those too.
- In a Git work tree it adds `.@` to `.git/info/exclude`, once, so `git status` stays
  clean. `--no-git-exclude` skips this.
- `unlink` removes only its own links.
- When the server is not running, the links point at nothing and your files work as
  usual. `duckeyefs status` says whether it runs.
- The links are absolute, so a container that sees only the project sees broken links.
  Use mount mode there.

## Mount mode

```sh
duckeyefs [--bin | --no-bin] [--hide] [--cache-mb N] [--max-file-mb N] [--log FILE] [--foreground] SOURCE MOUNTPOINT
```

This mounts a read-only copy of `SOURCE`. Real files pass through unchanged. Each
folder's `.@` is a relative link into a hidden store, `.__duckeye/`, at the mount root,
so the mount works at any path, in a bind mount and in a container.

A `SOURCE` folder with the name of a command (`serve`, `link`, `unlink`, `mount`,
`unmount` or `status`) is written `./mount`, for example, so duckeyefs reads it as a folder.

## Options

| Option | Does | Default |
|---|---|---|
| `--bin` / `--no-bin` | each companion has `bin/` or not | `--bin` |
| `--hide` | companions list nothing at their top; every view still answers by name | off |
| `--cache-mb N` | memory for built views | 256 |
| `--max-file-mb N` | larger files get `error.txt` only | 64 |
| `--log FILE` | a line per build and per error | none |
| `--foreground` | do not detach | off |

## What walks skip

`.@` is a symbolic link, and tools that walk a tree do not follow a link they meet on the
way down. So `find`, `grep -r`, `rg` (also with `--hidden`), `fd`, `du`, `tar` and
Python's `os.walk` see one link per folder and never build a view. `ls .@/`, `cd .@`,
`cat` and globs go through it.

Tools that follow links walk every companion: `find -L`, `grep -R`, `rg -L`, `rsync -L`,
and VS Code's search by default. For those, use `--hide`, or exclude `.@`.

## Safety

- Read-only. A write to a view returns `EROFS`; duckeyefs never writes to your files.
  (`link` and `unlink` write only the `.@` links and the one exclude line.)
- The server runs as you and refuses to run as root. Only you can reach it.
- It shows nothing you cannot already read.
- No network.
- `bin/duckeye` and `bin/duckdb` run your own programs, as you.

## Errors

| Case | Result |
|---|---|
| A view, format or key that does not exist | `No such file or directory` |
| Several units match a key | the file is a list of paths to choose from |
| The file could not be read | `.@/F/error.txt` says why |
| A query term could not be read | the query folder holds `error.txt` |
| A needed DuckDB extension is missing | no companion; the log says which |
