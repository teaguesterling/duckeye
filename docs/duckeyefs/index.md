# duckeyefs (beta)

!!! warning "Beta, Linux only"
    duckeyefs v0.1.0 is a beta. Paths and options can change in a minor version until
    1.0; the change log names each change.

duckeyefs shows duckeye's views of your files as plain files. Each folder gets a hidden
entry, `.@`. In it, each document, source file, log and data file has a folder of views:
an outline, each section, each function, each table, each column. Any tool that reads
files can use them: `ls`, `cat`, shell globs, editors and coding agents.

```sh
cat docs/.@/installation.md/outline.tsv                  # one row per section
cat docs/.@/installation.md/doc/sec/installer-options.md # one section
cat .@/server.go/ast/fn/conn.serve.md                    # one function, with its code
cat .@/users.csv/data/col/email                          # one column
cat .@/*.rs/outline.tsv                                  # every Rust file's outline
```

duckeyefs gives the same tables as the `duckeye` CLI, with the CLI's columns, so a
pipeline works on either.

duckeyefs is a separate program from `duckeye`, in the same repository, with its own
release. `duckeye` does not need it. `duckeye --fs ...` calls it when it is
installed.

## Two modes

| Mode | Command | Use it for |
|---|---|---|
| Linked | `duckeye --fs mount` in the project (or `duckeyefs mount ~/proj`) | Your own projects. `.@` appears in the real folders, and the files stay editable |
| Mount | `duckeyefs ~/proj ~/mnt/proj` | Containers and remote hosts, or a read-only copy for an agent |

Both modes give the same bytes for every view. See [Modes and safety](modes.md).

## Install

duckeyefs needs Linux with FUSE (`/dev/fuse`), and the `fusermount` program for a mount
by a normal user. It also needs libduckdb with the extensions duckeye uses (markdown,
duck_block_utils, sitting_duck, panduck); `duckeye --init` installs them.

Build it from the repository, from the same checkout as your `duckeye` (v0.28.0 or later
for `duckeye --fs mount`). Point the build at libduckdb 2.0.1, for example the
`duckdb-shared-libs-linux-amd64.tar.gz` from the DuckDB v2.0.1 release unpacked in
`~/.local/lib/libduckdb`:

```sh
export DUCKDB_LIB_DIR=~/.local/lib/libduckdb DUCKDB_INCLUDE_DIR=~/.local/lib/libduckdb
export LD_LIBRARY_PATH=~/.local/lib/libduckdb${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}
cd prototypes/duckeyefs
cargo build --release
cp target/release/duckeyefs ~/.local/bin/
./test.sh                     # optional: the test suite
```

Keep `LD_LIBRARY_PATH` set when you run duckeyefs.

Do not run duckeyefs as root. `duckeyefs serve` refuses to.

## Quick start

```sh
cd ~/proj
duckeye --fs mount        # starts the server if needed, and links every folder here
cat .@/README.md          # what is here, with real paths from your files
duckeye --fs unmount      # takes the links out again
```

Each companion folder has a `README.md` that lists its folders, with two or three real
paths from that file. An agent that reads it first needs no other documentation.

## Next

- [Paths](paths.md): the folder names, keys and formats.
- [Queries and verbs](queries.md): `dynamic/` and `bin/`.
- [Modes and safety](modes.md): linked mode, mount mode, options, what walks skip.
