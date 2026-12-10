# duckeyefs: duckeye views as files

!!! note "Beta, not yet released"
    duckeyefs v0.1.0 is a beta. It is built and tested on the `spike/duckeyefs-v010`
    branch. No release is published yet.

duckeyefs shows duckeye's views of your files as plain files. A program that can read
a file can then read a document's sections, a code file's functions, or a CSV file's
columns. No duckeye command is necessary. Agents and shell tools such as `cat`, `ls`
and `head` can use the views directly.

duckeyefs runs on Linux, with FUSE. It is a separate program from `duckeye`.

## Terms

This page uses these terms:

| Term | Meaning |
|------|---------|
| view | A file or folder that duckeyefs makes from one of your files, for example `ast/fn/main` or `data/col/price`. |
| companion folder | The `.@` folder in each of your folders. It holds the views of each file in that folder. |
| mount mode | duckeyefs mounts one source folder at a new place. Each folder in the mount has a `.@` companion folder. |
| linked mode | One server per user. `duckeyefs link` puts a `.@` link in your real folders. The link points into the server. |
| server | The duckeyefs process for linked mode. It is mounted at `$XDG_RUNTIME_DIR/duckeyefs`. |

## Requirements

- Linux with FUSE (`/dev/fuse`), and the `fusermount` program for a mount by a
  normal user.
- libduckdb with the duckeye extensions: markdown, duck_block_utils, sitting_duck
  and panduck. Run `duckeye --init` to install them.
- Do not run duckeyefs as root. `duckeyefs serve` refuses to run as root.

## Linked mode (recommended)

Linked mode keeps your folders where they are. You read the views through a `.@` link
in each folder.

1. Start the server:

    ```sh
    duckeyefs serve
    ```

2. Link a project:

    ```sh
    duckeyefs link ~/src/myproject
    ```

3. Read the views:

    ```sh
    ls ~/src/myproject/.@/
    cat ~/src/myproject/.@/main.rs/README.md
    ```

`duckeyefs link` does these things:

- It puts a `.@` link in each folder of the project.
- It skips `.git` and the folders that Git ignores. Use `--all` to link them too.
- It does not replace a `.@` that is already there.
- It adds `.@` to `.git/info/exclude`, so `git status` does not show the links.
  Use `--no-git-exclude` to stop this.
- It records the project, so `duckeyefs status` can list it.

To remove the links, run `duckeyefs unlink ~/src/myproject`. This command removes only
links into the server. It does not change `.git/info/exclude`.

To see if the server runs, and which projects have links, run `duckeyefs status`.

### With duckeye

The `duckeye` command can start the server and make the links for you.

!!! note
    `duckeye --mount` and `eyesup` are on the `feat/duckeye-mount` branch. They are
    not yet released.

```sh
duckeye --mount [DIR]     # start the server if necessary, then link DIR (default .)
duckeye --unmount [DIR]   # remove the links in DIR
```

If duckeyefs is not on your `PATH`, these options give an error and exit with code 69.

`install.sh --eyesup` also installs the `eyesup` alias:

```sh
eyesup [DIR]      # the same as duckeye --mount DIR
eyesup -d [DIR]   # the same as duckeye --unmount DIR
```

## Mount mode

Mount mode shows one source folder at a second place, with a `.@` companion folder in
each folder:

```sh
duckeyefs ~/src/myproject /tmp/myproject
ls /tmp/myproject/.@/
umount /tmp/myproject
```

The mount is read-only. A write gives the error "Read-only file system".

## What a companion folder holds

Each file that duckeye can read has a folder in `.@`, with the name of the file. The
`README.md` in that folder lists the views of that file. Read it first.

The views depend on the kind of file:

| Kind of file | Views |
|--------------|-------|
| Documents (Markdown, DOCX, EPUB and others) | `doc.md`, `doc/sec/`, `doc/code/`, `doc/table/` |
| Code | `ast/fn/`, `ast/type/`, `ast/var/`, `ast/mod/`, `ast/imports.tsv` |
| Data (CSV, Parquet, JSON, YAML, XLSX and others) | `data.tsv`, `data/col/`, `data/schema.tsv`, `data/summary.tsv` |

All kinds also have these views:

- `outline.tsv` (also `.json` and `.md`): one row for each unit, with the path to read
  in the `unit` column.
- `dynamic/`: queries as paths. For example, `dynamic/text:cache/hits` gives the units
  that contain the word "cache". `dynamic/kind:fn/name:App*/units.tsv` gives the
  functions whose names start with "App".
- `bin/`: small programs for that file. These are `bin/search`, `bin/select`,
  `bin/duckeye` and `bin/duckdb`.

A key in a path does not have to be complete. For example, `ast/fn/new` finds
`AppState.new` if only one key matches. If more than one key matches, you get a list of
the paths.

Most views also have other formats. Add `.md`, `.json` or `.tsv` to the path. The
`README.md` of each file gives the formats.

In linked mode, `.@/.@/` describes the folder itself. In mount mode, only the top folder
has `.@/.@/`.

## Options

| Option | Effect |
|--------|--------|
| `--hide` | Do not list the `.@` views. They still open by path. |
| `--bin` / `--no-bin` | Show or hide the `bin/` programs. The default is `--bin`. |
| `--cache-mb N` | Keep at most N MB of built views in memory. The default is 256. |
| `--max-file-mb N` | Do not make views for a file larger than N MB. The default is 64. That file gets only an `error.txt`. |
| `--log FILE` | Write a log to FILE. |
| `--foreground` | Do not detach. |

## Limits

- duckeyefs runs on Linux only.
- All views are read-only.
- The first read of a large file can take some time. For example, a 700-line Rust file
  took about 150 to 200 ms in our tests. The next reads took less than 1 ms.
- Tools such as `find`, `grep -r`, `du` and `tar` do not follow the `.@` links. They
  do not see the views unless you give them a `.@` path.
- In linked mode, the server refuses paths under its own mount point, `/proc`, `/sys`
  and `/dev`.
