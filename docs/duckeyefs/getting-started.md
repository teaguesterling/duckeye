# Getting started

This tutorial builds duckeyefs, mounts a small project, reads four views and unmounts.
You need Linux with FUSE, a Rust toolchain and the `duckeye` CLI.

## 1. Check FUSE

```sh
ls -l /dev/fuse
command -v fusermount3 fusermount
```

The first command shows the device. The second shows at least one program. If either is
missing, see [Troubleshooting](troubleshooting.md).

## 2. Build

duckeyefs links to libduckdb 2.0.1. Download the
`duckdb-shared-libs-linux-amd64.tar.gz` file from the DuckDB v2.0.1 release, and unpack
it into `~/.local/lib/libduckdb`. Then build from your `duckeye` checkout:

```sh
export DUCKDB_LIB_DIR=~/.local/lib/libduckdb DUCKDB_INCLUDE_DIR=~/.local/lib/libduckdb
export LD_LIBRARY_PATH=~/.local/lib/libduckdb${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}
cd prototypes/duckeyefs
cargo build --release
cp target/release/duckeyefs ~/.local/bin/
```

Keep `LD_LIBRARY_PATH` set when you run duckeyefs. `duckeye --init` installs the DuckDB
extensions that duckeyefs loads (markdown, duck_block_utils, sitting_duck, panduck).

## 3. Make a small project

````sh
mkdir -p ~/proj/docs ~/proj/src ~/proj/data ~/proj/logs ~/mnt/proj
cd ~/proj
cat > docs/guide.md <<'END'
# Widget service

A small service that stores widgets.

## Install

```sh
pip install widget-service
```

## Ports

The service listens on port 8080. Set `WIDGET_PORT` to change it.
END
cat > src/server.py <<'END'
DEFAULT_TIMEOUT = 30


class WidgetStore:
    def add(self, key, value):
        """Add one widget."""
        self.items[key] = value


def serve(store, port=8080):
    """Start the server."""
    return port
END
printf 'id,name,plan\n1,Ada,pro\n2,Grace,free\n' > data/users.csv
printf '2026-11-07T09:05:40 ERROR store: write failed\n2026-11-07T10:11:02 INFO server: request\n' > logs/app.log
````

## 4. Mount

```sh
duckeyefs ~/proj ~/mnt/proj
```

duckeyefs prints `mounted at` and the path, and runs in the background.

## 5. Look

A plain `ls` does not show `.@`. Use `ls -a`, or name it:

```sh
cd ~/mnt/proj
ls -a docs
ls docs/.@/guide.md
cat docs/.@/guide.md/outline.tsv
```

```text
.  ..  .@  guide.md

as  bin  code  doc  doc.md  dynamic  outline.tsv  README.md  sec

file	kind	level	name	start	end	lines	words_incl_subsections	unit
guide.md	heading	1	Widget service	1	13	13	29	doc/sec/widget-service
guide.md	heading	2	Install	5	9	5	7	doc/sec/install
guide.md	heading	2	Ports	11	13	3	13	doc/sec/ports
```

The last column is the path to read:

```sh
cat docs/.@/guide.md/doc/sec/ports
```

```text
    11	## Ports
    12	
    13	The service listens on port 8080. Set `WIDGET_PORT` to change it.
```

Read one function, one column and the errors in a log:

```sh
cat src/.@/server.py/ast/fn/serve
cat data/.@/users.csv/data/col/name
cat logs/.@/app.log/log/level/error
```

```text
    10	def serve(store, port=8080):
    11	    """Start the server."""
    12	    return port

Ada
Grace

file	line	time	level	source	message
app.log	1	2026-11-07T09:05:40	ERROR	store	write failed
```

## 6. Unmount

```sh
cd ~
fusermount3 -u ~/mnt/proj
```

Next: use duckeyefs in your own folder, without a mount. In `~/proj`, run
`duckeye --fs mount`, and `duckeye --fs unmount` when you finish. See
[Modes](modes.md#linked-mode).
