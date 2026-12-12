# duckeyefs v0.1.0 beta: specification (draft)

Status: living draft, 2026-12-10, revised for Teague's decisions of the same day
(section 15). It stays open while v0.1.0 is built ("Let's keep the spec as fluid", Teague,
2026-12-10): what the build and the gates find may change any part of it, and each change
is added to section 15 with its date and reason. The interface (section 14) is fixed only
when the beta is published. Nothing here is released.

duckeyefs gives each folder duckeye's views in two ways (decision D9). In mount mode it
mounts a folder read-only through FUSE, and real files pass through unchanged. In linked
mode one process per user serves the views, and `duckeyefs link` puts a `.@` link into
each folder of a real project, where the files stay editable (section 3.1).
Each folder gets one hidden folder, `.@/`, with one companion folder in it for each
supported file and each subfolder: `.@/F/` for the file `F`, `.@/D/` for the folder `D`
(decision D8). A companion holds duckeye's views of the file or folder as plain
files, in folders named for what they hold: sections, code blocks and tables of a
document; functions and types of a source file; entries of a log by level and source.
A `dynamic/` folder takes a short structured query as a path. A `bin/` folder holds the
verbs: `search`, `select`, `duckeye` and `duckdb`.

duckeyefs is the third front end on the shared Rust core (`duckeye-core`), beside the CLI
and the app. It runs the same SQL as the CLI. It adds no data model of its own: the folder
names come from the models that already exist, sitting_duck's semantic classes for code and
panduck's ATTACH views for documents.

The design comes from the duckeyefs spike (branch `spike/duckeyefs`,
`prototypes/duckeyefs/README.md`, rounds 1 to 10). The layout page that compares the
spike's layout with this one: https://claude.ai/artifact/Kqp6rGGhUyCc82QunUzGvn (private to
Teague).

## 1. Why ship it, and for whom

The spike measured three ways for an agent to answer questions about files: plain tools
(grep, sed, awk), the duckeye CLI, and the mount. What it found:

| Measure | What the spike found |
|---|---|
| Tokens | Not a reason to ship yet. Content tokens were within about 10% across approaches in every round after prompt tuning. Billed tokens were within 0.3%, because each agent's fixed context (about 152k) is far larger than the work. Plain tools used about 5% fewer on questions with a word to grep for (round 10). Teague's view (2026-12-10): composition should lower tokens over time; v0.1.0 does not claim it. |
| Correctness | The tables are the reason. Plain tools got 2 of 4 many-file questions wrong in round 8 (brace matching broken by Rust raw strings; `grep -c ' ERROR '` counting stack lines). The mount and the CLI tables got 4 of 4. |
| Calls and time | The mount used the fewest calls and least time in rounds 6 to 10. Round 10: 22 calls, 82 s, against 29 calls, 133 s for the CLI and 28 calls, 90 s for plain tools, all near 16/16 right. |
| Places a person can use | For DOCX and EPUB, plain agents cited line numbers inside unzipped XML. Mount agents cited the section and its lines (round 10). |
| Against the CLI | With `-T --tsv`, `-f log --tsv` and `-s --blocks`, the CLI equals the mount on answers. The mount's remaining edge is fewer calls and no DuckDB start-up per call (1 to 2 s each). |

So v0.1.0 is for two users, and makes no claim for a third:

1. **Agents with a shell**, which read views with `cat` and run the `bin/` verbs. This is
   the user the spike measured, and the user gate G2 tests.
2. **People and tools that do not know duckeye**: editors, `grep`, `less`, file pickers.
3. **Agents with no shell** (Read and Glob only) can read every view, and can search and
   select through `dynamic/` (section 7), which is listed under `--bin` and `--no-bin`. This
   is not tested for v0.1.0 (decision D3), so the beta makes no claim for these agents.

v0.1.0 does not claim to save tokens. It claims correct tables, guessable paths and fast
reads.

## 2. Goals and non-goals

Goals:

- A read-only mount that is safe to point any tool at. Each folder's `.@` is a symbolic
  link, so `find`, `grep -r`, `rg`, `fd`, `du` and `tar` do not walk companions (section 3).
- Companions in the real project folder, from one process per user, with the files still
  editable (linked mode, section 3.1).
- One path grammar for every model, in which a path names what it holds, and folder names
  that come from the model's own types (section 4.2).
- A `README.md` in each companion and each model folder that tells an agent what is there,
  with real paths from that file.
- Tables with the same columns as the CLI's, so a pipeline works on either front end.
- Every view in every format the model supports, chosen by the file extension.
- One listed `dynamic/` folder with a small path-safe query grammar, and `bin/` verbs over it
  for shells (decisions D2 and D5).
- Many-file questions in one call: a glob over `.@/` (`.@/*.rs/outline.tsv`) or a folder
  table (`.@/D/outline.tsv`).
- Clear errors: a failed parse says why, in a file.

Non-goals for v0.1.0 (see section 13 for the full deferred list):

- Writing through the mount.
- Saving tokens against plain tools.
- macOS and Windows.
- A configuration file.

## 3. Mount behaviour

```sh
duckeyefs [OPTIONS] SOURCE MOUNTPOINT
```

| Option | Meaning | Default |
|---|---|---|
| `--bin` / `--no-bin` | With `--bin`, each companion has a `bin/` folder of verbs (section 7.3). With `--no-bin`, there is no `bin/`. `dynamic/` is the same under both. | `--bin` |
| `--hide` | Companion folders list nothing at their top; every view still answers a read by name. For mounts that a link-following tool walks (`find -L`, `grep -R`, `rsync -L`) | off |
| `--cache-mb N` | Upper limit for built views in memory; least recently used views go first | 256 |
| `--max-file-mb N` | Larger files get a companion with `error.txt` only | 64 |
| `--log FILE` | Write a line per build and per error | none |
| `--foreground` | Do not detach | off |

Rules:

- The mount is read-only. Every write, create, rename, unlink, chmod and setxattr returns
  `EROFS`.
- Real files and folders pass through with their own bytes, sizes, modes and times.
- Each folder `P` of the source has an entry `P/.@`. It is listed, and it is a **symbolic
  link** to `P`'s folder in the companion store, `MOUNT/.__duckeye/KEY/` (below). Tools that walk
  a tree do not follow a symbolic link they meet on the way down, so `find`, `grep -r`,
  `rg` (also with `--hidden`), `fd`, `du`, `tar` and Python's `os.walk` see one link per
  folder and never enter it. `ls .@/`, `cd .@`, `cat .@/F/outline.tsv` and shell globs go
  through it. (Tested 2026-12-10 on a FUSE mount served by fuser 0.15.1, the spike's
  version and mount code, with GNU find, grep, tar and du, ripgrep, Python and bash.)
  Only `find -L`, `grep -R`, `rg -L` and other link-following modes walk companions;
  editors that follow links in their search (VS Code does by default) do too.
- The companion store `MOUNT/.__duckeye/` answers a lookup by name and is not listed, so no walk
  reaches it except through a link. `KEY` is `P` relative to the mount root, with `/`
  written `%2F` and `%` written `%25`, after a leading `%2F`: the root is `.__duckeye/%2F`, `docs`
  is `.__duckeye/%2Fdocs`. Each link is relative, so the mount works at any mount point:
  `docs/.@ -> ../.__duckeye/%2Fdocs`. Nobody types a store path; it shows only in `ls -l` and
  `realpath`. The links stay relative and the store stays inside the mount, so a bind
  mount, a container that mounts only the project, or an export to another host still
  resolves them. An absolute target such as `/run/duckeyefs/...` was tested and does not
  resolve in a container that mounts only the project (D8).
- `P/.@/` lists one folder for each file in `P` whose type duckeye supports (section 5)
  and one for each subfolder of `P`, by the child's own name: `P/.@/server.go/`,
  `P/.@/docs/`. It lists nothing else. Names starting with `.` are left out.
- A companion folder lists its views like any folder: `ls .@/server.go/` shows
  `README.md`, the tables, the model folder, `dynamic/` and `bin/`. Listing a companion's
  top needs no parse; listing a kind folder needs the file's outline (one parse); a view is
  rendered only when it is read.
- A tool that does follow links (`find -L`, `grep -R`, `rsync -L`) walks every
  companion: it parses every supported file, renders every bare view, and finds a match
  again in each view that holds it. For mounts that such a tool will walk, `--hide` makes
  each companion list nothing at its top, so it builds nothing. A shell glob works either
  way: bash checks a fixed last part such as `outline.tsv` by name, which was tested with
  folders that could not be listed.
- A folder's own views (its folder tables, `dynamic/`, `bin/`) are in its parent's `.@/`:
  `.@/docs/outline.tsv`. The mount root has no parent, so its own companion is
  `.@/.@/`. So no file name can collide with a view name: a file named `README.md` has the
  companion `.@/README.md/`, and the folder's `README.md` is in the parent.
- A real file or folder named `.@` in the source hides the companions of that folder. The
  real entry wins, and the mount log says so. A real `.__duckeye` at the source root turns
  companions off for the whole mount, with a line in the log.
- A companion's views are built on the first read inside it, and built again when the
  source's size or mtime changes. Attributes are cached for 1 s, so a changed file shows
  its new views within 1 s.
- Builds run off the FUSE request thread. A slow parse blocks only the reads that wait
  for that file. (The spike was single-threaded; this is a required change.)
- Views have mode 0444, folders 0555, `bin/` scripts 0555.
- The `bin/` verbs need a mount that allows exec (no `noexec`) and a shell. `bin/duckeye`
  and `bin/duckdb` are listed only if `duckeye` and `duckdb` are on the `PATH` at mount
  start; the mount log says which are missing.

### 3.1 Linked mode (decision D9)

```sh
duckeyefs serve [--foreground] [--log FILE] [--cache-mb N] [--max-file-mb N] [--bin | --no-bin] [--hide]
duckeyefs link [--all] [--no-git-exclude] SRC
duckeyefs unlink SRC
duckeyefs status
```

`serve` starts one companion server per user. It mounts `$XDG_RUNTIME_DIR/duckeyefs`
(`/run/user/UID/duckeyefs`); it is an error if `XDG_RUNTIME_DIR` is not set. The server
holds no copy of any real file. It answers only companion paths, by absolute path:

```
/run/user/1000/duckeyefs/home/teague/proj/docs/.@/installation.md/outline.tsv
```

`link SRC` walks `SRC` and writes, in each folder `P`, a real symbolic link
`P/.@ -> $XDG_RUNTIME_DIR/duckeyefs/ABS/P/.@`. After that, `SRC/docs/.@/installation.md/doc/sec/...`
works in the real folder, and every path in sections 4 to 8 is the same as in mount mode.

Rules:

- The real files are not touched and stay writable. Editors, builds and Git work as
  before. Only the companion views go through FUSE; real reads and writes do not.
- In the server's tree, each folder name answers a lookup but is not listed. A folder lists
  only `.@`, and the root lists only `README.md`. So no walk of
  `$XDG_RUNTIME_DIR/duckeyefs` goes through the file system. `.@` lists and answers as in
  section 3, with the same `.@/.@/` rule for `SRC`'s own views.
- `link` makes a `.@` only where the folder has no entry named `.@`. It never replaces a
  file, a folder or a link that is not its own. Run again, it adds links for new folders
  and changes nothing else. It does not follow links, skips `.git`, and skips folders that
  Git ignores (`target/`, `node_modules/`); `--all` links those too. It reports folders
  that it cannot write and goes on.
- When `SRC` is in a Git work tree, `link` adds the line `.@` to that repository's
  `.git/info/exclude` if it is not there, and prints that it did. That file is local and is
  never committed. `--no-git-exclude` skips this.
- `unlink SRC` removes only links named `.@` whose target is under
  `$XDG_RUNTIME_DIR/duckeyefs`. It leaves the exclude line.
- New folders get a link when `link` runs again. There is no watcher in v0.1.0.
- When the server is not running, each link points at nothing: `cat .@/F/outline.tsv`
  gives `No such file or directory` and real files work as usual. `status` says whether
  the server runs and lists linked folders it knows of.
- The links are absolute. A container or remote host that sees only the project sees
  broken links; use mount mode there.
- `find`, `grep -r`, `rg`, `du` and `tar` skip each `.@` as in section 3 (tested
  2026-12-10 on a real folder with a link to a FUSE server: `grep -r` skipped it, `cat`
  through it worked, and the file stayed editable).
- Security: `serve` runs as the user and refuses to run as root. It mounts without
  `allow_other`, so only that user reaches it. It opens each source file with the user's
  own rights, so it shows nothing the user cannot already read. It refuses lookups under
  its own mount point, `/proc`, `/sys` and `/dev`. `bin/` and `dynamic/` behave as in
  section 11.

#### From the duckeye CLI (decision D10)

duckeyefs is a separate program in the duckeye repo ("Separate, same repo", Teague,
21:50). It has its own binary and its own tag, and `install.sh` installs it only when
asked. `duckeye` itself does not depend on FUSE or on the server, so its macOS and Windows
builds do not change: `--fs` only calls the `duckeyefs` binary.

Teague, 2026-12-11, 04:27: "Maybe `duckeye --fs mount|unmount` instead of `--mount` to
keep the namespaces clean?", then "Rename before v0.28.0". `--mount` and `--unmount` were
never in a duckeye release (v0.27.0 does not have them), so the rename breaks no one.

```sh
duckeye --fs mount [DIR]     # DIR defaults to .
duckeye --fs unmount [DIR]
duckeye --fs ARGS...         # any duckeyefs command: status, link, serve, set (4.7)
eyesup [DIR]                 # optional alias for duckeye --fs mount
eyesup -d [DIR]              # optional alias for duckeye --fs unmount
```

- `duckeye --fs ARGS...` runs `duckeyefs ARGS...`, with every argument after `--fs`
  unchanged, and exits with its status.
- `duckeyefs mount DIR` starts `duckeyefs serve` if it is not running, then runs
  `duckeyefs link DIR`. It takes the options of both. Run again, it links new folders
  and changes nothing else.
- `duckeyefs unmount DIR` runs `duckeyefs unlink DIR`. It does not stop the server, which
  other linked folders may use.
- Both print what they did: the server state and the number of links added or removed.
- `--fs` needs `duckeyefs` on the `PATH`. If it is missing, it says so and exits 127.
- `eyesup` is a short name that `install.sh` adds only when asked, like the `de`, `dep`
  and `der` names. `eyesup -d` takes the links out.
- Because `mount` and `unmount` are now duckeyefs commands, mount mode reads a source
  folder with one of the command names (`serve`, `link`, `unlink`, `mount`, `unmount`,
  `status`) as that command. Write it `./mount`.
- `mount` means linked mode with the shared per-user server. The names `mount --shared`
  (the same, said explicitly) and `mount --standalone` (a separate duckeyefs process for
  this folder only) are reserved for a later version (section 13).

## 4. Path grammar

```text
companion  = [ DIR "/" ] ".@/" NAME "/"         ; NAME: a file or subfolder of DIR
           | ".@/.@/"                            ; the mount root itself
view       = companion ( readme | table | whole | unit | mtable | query | verb | error )

readme     = [ model "/" ] "README.md"
table      = "outline." tfmt                     ; outline.tsv
whole      = model "." fmt                       ; doc.md, log.tsv, data.csv
unit       = model "/" [ kind "/" ] key [ "." fmt ]
                                                 ; doc/sec/installer-options.md
                                                 ; ast/fn/conn.serve.go
                                                 ; ast/conn.serve   (short form, 4.4)
                                                 ; data/col/email
mtable     = model "/" mname "." tfmt            ; doc/links.tsv
           | "log/" ( "level" | "source" ) "/" value [ "." tfmt ]
                                                 ; log/level/error.tsv
           | "data/" ( "schema" | "summary" ) "." tfmt
                                                 ; data/schema.tsv
query      = "dynamic/" term *( "/" term ) "/" result
                                                 ; dynamic/text:max header/hits
                                                 ; grammar in section 7.1
verb       = "bin/" ( "search" | "select" | "duckeye" | "duckdb" )
                                                 ; only with --bin
error      = "error.txt"                         ; only when the build failed

model      = "doc" | "ast" | "log" | "data"      ; v0.1.0; "transcript" reserved
kind       = see section 4.2
tfmt       = "tsv" | "json" | "md"
result     = "hits" [ ".md" | ".json" ] | "units.tsv" | "error.txt"
fmt        = see section 5
key        = name *( "." name )                  ; outer to inner
words      = word *( ( " " | "+" ) word )
```

### 4.1 Keys

A unit is one thing a model names: a section, a code block or a table of a document, or a
definition in code. Its key is the chain of names from the outermost unit that contains it
to itself, joined with `.`.

- A section's name is its `{#id}` if it has one, else its title in lower case with runs of
  non-letters and non-digits as one `-`. "Installer options" is `installer-options`.
- A code block's key is the key of the section it is in. A second block in the same
  section is `~2`, and so on: `installer-options`, `installer-options~2`.
- A table's key is its panduck view name (`TABLE_NAMES 'slugs'`): the slug of its caption
  or nearest heading, with `_` for `-`, else `table_N`. So `doc/table/prices` and
  `FROM prices` in `bin/duckdb` name the same table.
- A definition's name is its identifier. A method's chain starts with its type: Python
  `ArgumentParser.exit`, Rust `AppState.new`, Go `conn.serve` (the receiver type).
- A column's key is its name as DuckDB reports it (`DESCRIBE`), and a sheet's key is its
  name in the workbook. They do not nest, so a `.` in such a name is part of the name;
  `/` is written `%2F` and `%` is `%25`, as in `dynamic/` (7.1). So `data/col/email` and
  `SELECT email FROM data` in `bin/duckdb` name the same column.
- Two units with the same chain and kind get `~2`, `~3` in source order.
- Section numbers never appear in a key. ("Use their actual IDs or text", Teague,
  2026-12-10.)

### 4.2 Kind folders (decision D1)

Each model has folders named for the kinds of unit it holds. The names come from the
model's own types, so a path and a query say the same thing:

| Model | Kind folder | Holds | Source of the name |
|---|---|---|---|
| `doc` | `sec/` | sections | panduck ATTACH view `sections` |
| `doc` | `code/` | fenced code blocks | panduck view `code` |
| `doc` | `table/` | tables | panduck view `tables` and one view per table |
| `ast` | `fn/` | functions and methods | sitting_duck class `.fn` (`DEFINITION_FUNCTION`) |
| `ast` | `type/` | classes, structs, enums, traits, interfaces, type aliases | sitting_duck `DEFINITION_CLASS` (`.class`) and type definitions (`is_type_definition`); see the known conflict in section 15 |
| `ast` | `var/` | top-level variables and constants, and fields of types | sitting_duck `.var` (`DEFINITION_VARIABLE`) |
| `ast` | `mod/` | modules and namespaces declared in the file | sitting_duck `.mod` (`DEFINITION_MODULE`) |
| `data` | `col/` | columns: one file per column, its values in row order | DuckDB `DESCRIBE` (`column_name`); `duckeye_core::data::columns_sql` |
| `data` | `sheet/` | the sheets of an `.xlsx` workbook, each a table | the workbook's sheet names (`duckeye_core::source::xlsx_sheets`), read with `read_xlsx(..., sheet := NAME)` |

A kind folder that would be empty for a file is not listed. A Python file with no
module-level constants has no `ast/var/`.

Each model folder also has fixed tables, which are not kind folders:

| Path | Rows | Source |
|---|---|---|
| `doc/links.tsv` | `text address title line` | panduck view `links` |
| `doc/images.tsv` | `alt address title line` | panduck view `images` |
| `doc/metadata.tsv` | `key value` | panduck view `metadata` |
| `ast/imports.tsv` | `line text` | sitting_duck `.import` (`EXTERNAL_IMPORT`) |
| `log/level/LEVEL` | the `log.tsv` rows with that level, one file per level found | duck_hunt `level` |
| `log/source/SOURCE` | the `log.tsv` rows with that source, one file per source found | duck_hunt `source` |
| `data/schema.tsv` | `column type null` | DuckDB `DESCRIBE` |
| `data/summary.tsv` | DuckDB's `SUMMARIZE` columns (`column_name column_type min max approx_unique avg std q25 q50 q75 count null_percentage`) | `duckeye -z` |

`log/level/` and `log/source/` list a file for each value in the log, in lower case:
`log/level/error`, `log/level/warn`. The bare name is TSV.

In an `.xlsx` file, `data/` is the first sheet: `data.tsv`, `data/col/` and the two fixed
tables describe it, and `data/sheet/NAME` is each sheet whole. A workbook with one sheet
has no `sheet/` folder. Columns of the other sheets are not in v0.1.0 (section 13).

### 4.3 `README.md`: context for each model

`.@/F/README.md` and `.@/F/MODEL/README.md` are generated for the file. They are short (about
40 lines) and hold only facts about this file:

- What the file is (type, model, size, lines, when it was parsed).
- Each folder, with its count of units and two or three real paths from this file:
  `ast/fn/conn.serve`, `ast/type/Server`. For data, the row and column counts and
  the first five columns with their types.
- How to get other formats: the extensions that this model takes (section 5).
- How to query: two or three real `dynamic/` paths for this file, and with `--bin` the
  `bin/` verbs with one real example each.

`.@/D/README.md` lists the models found under `D`, with file counts, and the folder
tables and verbs.

A `README.md` is the one place the mount explains itself. An agent that reads it first
needs no other documentation.

### 4.4 Resolving a key

Inside a kind folder, a key is looked up among that kind only. The short form
`MODEL/KEY` (no kind folder) looks across every kind of the model. It is not listed;
it answers a read by name. Both forms give the same bytes for the same unit. ("It may be
worth having both", Teague, 2026-12-10.)

A key need not be the whole chain. duckeyefs resolves it in this order:

1. **Exact.** A unit whose full chain equals the key.
2. **Suffix.** Units whose chain ends with `.` + the key (`serve` finds `conn.serve`).
3. **Part.** Units whose chain holds the key, case ignored (`rc` finds `rc-t-the-reference-counted-smart-pointer`).

The first step with matches decides. One match: the view. Several matches: the view's
content is a list, one path a line, each with its kind folder, under the line `# N units
match KEY; read one of these:`. No match: `ENOENT`.

Real names win over keys: a lookup of `ast/README.md` or `ast/fn` returns the file or
folder, never a unit named `README` or `fn`. Such a unit is still found in its kind
folder.

The outline's `unit` column prints the kind-folder form, with the shortest key that
resolves by step 1 or 2: `ast/fn/conn.serve`, `doc/sec/installer-options`.

### 4.5 Format suffix

A unit path may end in `.fmt`. A name can also end in a format word (`Response.json` in
Python). The rule: if the whole last segment resolves as a key by step 1, it is the key
and the bare view is returned. Otherwise a trailing known format is taken off, and the
rest is resolved as the key. So `ast/fn/Response.json` is the method, and
`ast/fn/Response.json.json` is that method as JSON.

A kind folder lists each unit once, by its bare key. The formats are not listed; a read
of `KEY.fmt` builds them. (Listing every format would multiply each folder by about six.)

### 4.6 `as/`: read a file as another model (beta.2, D11)

Teague, 2026-12-11: "Every file gets an "as/" path that takes
".@/<file>/as/<model>/{...,fmt/<format>/...}" Which would also support un or improperly
typed or sniffed files too". Today the model comes only from the file extension
(section 5), so a pytest report in `report.json` gets `data`, and a log with no `.log`
extension gets no `log` views.

```text
as         = "as/" model "/" ( mview | "fmt/" sub "/" mview )
mview      = the views of that model under a companion: README.md, MODEL.FMT, its
             kind folders, mtable, error.txt (sections 4 to 6), with "model/" left out
sub        = the CLI's -f sub-format: a duck_hunt format for log, a language for ast,
             a document format for doc, a DuckDB reader for data
```

| Path | CLI it maps to |
|---|---|
| `.@/report.json/as/log/log.tsv` | `duckeye -f log --tsv report.json` |
| `.@/report.json/as/log/fmt/pytest_json/log.tsv` | `duckeye -f log:pytest_json --tsv report.json` |
| `.@/report.json/as/log/fmt/pytest_json/level/error.tsv` | the same table, rows with level `error` |
| `.@/notes.txt/as/doc/fmt/markdown/sec/setup.md` | `duckeye -f doc:markdown -S setup -t md notes.txt` |
| `.@/build/as/ast/fmt/py/fn/main` | `duckeye -f ast:py ... build` |
| `.@/events.txt/as/data/fmt/jsonl/data.tsv` | `duckeye -f data:jsonl -d -t tsv events.txt` |

Rules:

- The CLI already has every mapping: `-f FAMILY:SUB` with the families `ast`, `log`,
  `transcript`, `doc` and `data`. `as/` adds no reader and needs no CLI change.
- `as/MODEL/` without `fmt/` uses the model's own detection: duck_hunt `auto` for `log`,
  the sniffer for `doc` and `data`, sitting_duck's language guess for `ast`.
- Every regular file gets a companion, also a file with no known type. Such a companion
  lists `README.md` and `as/` only. (Today it does not exist: section 5.)
- `as/` lists the four models. `as/MODEL/` lists its views and `fmt/`. `fmt/` lists the
  formats the reader names (`duck_hunt_formats()` for `log`); a format it does not name
  is `ENOENT`, as the CLI's exit 64.
- Nothing under `as/` builds until it is read, as in all of `.@`.
- When the forced reader finds no entries or fails, the folder holds `error.txt` with the
  reader's message (section 8), and the tables are empty with a header.
- `as/` is never the default view: `.@/F/` keeps the model from section 5.

Settled for beta.2 (Teague, 2026-12-12: "Add both"; the two details below are my picks,
which he can change in a word):

- `log/level/L` gets an `.md` beside its `.tsv` (the same rows as a Markdown table, as the
  other table views have), so his example `as/log/fmt/pytest_json/level/error.md` works.
- The level folder filters the `log.tsv` table itself. It does not use `-w`: the CLI's
  `-w` takes an SQL expression, and `-f log --tsv` refuses it.

### 4.7 `set-format`: pin a format to files (beta.2, D12)

Teague, 2026-12-11: "Maybe there's a way to also add a bin file that sets the format for
a files or files? .@/bin/set-format <format> file file glob..". `as/` (4.6) picks a model
for one read. A pin changes what `.@/F/` itself shows, for every read, until it is cleared.

```sh
duckeyefs set -f log:pytest_json report.json 'reports/*.json'
duckeyefs set --clear report.json
duckeyefs set --list
.@/.duckeye/bin/set-format log:pytest_json report.json     # the same, inside the mount
```

Where the verb lives. `.@/bin/` is the companion of a file or folder named `bin`, which
many projects have, so the verb cannot be there (3: companions are named by file).
Teague, 2026-12-11, against `.@/.@/`: "I don't like .@/.@ maybe its
.@/.duckeye/{bin,config} or maybe `duckeye fs set -f <format> file file glob`".

- `.@/.duckeye/` is a reserved name in every `.@/`. It cannot collide: a file whose name
  starts with `.` gets no companion (3), so `.@/.duckeye/` is never the companion of a
  real `.duckeye`. It is not listed. `bin/` holds `set-format`; `config` is a read-only
  view of the pins in effect for this folder (the `--list` output).
- The command itself is `duckeyefs set`, since duckeyefs is a separate program (D10). The
  script in `.@/.duckeye/bin/` only calls it, and it works with no mount.
- From the CLI: `duckeye --fs ARGS...` runs `duckeyefs ARGS...` (Teague, 2026-12-11:
  "Maybe `duckeye --fs` passes to `duckeyefs` thus `duckeye --fs set -f log '*.json'` is
  `duckeyefs set -f log '*.json'`"). Everything after `--fs` goes to duckeyefs unchanged,
  so its `-f` is never read as duckeye's own `-f`. Without duckeyefs on the `PATH`, it
  exits 127, as section 3.1 says. A flag does not change what
  `duckeye fs` means today (a file named `fs`).

Where the pin is stored, compared:

| Store | Survives a restart | Survives git, `cp`, an editor's save | duckeye CLI can read it | Cost |
|---|---|---|---|---|
| A. `.duckeye-formats` file in the folder (recommended) | Yes | Yes. Git shows it; commit it to share, or ignore it | Yes, the same file | Writes one small file into the project |
| B. `.gitattributes`: `*.json duckeye-format=log:pytest_json` | Yes | Yes, in a Git repo only | Only through `git check-attr` | Edits a file people curate; nothing outside Git |
| C. An xattr, `user.duckeye.format` | Yes | No: lost by `git`, `tar` without `--xattrs`, and editors that save by rename | Yes, per file | No glob for future files; some file systems have no xattrs |
| D. State in the server (`.__duckeye/`), saved under `$XDG_STATE_HOME` | Only if saved | Tied to paths: a moved file loses its pin | Only if the CLI reads the server's file | Invisible to the user and to Git |

The `.duckeye-formats` file (option A):

- One rule a line, as in `.gitattributes`: a pattern, white space, a `-f` value.
  `report.json log:pytest_json`, `reports/*.json log:pytest_json`, `*.txt doc:markdown`.
- A pattern is relative to the folder of the file. The nearest file up the tree wins;
  in one file, the last matching line wins.
- `set-format FMT a b c` writes one line a file; the shell has already expanded an
  unquoted glob. A quoted glob is written as a pattern, so it also pins files added later.
- `--clear FILE...` takes out the lines that name those files or patterns. A file emptied
  this way is deleted. `--list` prints the rules that apply in this folder.
- The value is checked as the CLI checks `-f` (exit 64 for a family or a log format that
  does not exist), before anything is written.
- The server reads the file on a companion lookup, cached by mtime, so a change shows within
  the 1 s attribute cache (section 3). There is no watcher.
- In mount mode over a read-only source, `set-format` fails and says the source is
  read-only.

Order: `as/MODEL/` (4.6) and the CLI's `-f` win over a pin; a pin wins over the file
extension and the sniffer (section 5). A pinned file whose reader fails gets `error.txt`
(section 8), as any other file.

The duckeye CLI reads the same file, so `bin/duckeye` and the views agree (D10). That is a
CLI change. It does not need to be in v0.28.0: nothing reads the file until
duckeyefs does.

Settled for beta.2 (Teague, 2026-12-12: "Add both"; the store and the two details below
are the recommendations above, which he can change in a word):

- The pin is stored in a `.duckeye-formats` file (option A). The verb is `duckeyefs set`,
  also `duckeye --fs set` and `.@/.duckeye/bin/set-format`.
- `set-format` is the first verb that writes. It runs as the caller, so an agent with a
  shell could already write the file; the help text and section 11 say that it writes
  into the project.
- `link` does not add `.duckeye-formats` to `.git/info/exclude`, because a pin is often
  worth sharing.
- The duckeye CLI reading `.duckeye-formats` is part of beta.2, so `bin/duckeye` and the
  views stay the same (D10 parity, gate G3).

### 4.8 Kind folders linked at the companion's top (proposed for beta.2, D13)

Teague, 2026-12-11: "Should we symlink in the files/folders from a file's default domain
to the .@ root? (E.g. .@/foo.html/sec/ -> .@/foo.html/doc/sec/)". Decided yes the same
day, as below.

```text
.@/guide.md/sec  -> doc/sec          a relative symlink, listed
.@/guide.md/code -> doc/code
.@/server.go/fn  -> ast/fn
.@/app.log/level -> log/level
```

- **What is linked.** Each kind folder of the file's default model (4.2), and nothing
  else. The model's fixed tables (`links.tsv`, `schema.tsv`, ...) stay under the model
  folder. A kind folder that would be empty gets no link, as it gets no listing.
- **Symlinks, not copies.** `ls -l` shows where each one points. `find` and `grep -r` do
  not follow symlinks, so a search inside `.@/F/` finds each unit once. `grep -R` and
  `find -L` follow them and see each unit twice; that is the caller's choice.
- **One canonical path.** `outline.tsv`, `README.md`, `bin/search` hits and every error
  message give the full `MODEL/KIND/KEY` path. The link is a shorter way in, not a second
  name to cite.
- **Only the default model.** A model read through `as/` (4.6) gets no links at the top.
  A pin from `set-format` (4.7) changes the default model, so it changes the links too.

The rule for names:

1. These names at a companion's top are reserved and always win: `README.md`,
   `outline.tsv`, `outline.json`, `outline.md`, `error.txt`, `dynamic`, `bin`, `as`
   (if D11 goes in), `.duckeye` (if D12 goes in), each model name (`doc`, `ast`, `log`,
   `data`), and each whole-file view (`doc.md`, `log.tsv`, `data.csv`, ...).
2. A kind folder whose name is reserved gets no link. It is still read through its model
   folder.
3. No kind folder takes a reserved name. Today none does: `sec code table`, `fn type var
   mod`, `level source`, `col sheet`. A test (T3) checks every model's kinds against the
   reserved list, so a new kind or a new top-level name that clashes fails CI.

Cost: a markdown file's top lists 3 more entries, a code file's up to 4. The FUSE server
already serves symlinks (linked mode). Evidence: rounds 10 and 11 kept results, not the
paths agents typed, so there is no count of agents tripping on the model folder. Their
one-call answers came mostly from `bin/search` and `outline.tsv`. The gain is a shorter
path; the cost is a few entries in each listing.

### 4.9 Line numbers in every view (proposed for beta.2, D14)

Teague, 2026-12-11: "We should support some way to get line numbers in things." Decided yes
the same day. Today code views (`ast/KIND/KEY`, `doc/code/KEY`) and markdown sections
(`doc/sec/KEY`) carry line numbers. These do not, and beta.2 adds them:

| Where | Today | Beta.2 |
|---|---|---|
| CLI `-n` on a document | refused ("code views only") | numbers a markdown or text file by its file lines, like `cat -n`, in the plain view and with `-S` / `-Q` |
| `doc` whole document in the mount | only `doc.FMT`, no numbers | `doc/lines`: the plain view with `-n` (a bare `doc` cannot sit beside the `doc/` folder, so the view is named `lines`; proposed, to confirm) |
| DOCX, EPUB, HTML (no source lines) | nothing to cite | block numbers: each block starts with `¶N`, its place in the document from 1; `outline.tsv` gives `start` and `end` as block numbers for these files, and the file's `README.md` says so |
| `data.FMT`, `data/sheet/NAME` | rows with no number | a `row` column first, from 1 (the file's data row, header not counted) |
| `doc/table/KEY` | rows with no number | a `row` column first, and the table's source lines in the `.json` row where the file has lines |

- The numbers are the file's, not the view's: line 120 of a section view is line 120 of the
  file, so `sed -n 120p FILE` finds it. A block number is the same in every view of a file.
- Formats with a "no numbers" column (the source extension on code) stay without numbers,
  so a copy still pastes clean.
- CLI and mount give the same bytes (T2 grows by these views).

Built on branch `feat/duckeyefs-beta3-rest` (2026-12-12), to review:

- CLI `-n` on a local `.md`, `.markdown` or `.txt` file (or one the sniffer calls
  markdown): the whole file, or with `-S NAME` the first section whose heading matches the
  case-insensitive glob `*NAME*`. The section runs to the line before the next heading of
  the same or a higher level, without trailing blank lines. Headings are ATX headings
  outside fenced blocks, found as `doc/sec/` finds them. No match exits 1.
- The mount's `doc/lines` (above), the `row` column on `doc/table/KEY`, and a `line`
  column in the table's `.json` (`_line` if the table has a `line` column) when the file
  has lines and every table was found by its delimiter row.
- Not built yet, and refused with exit 64 so nobody gets wrong numbers: `-n` with `-Q`,
  `-F`, `-E`, `-x` or `-s` on a document, `-n` with `--sheet` or `--reader`, and `-n`
  with an output format other than ansi, md or text. Block numbers (`¶N`) for DOCX, EPUB
  and HTML, and `outline.tsv` start and end as block numbers, are not built either.

### 4.10 Writing to documents (planned after beta, D15)

Teague, 2026-12-11: "We really should consider planning the ability to write to documents
too." Decided: plan it for after the beta. This is the plan, not a beta.2 item.

A write is a splice by address: replace one unit (a section, a function, a table, a code
block), named by its path, in the source file. The rest of the file is left byte for byte.

```sh
duckeye --replace 'sec#installer-options' new.md guide.md      # CLI first
duckeye --replace '.func#serve' - server.go < serve.go          # from stdin
.@/guide.md/bin/replace doc/sec/installer-options < new.md      # then the mount's bin/
```

- **Text formats only.** Markdown, source code, CSV and TSV, where the unit has a line
  range. DOCX, EPUB, HTML, PDF and Parquet refuse (exit 64): a round trip through markdown
  loses their formatting.
- **No lost edits.** The verb reads the file, finds the unit's line range, and writes only
  if the file is unchanged since that read (size, mtime and a hash). A changed file exits 1
  and says so. `--expect HASH` takes the hash that `outline.tsv` gives (a new `hash`
  column), so an agent can write against the version it read.
- **Dry run first.** `--diff` prints the unified diff and writes nothing. The write itself
  goes to a temp file in the same folder and is renamed over the original, so a reader never
  sees half a file.
- **Checked after.** The new file is parsed again; if the unit's key or kind changed (a
  section that lost its heading, code that no longer parses), the write is undone and exits 1,
  unless `--force`.
- **CLI first, mount second.** The mount gets the same verb in `bin/` (D2), which calls the
  CLI. It does not take writes to view files: editors save by writing a temp file and
  renaming it, and a write arrives in pieces, so a write to `doc/sec/KEY` cannot tell a
  half write from a whole one. The mount stays read-only (T4) unless started with `--write`,
  and even then only `bin/replace` writes.
- **Code.** For code, a later step can use sitting_duck's `ast_unparse_from` to check
  that the new text parses as the same kind of definition before the splice.

Open for the design: insert and delete (not only replace), several units in one call, and
whether `set-format` (4.7) is the first writing verb or this is.

### 4.11 Data with a hierarchy: databases, catalogs and remote sources (D16; step 1 in beta.2)

Teague, 2026-12-12: "Data should support hierarchical data too: eg a duckdb database, an
hdf file, a connection to a remote server (mcp or sql) or even a sql file that gets loaded
on demand." His example is a `catalog.sql` that installs `aws` and `ducklake`, makes an S3
secret, makes views over S3 and local Parquet, attaches a DuckLake catalog and defines a
table macro, then:

```bash
cat .@/catalog.sql/data/overview.md
ls .@/catalog.sql/data/raw
duckeye --fs set model data catalog.sql
jq .[].distribution .@/catalog.sql/raw/example_logs/profile.json
.@/catalog.sql/lake/macros/get_user_activity bob --kind=authentication
ln -s .@/catalog.sql/lake/macros/get_user_activity fetch_activity
fetch_activity -Z -t json alice  # options are the same as duckeye
```

#### Sources, by what opening them runs

| Source | Opening it runs | Gate |
|---|---|---|
| `.duckdb`, `.sqlite` / `.db` | nothing: `ATTACH ... (READ_ONLY)` reads the catalog | none to list. A view inside may read S3 or HTTP when its rows are read |
| `.h5` / `.hdf5` | an HDF5 reader extension | none to list. Which extension serves HDF5 on DuckDB v2.0.1 is not checked yet |
| A catalog file (`catalog.sql`) | every statement in it: `INSTALL` downloads code, a secret reads credentials, `ATTACH` opens network catalogs | **`+x` and trust** (below) |
| A remote SQL server or MCP server | a connection with credentials | only through a catalog file (`ATTACH 'postgres:...'`, duckdb_mcp), so it has the same gate. No other config format |

Remote sources come only through a catalog file. That keeps one place for credentials and
one gate.

#### Layout

DuckDB names are `catalog.schema.object`. The layout follows them:

```text
.@/F/data/overview.md                     catalogs, schemas, tables, views, macros, comments;
                                          row counts for local tables only
.@/F/data/SCHEMA/                         the file's own catalog (schema main is a folder too)
.@/F/data/SCHEMA/OBJECT/                  a table or view
    schema.tsv  profile.json  data.FMT  col/NAME   (as for a data file, 4.2)
.@/F/data/SCHEMA/macros/NAME              a table macro, as an executable
.@/F/data/@CATALOG/SCHEMA/OBJECT/         an attached catalog (the @ keeps it from
                                          clashing with a schema name)
```

- `profile.json` is the `summary` table as JSON (`SUMMARIZE`), one object a column. It
  needs a full scan, so it is built on first read and cached by the source's hash.
- The kind-folder links of D13 apply: each schema is linked at the companion's top
  (`.@/catalog.sql/raw -> data/raw`), with the same reserved names (a schema named `bin`
  or `data` gets no link).
- A `.sql` file's default model is `ast` (sitting_duck reads SQL). It shows `data/` only
  as a second model, through `as/data` (D11) or a pin (`duckeye --fs set -f data:catalog
  catalog.sql`, D12). That matches Teague's `set model data` line.
- In his example, `ATTACH ... AS lake.records` is not valid DuckDB (an alias is one name)
  and the macro mixes the schema `lake` with a catalog `lake`. The layout needs real
  `catalog.schema.object` names; the example would become `ATTACH ... AS records` and
  `records.warehouse.events`.

#### The gate: a catalog file runs only when it is `+x` and trusted

- Teague, 2026-12-12, on this choice: "Require +x too", "as there may be .sql files that
  should absolutely not be run as data even if trusted". So two conditions, both checked
  each time the catalog would run:
  1. **The exec bit on the real file** (`chmod +x catalog.sql`, not on `.@/catalog.sql`,
     which is read-only, section 3). It says that this `.sql` file is meant to run as a
     catalog. A migration, a `DROP` script or a dump without `+x` never runs as data, even
     if trusted. Removing `+x` stops it at once, with no revoke.
  2. **A trust record**: `duckeyefs trust catalog.sql` (also `duckeye --fs trust`) records
     the file's path and SHA-256 in the control database (9.1, `state.duckdb` under
     `$XDG_STATE_HOME/duckeyefs`), outside the project. Any change to the file blocks it again until a new trust, as direnv does.
     `duckeyefs trust --revoke` and `--list`.
- Each covers a gap in the other. `+x` travels with `git clone`, `tar` and `cp -p`, and
  Git does not record who set it, so `+x` alone would let a cloned repo's catalog run on
  the first read of `.@/catalog.sql/data/`. Reading is not invoking: agents and people
  `cat` files freely. The trust record never arrives with a clone, but alone it cannot say
  which `.sql` files are catalogs. Together: the file says it is runnable, and this user
  said yes to this exact content.
- `trust` does not set or clear `+x`, so the two stay separate acts. It records a file
  without `+x`, and says that the file also needs `chmod +x` to run.
- Until both hold, `.@/catalog.sql/data/` holds one file, `TRUST.md`: what the file would
  do (extensions it installs, secrets, attach targets, writes) and which of the two is
  missing, with the command for it. Mounting, `ls`, `stat`, `find` and `grep -r` never run
  a catalog file.
- On a file system with no exec bits (FAT, some network shares) a catalog cannot be marked,
  so it does not run. That is the safe side. In a repo with `core.fileMode=false`, Git
  does not keep `+x`, so each clone sets it by hand.
- Implicit runs by `ls`, `find`, `grep -r` and agents walking the tree are stopped by
  laziness and caching (below), whatever the gate.
- Before it runs, the file is split with DuckDB's own statement parser. Allowed: `INSTALL`,
  `LOAD`, `CREATE [OR REPLACE] SECRET | SCHEMA | VIEW | MACRO`, `ATTACH`, `SET`, `USE`.
  Every `ATTACH` gets `READ_ONLY` added. Refused, unless trusted with `--writes`: `COPY ...
  TO`, `EXPORT`, `INSERT`, `UPDATE`, `DELETE`, `CREATE TABLE`, `DROP`, `CALL`, and any
  statement it cannot classify. The catalog runs in an in-memory database, so its
  `CREATE` statements change nothing on disk.
- The CLI uses the same gate: `duckeye -f data:catalog catalog.sql` refuses a file that is
  not `+x` or not trusted with exit 77, and names the missing step.

#### One in-memory connection per catalog file

Teague, 2026-12-12: each SQL file gets "their own in memory connection within the fs
process", with the file's SQL run into it (`data_handle = ':memory:' + hash(file_path)`,
`db.execute(sql)`). That is the model for step 2:

- **Key.** The connection is keyed by SHA-256 of the file's real path and its content,
  not the path alone. An edit then gives a new key, so a stale catalog is never served,
  and the content hash is the one the trust record holds. The path is in the key because
  a relative `ATTACH 'events.duckdb'` means a different file in another folder.
- **Name.** In Rust each `Connection::open_in_memory()` is its own database, so the server
  keeps a map from key to connection; `:memory:` plus the key is the name it shows in logs
  and `overview.md`. A name only matters to share one database across connections, which
  nothing here needs.
- **Order.** Gate first (`+x` and trust, above), then the statement filter splits the file
  and runs the allowed statements one at a time, with `READ_ONLY` added to each `ATTACH`
  and `file_search_path` set to the file's folder. Not a single `execute` of the whole
  file, so a refused statement stops the run before anything after it.
- **Once per connection.** `INSTALL`, `LOAD`, `CREATE SECRET` and `ATTACH` run when the
  connection is built, not on each read. Secrets are temporary (in memory);
  `CREATE PERSISTENT SECRET` is refused, since it writes under `~/.duckdb`.
- **Memory.** A connection with attached catalogs can hold a lot. Idle connections close
  after 10 minutes, and at most 8 stay open (least recently used goes first); both are
  `serve` options. Listings come from the metadata cache, so a closed connection costs
  nothing until a view's rows are read; that read builds it again, and runs the catalog
  again (network included).
- **CLI.** `duckeye -f data:catalog FILE.sql` does the same in its own short-lived process.

#### No surprise network calls

- Listing comes from catalog metadata (`duckdb_schemas()`, `duckdb_tables()`,
  `duckdb_views()`, `duckdb_functions()`), read once after the catalog runs and cached by
  the file's hash, in `cache.duckdb` under `$XDG_CACHE_HOME` (9.1). A second `ls`, or a restart, does not
  run the catalog again. The first `ls` of `data/` after a trust does run it, and may
  reach the network.
- A view's rows are read only when one of its files is read. `stat` gives size 0 for a view
  that is not built yet, so `ls -l` costs nothing.
- `find` and `grep -r` skip `.@` (section 3). Pointed into `.@/F/data/` on purpose, they
  would read every view. Objects whose plan scans a remote path (`s3://`, `http(s)://`, a
  remote attach) are marked `remote` in `overview.md`, and their `data.FMT` returns at most
  1,000 rows with a last line saying so. The whole table is read through the CLI or
  `bin/duckdb`. `--no-remote` at mount start hides remote objects' rows entirely.

#### Table macros as executables

- Each table macro is an executable file (mode 0555): a short script that calls
  `duckeye -f data:catalog ABS/catalog.sql --call SCHEMA.NAME "$@"`. The source path and the
  macro name are written into the script, so a copy or a symlink anywhere still works. A
  copy (`cp`) also works with the mount stopped; a symlink into `.@` does not.
- Arguments (Teague, 2026-12-12: "`.../schema/table_macro arg1 arg2 --param3=arg3
  --param4=arg4` translates to `FROM schema.table_macro('arg1', 'arg2', param3:='arg3',
  param4:='arg4')`"):
  - Each positional argument becomes a positional string literal, in order.
  - Each `--NAME=VALUE` (or `--NAME VALUE`) becomes `NAME:='VALUE'`. A parameter left out
    takes the macro's default.
  - The call is `FROM SCHEMA.MACRO(...)`, and duckeye's output options apply to its rows.
- No SQL from argv. Every value is written as a string literal: each `'` is doubled and a
  NUL byte is refused (exit 64). DuckDB has no backslash escapes in a plain `'...'` literal,
  so doubling is the whole rule. A `NAME` is never written as given: it must equal one of
  the macro's parameter names from `duckdb_functions()`, else exit 64 with the macro's
  signature. Too few positional arguments, or too many, also exit 64 with the signature.
  The schema and macro names come from the catalog, not from argv.
- Every value is a string literal. In DuckDB a string literal takes the type of what it
  meets, so `WHERE id = '5'` works on an INTEGER `id` and `'2026-12-01'` works against a
  DATE. Where nothing gives it a type (`LIMIT n`, a function with overloads for several
  types), the macro casts it: `LIMIT n::INT`. No opt-in for unquoted values: it would put
  argv into SQL, and a cast in the macro does the same job. There is no way to pass NULL
  except leaving a defaulted parameter out.
- duckeye's options and the macro's arguments (Teague, 2026-12-12: "all options come first
  and end before the first positional parameter, with -- explicitly delimiting options and
  parameters", and "It's also generally how duckeye works"). The parsing is duckeye's own
  option loop, with one change, listed below:
  - Options come first and are duckeye's. They end at the first positional argument, or at
    `--`. From there on, every argument belongs to the macro, `--NAME=VALUE` included.
  - So `get_user_activity bob --kind=authentication` passes `kind:='authentication'`, and
    `fetch_activity -Z -t json alice` works as Teague wrote it. A name such as `--limit`
    is duckeye's before the first positional and the macro's after it, so there is no
    clash to settle.
  - duckeye knows how many values each of its options takes, so in `-t json alice` the
    `json` is the value of `-t`, not the first positional. Same for `-w N`, `-l N` and the
    other options with a value.
  - An option that duckeye does not know, before the first positional, exits 64 with the
    usage. It is not passed on to the macro, so a typo in a duckeye option never becomes a
    macro argument.
  - A first positional that starts with `-` needs `--` before it: `get_user_activity --
    -1`. A macro with only named parameters also starts its arguments with `--`:
    `top_events -t json -- --since=2026-12-01`.
  - After the options end, `--NAME` always means a named parameter. A positional value
    that itself starts with `--` cannot be passed; give it by name instead.
  - How this compares with duckeye's option loop today (`duckeye`, the `while (( $# ))` loop,
    checked at v0.28.0):
    - The same: `--` ends options; an unknown option exits 64; each option with a value
      takes the next argument; no bundling (`-Zt json` is not `-Z -t json`); `-` alone is a
      positional.
    - The one change: duckeye takes options before, between or after files (`duckeye
      doc.md -S Setup`, a comment in the loop says this is on purpose). A macro cannot,
      because its `--NAME` arguments come after the positionals. So for a macro, options
      stop at the first positional. duckeye itself keeps its order-free loop.
    - Smaller: duckeye takes `--NAME=VALUE` only for some long options (`--pages=`,
      `--select=`, `--color=` ...) and `--NAME VALUE` for the rest; a macro takes both forms
      for every parameter. `--fs`, `-V`, `-h`, `--init` and `--update` end duckeye's loop
      where they stand. The `-f log --tsv` and `-T --tsv` fast paths scan the whole command
      line before the loop runs. None of these apply to a macro's arguments.
- Scalar macros and functions are listed in `overview.md` only.

#### CLI features this needs (outside the mount)

1. `duckeye FILE.duckdb` (and `.sqlite`): the overview above. `-T` lists the hierarchy.
2. `--table SCHEMA.OBJECT` (or `-E table:SCHEMA.OBJECT`): read one table or view, then
   `-w -c -l -t -z` as for a data file.

Items 1 and 2 are built on branch `feat/duckeyefs-beta3-rest` (2026-12-12), to review:

- A file is a database by its suffix (`.duckdb`, `.sqlite`, `.sqlite3`), by `-f duckdb`
  or `-f sqlite`, or, for `.db`, by its header bytes (SQLite or DuckDB).
- The overview is the same bytes as the mount's `overview.md` (T1 checks it). `-T`
  prints a schema line, then `  SCHEMA.OBJECT  kind` lines, with table macros as
  `  SCHEMA.NAME(params)  table macro`.
- `--table OBJECT` with no dot means schema `main`. A name the file does not have exits 64
  and lists the names it has. With no `--table`, the options that need one (`-z`, `-w`,
  `-c`, `-l`, `-x`, `-Q`, `-F`, `-E`, `-S`, `-s`) exit 64 and say to name one.
- The file is attached `READ_ONLY` with extension autoload and autoinstall off. A SQLite
  file needs the sqlite extension; when it does not load, duckeye exits 2 and says so.
  `DUCKEYE_OFFICIAL` now lists `sqlite`, so `duckeye --init` installs it.
3. `-f data:catalog FILE.sql`: a catalog file as a data source, once it is `+x` and
   trusted.
4. `--call SCHEMA.MACRO ARGS...`: run a table macro with duckeye's output options.
5. `--trust FILE`, the same as `duckeyefs trust`.
6. `--sql 'SELECT ...'` over a source, already a candidate from the data round (round 11).

#### Where it fits

Teague, 2026-12-12: "Step 1 in beta.2". Three steps:

1. **Local database files, in beta.2**: `.duckdb` and `.sqlite` (and `.db` when it sniffs
   as one of them), read-only, CLI items 1 and 2, and the layout above. Their default model
   is `data`. Nothing runs, so no trust. What that means in beta.2:
   - Attached `(READ_ONLY)` in an in-memory session, with `autoload_known_extensions`
     off and no `httpfs` loaded, as duckeye runs today. A view whose plan reads a remote
     path fails with `error.txt` instead of reaching the network. Reading such views is
     step 3.
   - Table macros stored in the file are listed in `overview.md` only. Macros as
     executables, with the argument rule above, come with step 2.
   - The D13 links apply to schemas.
   - Tests: a `.duckdb` and a `.sqlite` fixture with two schemas, a view and a macro;
     `ls`, `stat` and `grep -r .@` stay offline; `data.FMT` matches `duckeye --table`.
2. **Catalog files, after beta.2**: SQL files as data sources. The `+x` and trust gate with
   a hash, one in-memory connection per file, the statement filter, the metadata cache,
   table macros as executables, CLI items 3 to 5, and the control database (9.1).
3. **Remote and the rest, after beta.2**: the remote row cap and `--no-remote`, HDF5 once a reader
   extension is checked, MCP through duckdb_mcp.

## 5. Models, file types and formats

| Model | File types in v0.1.0 | Reader | Extension needed |
|---|---|---|---|
| `doc` | `.md`, `.markdown`, `.rst`, `.docx`, `.odt`, `.epub` | `read_markdown_blocks`, panduck `read_<fmt>_blocks` | markdown, duck_block_utils; panduck for the last four and for the `doc/` tables |
| `ast` | the languages sitting_duck reads (`.rs .py .go .js .ts .c .cpp .java` and others) | `duckeye_core::classes::definitions_sql` | sitting_duck |
| `log` | `.log` | duck_hunt, `auto` then the line pattern `TIME LEVEL source: message` | duck_hunt |
| `data` | `.csv`, `.tsv`, `.parquet`, `.pq`, `.json`, `.jsonl`, `.ndjson`, `.yaml`, `.yml`, `.xlsx` | `duckeye_core::data::load_sql`: `read_csv`, `read_parquet`, `read_json`; `read_yaml` for YAML; `read_xlsx` for workbooks | core and json, parquet; yaml; excel |

Beta.2 adds `.duckdb`, `.sqlite` and a `.db` that sniffs as either to the `data` model, read
with `ATTACH ... (READ_ONLY)` (the sqlite extension for SQLite files). Section 4.11, step 1.

Data notes:

- A `.json` file whose root holds `pandoc-api-version` is a Pandoc document and gets
  `doc`, as in the CLI.
- `.yaml` and `.yml` move from `ast` to `data` (decision D7). sitting_duck reads YAML, but
  it gives no `fn/` or `type/` units, so its `ast/` companion had only the outline.
- `.toml` stays `ast` in v0.1.0. The `toml` extension has no build for DuckDB v2.0.1, so no
  reader gives it rows. When one does, `.toml` moves to `data` in a minor version.
- A CSV that is not UTF-8 is read again as Latin-1, as the core does today
  (`data::needs_latin1`).

A file type whose extension is missing at mount start gets no companion, and the mount's
log says which extension was missing.

Formats. The bare name (no suffix) is always present. Each extra format is the CLI's `-t`
output for the same selection, so the mount and the CLI give the same bytes.

| View | bare | `.md` | `.txt` | `.html` | `.json` | `.tsv` | `.csv` | source ext |
|---|---|---|---|---|---|---|---|---|
| `doc.FMT` (whole document) | n/a | `-t md` | `-t text` | `-t html` | `-t blocks` | n/a | n/a | n/a |
| `doc/sec/KEY` | markdown with source line numbers where the file has lines | `-S -t md` | `-S -t text` | `-S -t html` | `-S -t blocks` | n/a | n/a | n/a |
| `doc/code/KEY` | code with document line numbers | fenced block with its language | n/a | n/a | one row: key, language, start, end, text | n/a | n/a | `.sh`, `.py`, ...: the code, no numbers |
| `doc/table/KEY` | TSV with header | markdown table | n/a | n/a | rows, JSON Lines | TSV | CSV | n/a |
| `ast/KIND/KEY` | code with file line numbers (`-n`) | heading, kind, line range, fenced code | n/a | n/a | one row: key, kind, start, end, text | n/a | n/a | the code, no numbers |
| `log.FMT` (all entries) | n/a | counts by level and source | n/a | n/a | rows, JSON Lines | rows, with header | n/a | n/a |
| `log/level/L`, `log/source/S` | TSV with header | n/a | n/a | n/a | rows, JSON Lines | TSV | n/a | n/a |
| `data.FMT` (all rows) | n/a | markdown table (`-d -t md`) | n/a | n/a | rows, JSON Lines (`-d -t jsonl`) | rows, with header (`-d -t tsv`) | `-d -t csv` | n/a |
| `data/col/NAME` | one value a line, TSV escapes | n/a | n/a | n/a | `{"row":N,"value":V}`, JSON Lines | `row value`, with header | n/a | n/a |
| `data/sheet/NAME` | TSV with header | markdown table | n/a | n/a | rows, JSON Lines | TSV | CSV | n/a |
| `data/schema.FMT`, `data/summary.FMT` | n/a | markdown table | n/a | n/a | rows, JSON Lines | rows, with header | n/a | n/a |
| `outline.FMT` | n/a | indented list | n/a | n/a | rows, JSON Lines | rows, with header | n/a | n/a |
| `dynamic/TERMS/hits` | hits as text | `hits.md`: hits as markdown | n/a | n/a | `hits.json`: hits, JSON Lines | `units.tsv`: one row per unit matched | n/a | n/a |

`.json` on a table means JSON Lines: one object a line. `jq` reads it as a stream.

`row` is the 1-based row number in the file's own order, header not counted. A
`data.FMT` of a file near `--max-file-mb` is built on read like any view and is not kept
in the cache if it is larger than a quarter of `--cache-mb`.

v0.1.0 has no whole-file `ast.FMT`. The source file is the raw form, and `outline.tsv`
is the table.

## 6. Tables

### 6.1 `outline.tsv` and `outline.json`

The same columns as `duckeye -T --tsv`, in the same order, plus `unit`:

| Column | Type | Meaning |
|---|---|---|
| `file` | text | The source path, relative to the companion's folder |
| `kind` | text | `heading`, or the definition kind (`function`, `method`, `class`, `struct`, ...) |
| `level` | int | Heading level, or nesting depth for code |
| `name` | text | Heading title, or identifier |
| `start` | int | First line in the source, 1-based; empty where the file has no lines (DOCX, EPUB) |
| `end` | int | Last line, inclusive; empty as above |
| `lines` | int | `end - start + 1`; empty as above |
| `words_incl_subsections` | int | Words in the section and all its subsections; empty for code |
| `unit` | text | The path to read for it, relative to the file's companion, in the kind-folder form: `doc/sec/installer-options`, `ast/fn/conn.serve` |

The CLI gets the `unit` column too, so both front ends stay the same (`duckeye-core`).

For a data file the outline has one row per column: `kind` is `column`, `level` 1,
`name` the column name, `unit` `data/col/NAME`, and `start`, `end`, `lines`,
`words_incl_subsections` empty. A workbook adds a `sheet` row at level 1 for each sheet,
with its columns at level 2 under the first sheet only. So `.@/D/outline.tsv` answers
"which files have a column named `email`" in one read.

### 6.2 `log.tsv` and `log.json`

The same columns as `duckeye -f log --tsv`: `file line time level source message`. One row
is one entry. Lines that do not start an entry (stack traces, `Caused by:`) are joined to
the entry before them with ` | `. The CLI must do the same join before v0.1.0 (gate G3);
in round 9 it dropped those lines.

### 6.3 Folder tables: `.@/D/outline.tsv`, `.@/D/log.tsv`

The rows of every file under `D` that has the model, recursive, one header, `file` relative
to `D`. Folders and files whose names start with `.` are left out. A folder table is built
on first read and rebuilt when any file under it changes.

This is the many-file table. The spike's many-file wins (rounds 6 to 10) were measured
with `--show`, because a glob such as `*.rs@/outline.tsv` saw only listed companions.
v0.1.0 gives two ways to the same one call by default: the folder table, and a glob
over `.@/`, such as `cat .@/*.rs/outline.tsv`, which works because `.@/` is listed
(decision D8).

## 7. Queries: `dynamic/` and the `bin/` verbs (decisions D2, D5)

Teague, 2026-12-10: "I don't want search/ or select/ in the mount root", and "Maybe we
can move those to a /dynamic/ or something like /proc". So each companion has one folder
for computed results, `dynamic/`, and no `search/` or `select/`. Its paths are a small
structured grammar, as in the semantic file systems before it (Gifford's SFS, BeOS
queries, tag file systems): each path part is one `field:value` term, and the parts AND
together.

### 7.1 Query grammar

```text
query      = "dynamic/" term *( "/" term ) "/" result
term       = field ":" value  |  selector
field      = "text" | "sel" | "kind" | "name" | "in" | "lines" | "level" | "source"
selector   = ( "." | "#" | "[" ) *char           ; short for sel:...
result     = "hits" | "hits.md" | "hits.json" | "units.tsv" | "error.txt"
```

| Term | Matches | Example |
|---|---|---|
| `text:WORDS` | blocks that hold every word, case ignored; space or `+` between words. In a document a block is a paragraph, list item, table or code fence; in code it is a line | `dynamic/text:max header/hits` |
| `sel:SELECTOR` | each match of a duckeye CSS selector (`duckeye -Q`). A term that starts with `.`, `#` or `[` is a selector with no `sel:` | `dynamic/.fn:async/hits`, `dynamic/sel:code[language=sh]/hits` |
| `kind:K` | units in one kind folder (4.2): `fn`, `type`, `var`, `mod`, `sec`, `code`, `table`, `col`, `sheet` | `dynamic/kind:fn/text:timeout/hits` |
| `name:GLOB` | units whose key matches the glob (`*`, `?`), case ignored | `dynamic/kind:fn/name:serve*/units.tsv` |
| `in:KEY` | only inside the unit `KEY`, resolved as in 4.4 | `dynamic/in:installation/text:sudo/hits` |
| `lines:A-B` | units or blocks that overlap source lines A to B | `dynamic/lines:100-140/units.tsv` |
| `level:L`, `source:S` | log entries with that level or source | `dynamic/level:error/text:timeout/hits` |

On a data file, a block is a row, and the terms mean:

| Term | On data |
|---|---|
| `text:WORDS` | rows where the row's values, as text and joined, hold every word, case ignored |
| `kind:col`, `kind:sheet` | with `name:`, which columns or sheets go in `units.tsv` |
| `name:GLOB` | columns (or sheets) whose name matches |
| `in:KEY` | only the column `KEY`, or only the sheet `KEY`: `dynamic/in:email/text:example.com/hits` |
| `lines:A-B` | rows A to B, by `row` number |
| `sel:`, `level:`, `source:` | not for data: `error.txt` says so and names `bin/duckdb` |

A data `hits` file is TSV: a `row` column, then the row's columns, one header line. Its
`hits.md` is a markdown table and `hits.json` is JSON Lines. `units.tsv` has one row per
column that holds a match. v0.1.0 has no comparison term (`=`, `<`); filters beyond
`text:` and `in:` go through `bin/duckdb` (section 13).

Rules:

- **Order does not matter.** `dynamic/kind:fn/text:x` and `dynamic/text:x/kind:fn` give the same
  bytes; the outline order of results is kept.
- **Escapes.** `/` in a value is `%2F`, and `%` is `%25`. Nothing else needs an escape.
  Spaces are literal (quote the path in a shell). `+` is a space in `text:` only, because
  `+` is a selector combinator.
- **No free text.** A part with no `field:` and no selector start is an error, not a
  search. (`dynamic/timeout/hits` gives `error.txt`: "use text:timeout".)
- **Every query path is a folder**, so terms can be added below it. A query folder lists
  four files and nothing else:
  - `hits`: each match as a header line and its text (format below);
  - `hits.md`, `hits.json`: the same, as markdown or JSON Lines;
  - `units.tsv`: one row per unit that has a match, with the outline's columns.
  The result names carry the format, so a term value never has to be split from an
  extension (compare 4.5).
- **A term that cannot be read** (unknown field, bad selector, `lines:` that is not two
  numbers) gives a query folder with `error.txt` only. It says what was wrong and lists
  the fields. An agent can read why, which `ENOENT` cannot tell it.
- **Listing.** `dynamic/` is listed in every companion, under `--bin` and `--no-bin`. Its only
  listed entry is `README.md`: the grammar above, and three real queries for this file.
  Query folders below it are made on lookup and are not listed, since they cannot be
  counted.
- **Cost.** A query runs when a result file is first read, not on lookup or listing, and
  is cached like any view until the source changes.

The `hits` form:

```text
doc/sec/installer-options L3-21:
...the block's text...

ast/fn/Server.maxHeaderBytes L1033 (unit L1029-1034):
1033	return DefaultMaxHeaderBytes
```

`.@/D/dynamic/` runs over every file under `D`, and each header line starts with the file:
`installation.md doc/sec/installer-options L3-21:`. `units.tsv` then has the
`file` column filled.

### 7.2 Why `dynamic/` is listed

`dynamic/` is one folder, its `README.md` says what it is, and it lists nothing that a recursive tool
would run: inside a companion, `find` and `grep -r` see only `dynamic/README.md`, because
the query folders are not listed. It is the way in for an agent with no shell, under either
`--bin` option.

### 7.3 The `bin/` verbs

With `--bin` (the default), each companion has `bin/`. For an agent with a shell the verbs
are the interface (decision D2). Each is a short `sh` script that the mount generates for
that companion; it runs as the caller, not as the mount.

| Verb | Does | Needs |
|---|---|---|
| `bin/search WORDS...` | `cat "dynamic/text:WORDS/hits"`. `-f md`, `-f json` or `-f units` for the other result files; `-k KIND` adds `kind:KIND` | nothing |
| `bin/select SELECTOR` | `cat "dynamic/sel:SELECTOR/hits"` (it escapes `/` and `%`); same flags | nothing |
| `bin/duckeye ARGS...` | `duckeye ARGS... SOURCE`: the CLI on this file, any flags | `duckeye` on the `PATH` |
| `bin/duckdb [ARGS...]` | DuckDB with this file attached as database `f`, and `USE f` (below) | `duckdb` on the `PATH` |

**`bin/duckdb`.** The database `f` holds the same names as the companion's folders:

- For a document, `f` is `ATTACH 'SOURCE' AS f (TYPE panduck, READ_ONLY)`: views `blocks`,
  `sections`, `code`, `tables`, `links`, `images`, `metadata` and one view per table
  (panduck's own ATTACH, unchanged).
- For code, `f` is an in-memory database of views over sitting_duck: `ast` (`read_ast`),
  `fn`, `type`, `var`, `mod`, `imports`, `outline`.
- For a log, views `log` (the `log.tsv` rows), `entries` (duck_hunt's own rows) and
  `outline`.
- For data, views `data` (the file's rows, the same `FROM` as `duckeye -d`), `schema`,
  `outline`, and for a workbook one view per sheet, named by the sheet (as
  `duckeye_core::source::alias_sql` names them today).

Then `USE f`, so `FROM prices` or `FROM fn WHERE name LIKE 'serve%'` works with no
prefix. Extra arguments go to `duckdb`, so `bin/duckdb -c 'FROM outline'` runs one query.
A folder's `.@/D/bin/duckdb` is deferred (section 13).

## 8. Errors

| Case | Result |
|---|---|
| Write of any kind | `EROFS` |
| Unknown view, unknown format for this model, no unit matches | `ENOENT` |
| Several units match | The view reads as a list of paths (4.4), exit status 0 |
| The source could not be parsed | `.@/F/` holds `error.txt` (the reader's message) and `README.md` saying "could not parse: see error.txt". Other views return `EIO` |
| The needed extension is not loaded | `.@/F` does not exist; the mount log says which extension |
| File over `--max-file-mb` | `.@/F/` holds `error.txt` only |
| The source changed during a read | The read finishes on the old build; the next lookup gets the new one |
| A query term cannot be read | The query folder holds `error.txt` only (7.1) |
| `bin/duckeye` or `bin/duckdb` and the program is not on the `PATH` | Not listed. A read by name gets a script that prints which program is missing and exits 127 |

## 9. Configuration

None in v0.1.0. Options are mount flags (section 3).

A `.duckeyefs.json` in a folder was proposed (Teague, 2026-12-10) to change which view a
bare path gives. It is deferred: a path that means different things in different folders
breaks the guessing that worked in round 5 (8 of 8 first guesses right), and an agent does
not read a configuration file before it reads a path. The generated `README.md` (4.3)
gives the context a configuration file would have given.

### 9.1 A control database (D17, with catalog files after beta.2)

Teague, 2026-12-12: "there should probably be a control database or at least file config
for ducklakefs. I'd like a duckdb database that's only used for serialization of settings
and state or maybe caching makes the most sense." (Read here as duckeyefs.)

Proposal: two DuckDB files, both outside every project.

| File | Holds | If deleted |
|---|---|---|
| `$XDG_STATE_HOME/duckeyefs/state.duckdb` | trust records (path, SHA-256, `--writes`, when), linked folders (`link` and `unlink`, so `duckeyefs link --list` and a re-link after a reboot), saved `serve` settings, schema version | Lost decisions: every catalog needs a new trust, links need `link` again |
| `$XDG_CACHE_HOME/duckeyefs/cache.duckdb` | catalog metadata for listings, `profile.json` and `schema.tsv` results, keyed by content hash | Nothing lost: the next read builds it again |

- **Two files, not one.** XDG keeps state (must survive) apart from cache (safe to
  delete, and often excluded from backups). Clearing a cache must never drop a trust.
- **Not in it: format pins.** They stay in `.duckeye-formats` in the project (4.7): Git
  shows them, they can be shared, and the CLI reads them with no daemon. The state file
  holds only what is one user's and one machine's.
- **Locking.** DuckDB lets one process write a file, and while it does, no other process
  can open it, read-only included. The CLI (`duckeyefs trust`, and duckeye checking a
  trust) and the daemon all need `state.duckdb`. So no process holds it open: each opens
  it for one read or one transaction and closes it, and retries for up to 2 s on a lock.
  The cache file is the daemon's alone; the CLI never opens it.
- **Plain files stay possible.** The trust record in 4.11 becomes a table here; the
  `trusted` text file is not built.

Fit: with step 2 (catalog files), after beta.2 (Teague, 2026-12-12: "With catalog files"). Its first users are trust
records and the catalog metadata cache. Beta.2 needs neither: step 1 caches `profile.json`
in memory under `--cache-mb`, and pins live in `.duckeye-formats`.

## 10. Performance targets

Measured on the spike (cloud container, 4 cores, 64-file repo copy) and the targets for
v0.1.0. Targets are p95 unless the row says otherwise.

| Measure | Spike | v0.1.0 target |
|---|---|---|
| Warm `cat` of a view, process included | 1.30 ms median, 1.75 ms p95 | under 5 ms |
| `bin/search` warm, process and `sh` included | not measured | under 10 ms |
| First build of a file under 100 KB | 19 ms median, 149 ms for 82 KB | under 250 ms |
| First build of a 500-page EPUB | 1.4 s | under 3 s |
| `grep -r` over the mount with `--hide`, against the source | 15 ms against 5 ms (companions hidden) | under 4 times the source |
| `find` over the mount, 64 files, cold (one parse per file) | not measured | under 3 s |
| Folder `outline.tsv`, 47 files, cold | 1.2 s (CLI `-T --tsv`) | under 2 s |
| `data.tsv` of a 10 MB CSV, cold, to the last byte | not measured | under 1 s |
| Memory after all views of 64 files are built | 199 MB | under `--cache-mb` (256 MB) |
| Changed file to new view | 1 s | 1 s |

`bin/duckdb` start-up is DuckDB's own (1 to 2 s with extensions) and has no target.

## 11. Security

- Read-only. The mount process runs no program for a read.
- A query reads only its own file (or, in `.@/D/dynamic/`, the files under `D`). It runs SQL
  that the mount builds from the terms; no term value is put into SQL as text.
- `bin/` scripts run as the caller who executes them. `bin/search` and `bin/select` only
  read paths in their companion. `bin/duckeye` and `bin/duckdb` start the caller's own
  `duckeye` and `duckdb`, which can do anything those programs can (write files, load
  extensions, use the network). The mount does not limit them; they are the same programs
  the caller could run without the mount. `--no-bin` removes them.
- The mount shows the source's own modes and owners for real files. Views take the source
  file's owner, and are readable by those who can read the source.
- `allow_other` is off unless the FUSE option is passed.
- No network from the mount. Extensions load from the local DuckDB extension folder;
  `duckeye --init` installs them before the first mount.

## 12. Acceptance criteria and release gates

Tests in the repo:

- **T1 Golden views.** For each fixture under `fixtures/` (markdown with code blocks and a
  table, Rust, Python, Go, DOCX, EPUB, a log, a CSV, a Parquet file, JSON Lines, a YAML
  list of records, an `.xlsx` with two sheets, a Latin-1 CSV), the expected bytes of every view in section
  5 and of each `README.md`. Run by `test.sh`.
- **T2 CLI parity.** For each fixture, `outline.tsv` equals `duckeye -T --tsv`, `log.tsv`
  equals `duckeye -f log --tsv`, `dynamic/text:W/hits` equals `duckeye -s W --blocks`, and each
  `doc.FMT` equals `duckeye -t FMT`. For data, each `data.FMT` equals `duckeye -d -t FMT`
  and `data/summary.tsv` equals `duckeye -z -t tsv`.
- **T3 Resolution.** Exact, suffix, part, ambiguous and missing keys, `~2` duplicates, the
  `Response.json` case, kind folder against short form, and a unit named `README`.
  Query terms: each field, term order, `%2F` and `%25`, a bare word (error), a bad selector
  (error).
  Beta.2 (D13): each top-level kind link reads the same bytes as its `MODEL/KIND` path,
  and no model's kind folder has a reserved top-level name (4.8).
- **T4 Mount safety.** Every write call returns `EROFS`; `find`, `grep -r`, `rg --hidden`,
  `du` and `tar` over the mount see the source plus one `.@` link per folder, and build no
  view; `.__duckeye/` is not listed; `ls .@/`, `cd .@` and `cat .@/F/outline.tsv` work through
  the link; the links are relative (move the mount point and they still resolve); with
  `--hide`, `find -L` and `grep -R` see one empty folder per companion and build nothing; `cat .@/*.rs/outline.tsv`
  in bash reads every Rust file's outline; a real `.@` in the source wins; a file named
  `README.md` and the folder's `README.md` do not collide; `--no-bin` lists no `bin/` and
  `dynamic/` still answers; `find` inside a companion lists `dynamic/README.md` and no
  query folder.
- **T5 Change.** Edit a source file; the new view shows within 1.1 s; no stale view after.
- **T6 Concurrency.** A 500-page EPUB build does not delay a warm read of another file by
  more than 10 ms.
- **T7 Performance.** Section 10 targets, scripted from `bench/measure.py`.
- **T8 Verbs.** `bin/search W` equals `dynamic/text:W/hits`; `bin/duckdb -c 'FROM outline'` equals `outline.tsv` for each fixture;
  `doc/table/KEY.tsv` equals `bin/duckdb -c 'FROM KEY'`; `data.tsv` equals
  `bin/duckdb -c 'FROM data'`; a missing `duckdb` gives exit 127.

- **T9 Linked mode.** On each fixture tree: every view under `SRC/X/.@/` after `link`
  has the same bytes as the same path under a mount of `SRC`; `link` twice changes
  nothing; `link` never replaces a real `.@` (file, folder or foreign link); `unlink`
  removes only its own links; Git-ignored folders get no link without `--all`; the
  exclude line is added once; `git status` shows no `.@`; a stopped server gives
  `No such file or directory` and real files still read and write; `serve` refuses root;
  the server's root and folders list nothing but `README.md` and `.@`; `find`,
  `grep -r` and `rg --hidden` over `SRC` build no view. `duckeyefs mount` starts a
  stopped server and links `.`; run twice it uses the running server; `duckeyefs unmount`
  removes the links and leaves the server running. In the CLI's tests, `duckeye --fs`
  passes every argument unchanged and keeps duckeyefs's exit status, with no `duckeyefs`
  on the `PATH` it exits 127, and `eyesup` and `eyesup -d` run `mount` and `unmount`.

Gates before the beta is published (decision D3):

- **G2 Repeat round 10 on the v0.1.0 layout, in linked mode**: the agent works in the real
  project folder after `duckeyefs link`, with `.@` links, folder companions, kind folders,
  `dynamic/`, `bin/` verbs, `README.md`. Pass: calls and right answers no worse than round
  10's mount (22 calls, 16/16). The 2026-12-10 pass (16/16 in 19 calls) was on the spike's
  layout and does not carry over. Mount mode needs no second run, because T9 shows that
  both modes give the same bytes for every view.
- **G3 CLI parity changes merged:** `unit` column in `-T --tsv`, stack lines joined in
  `-f log --tsv`, `-s --blocks`, and `duckeye-core` opens `.yaml` and `.yml` as data with
  `read_yaml` (today `reader.rs` gives them sitting_duck's `yaml` language).
- **G4** T1 to T9 pass in CI on Linux.
- **G5** Teague says yes to publishing. Given 2026-12-10 ("Publish when ready"), on condition
  that G2 to G4 pass. Before anything goes out, he sees what is published and where, and
  confirms that step.

(G1, a test with agents that have Read and Glob only, is dropped by decision D3. The name
G1 is not used again.)

## 13. Deferred

| Item | Why not in v0.1.0 |
|---|---|
| `data/key/` for config files (`data/key/server.port` in a YAML or JSON object) | Needs the CLI's `-Q '#key'` in `duckeye-core`; `cat` of the file answers today |
| `.toml` as `data` | The `toml` extension has no build for DuckDB v2.0.1 |
| A comparison term in `dynamic/` (`col:NAME=VALUE`, `<`, `>`) | No spike test; `bin/duckdb` does it; a grammar for values needs a choice of types |
| `col/` and `schema.tsv` for sheets after the first | One folder per sheet doubles the tree; `bin/duckdb` has every sheet |
| `.zip`, `.git`, `.duckdb`, `.sqlite` | Each holds many tables or files; the CLI reads them, but a layout needs its own decision |
| `transcript` model | Name reserved; no reader or test yet |
| Whole-file `ast.FMT` | The source is the raw form; no task in the spike needed it |
| More `ast` kind folders (`call/`, `try/`, `loop/` ...) | sitting_duck has the classes, but a folder of every call is large and no task needed one; `bin/select .call` covers it |
| Units in logs (`log/LINE`) | No task needed it; `log.tsv` and `log/level/` answered every log question |
| Query results as folders of links (`dynamic/kind:fn/` listing one symlink per unit, as SFS did) | `hits` and `units.tsv` answer the same questions; links need a naming rule for keys |
| More query fields (`time:`, `calls:`, `has:`) | No task needed them; `sel:` covers most |
| `.@/D/bin/duckdb` (a folder as a database) | Needs a choice of how many files to attach; no task needed it |
| A read-only agent test (the old G1) | Dropped by decision D3; worth running before a claim for agents with no shell |
| HTML (webbed) and PDF | webbed was not built in the spike; PDF has no line model |
| `.duckeyefs.json` | Section 9 |
| `F@.ext` short names | Not listed, so no glob matches them; a second name for each view; an agent cannot find them |
| `F@/` beside the file, or a `🦆` name | Replaced by `.@/` (decision D8): `F@/` could not be listed without every tool walking it, and `🦆` is hard to type and costs agents more tokens per path |
| Writing through the mount | Out of scope |
| `duckeyefs mount --standalone` (a separate duckeyefs process for one folder) and `mount --shared` (the shared server, said explicitly); first named `--mount-standalone` and `--mount-shared` | Teague, 2026-12-10: "eventually". `mount` is the shared form; a standalone process per folder needs its own design for where it mounts and how it stops |
| Plug-ins: extra virtual executables in `bin/` or extra files in a companion, added the way duckdb_mcp adds tools | Teague, 2026-12-10: "for another day". No design yet |
| A watcher that links new folders, and a systemd user unit for `serve` | `link` again does the first; a unit file is a packaging choice |
| A mirror of `/`, or a mount over the source (13.1 B and C) | Every file operation, or every write, would go through the daemon |
| macOS (macFUSE, FUSE-T) and Windows (WinFsp) | Linux first |
| Search ranking (`-R`) and natural language (`-F`) | They call a network service |

### 13.1 One process for every folder: options compared

Teague asked on 2026-12-10 for one `duckeyefs` process that serves every folder and puts
`.@` in each. v0.1.0 already serves every folder under `SRC` from one process, but only
inside `MNT`. Four ways to go further were compared; the tests ran on Linux 6.18 with the
scratch fuser 0.15.1 mount used for section 3.

| Option | How | Cost and risk |
|---|---|---|
| A. One mount per source (v0.1.0) | `duckeyefs SRC MNT`; `.@` in every folder of `MNT` | Agents work in `MNT` and edit in `SRC`. One process can hold several mounts |
| B. Mirror of `/` | One daemon per user at `$XDG_RUNTIME_DIR/duckeyefs`: `root/` mirrors `/` with a `.@` link in each folder, `companions/` serves the views by absolute path | Every `stat`, `readdir` and `open` goes through the daemon. FUSE passthrough removes the read cost, but needs Linux 6.9 or later and `CAP_SYS_ADMIN` for its backing-file call, and fuser 0.15.1 has no passthrough (checked). Must run as the user, never with `allow_other` (as root it would let any user read any file). Must hide its own mount point (a loop) and skip `/proc`, `/sys`, `/dev`, network and other FUSE mounts. `/run` is owned by root, so the path is `$XDG_RUNTIME_DIR` |
| C. Mount over the source | `duckeyefs --over SRC`: the daemon opens `SRC` before it mounts on `SRC` | Tested: the daemon still reads the hidden source through the open folder. But the folder is read-only while mounted, so editors and builds there fail. Usable only with a write passthrough, which is outside v0.1.0 (section 2) |
| D. Linked companions | One companion-only daemon per user at `$XDG_RUNTIME_DIR/duckeyefs/ABS/PATH/`; `duckeyefs link SRC` writes a real `.@` link in each folder of `SRC` to that folder's companions; `duckeyefs unlink SRC` removes them | Tested in a real folder: `grep -r` skips `.@`, `cat docs/.@/a.rs/outline.tsv` works, the files stay editable, and a stopped daemon leaves the link dangling (`No such file or directory`). It writes one link per folder into the user's tree; new folders need `link` again or a watcher; Git shows `.@` as untracked unless `.@` is in an exclude file; a container that mounts only the project sees dangling links |

Decided (D9): A and D are both in v0.1.0. D gives `.@` in every real folder from one process at the
lowest cost, because only the companion views go through FUSE; the source keeps native
reads and writes, needs no passthrough and no mirror of `/`. B and C put every file
operation, or every write, behind the daemon to get the same result. D needs its own
spike: `link`, `unlink`, a watcher for new folders, Git excludes, and T4's tool checks on
linked folders. These are now section 3.1 and T9. B and C stay out.

## 14. Versioning

The commands and options (sections 3 and 3.1), the link target form, the path grammar (section 4), the kind folder names (4.2), the table columns (section 6),
the query grammar and the verbs (section 7) and the error table (section 8) are the
interface. In 0.x, a minor
version may change them and must say so in the change log. A patch may not.

## 15. Decisions (Teague, 2026-12-10) and open questions

Decided:

- **D1 Kind folders.** Code paths are `ast/fn/KEY` and `ast/type/KEY`. Each model has
  folders named from its own types (4.2): sitting_duck's semantic classes for code,
  panduck's ATTACH views for documents, level and source for logs. The short form
  `MODEL/KEY` also answers (4.4). Each model folder has a `README.md` (4.3).
- **D2 `bin/` verbs are the interface for shells.** Verbs: `search`, `select`, `duckeye`,
  `duckdb` (7.3). `bin/search` and `bin/select` are thin wrappers over `dynamic/`.
- **D3 One agent gate.** The beta is gated on the round 10 rerun on this layout (G2), not
  on a read-only agent test.
- **D4 `--bin` / `--no-bin`.** Default `--bin`. `--no-bin` removes `bin/` only.
- **D5 One query folder.** No `search/` or `select/` in a companion. Queries go in one
  listed folder, `dynamic/`, with a structured grammar of `field:value` terms (7.1).
  ("Maybe we can move those to a /dynamic/ or something like /proc", Teague.) Name
  `dynamic/` chosen by Teague, 2026-12-10, over `query/` and `q/`.
- **D6 `type/` stays.** Teague chose `type/` over `class/`, 2026-12-10.
- **D7 A `data` model.** "Add a data/ model too" (Teague, 2026-12-10). For CSV, TSV,
  Parquet, JSON, YAML and XLSX: kind folders `col/` and `sheet/`, tables `schema.tsv` and
  `summary.tsv`, the same readers as `duckeye -d`. Choices made in writing it, open to
  change: YAML moves from `ast` to `data`; TOML stays `ast` until its extension builds;
  `dynamic/` gets no new field for data.
- **D8 One `.@/` folder per folder.** "Should we show the files? ... Maybe `.@/my-file/outline.md`
  instead of `my-file@/outline.md`", then "Switch to .@/" (Teague, 2026-12-10). `.@/` is
  listed; a folder's own views are in its parent's `.@/`, and the mount root's are in
  `.@/.@/` (section 3). Changed the same day: companions list their views by default ("The
  .@/ lists nothing seems like an unnecessary limitation now", Teague, 20:45), and `--hide`
  replaces `--show`. Then, to keep `find` and `grep -r` out ("Is there a way to stop find
  and grep -r from descending by default", 20:46), each `.@` is a symbolic link into an
  unlisted store `.__duckeye/` (Teague, 20:48: "Let's do that!"). He suggested a target such as
  `/run/duckeyefs/root/absolute/path/to/file`. Kept relative instead: an absolute target
  needs a second served tree at a fixed runtime path, and in a test it did not resolve in
  a mount namespace that had only the project, which is what a container or a bind mount
  gives. A relative link into `.__duckeye/` resolved in both. Tool behaviour tested on a FUSE
  mount. The store was first named `.@@`; renamed to `.__duckeye` ("Maybe we should use
  .__duckeye/ instead of .@@", Teague, 20:54), so `ls -l` and `realpath` name the tool.

- **D9 Linked mode in the beta.** "Is there a better way ... a single duckeyefs process that
  could handle every folder and also put .@ in each folder" (Teague, 20:51), then "Add
  links to the beta" (20:55), over keeping it for v0.2. Section 3.1 and T9; G2 runs in
  linked mode. The absolute target is his 20:48 idea in a form that works: the server
  lives at `$XDG_RUNTIME_DIR/duckeyefs` because `/run` is owned by root. In linked mode
  each folder's `.@` sits under that folder's own path in the server, so a folder's
  companion list and its own views do not collide and no `%2F` key is needed. Mount mode
  keeps relative links into `.__duckeye/` for containers.

- **D10 `duckeye --fs mount` and `eyesup`.** "Let's also add a `duckeye --mount [.]` and
  --unmount option and to set it up... and maybe --mount-standalone and --mount-shared
  eventually. Lastly, maybe an optional eyesup alias to add or remove directory links"
  (Teague, 21:14). Renamed before v0.28.0 to `duckeye --fs mount` and `--fs unmount`,
  with `--fs` passing every argument to duckeyefs (Teague, 2026-12-11, 04:24 and 04:27:
  "to keep the namespaces clean", "Rename before v0.28.0"); the optional `eyesup` stays
  (section 3.1). Later: `mount --standalone`, `mount --shared` (section 13). Open:
  `mount` writes links and does not mount over `DIR`, so the name may surprise someone
  who knows FUSE; the help text says what it does. Decided: duckeyefs is a separate
  program in the duckeye repo, with its own binary and tag; `duckeye --fs` is the way in
  from the CLI ("Separate, same repo", Teague, 21:50, in answer to "Or should that
  be a separate tool", 21:14). Today duckeyefs builds its views with its own DuckDB code,
  not with `duckeye-core`; release step 1 moves it.

Known conflict, kept on purpose:

- **`type/` against sitting_duck's `.type`.** In sitting_duck, `.type` selects type
  *references* (the `TYPE` kind), and classes are `.class`. So `ast/type/Server` holds
  what `bin/select '.class#Server'` finds, not what `bin/select '.type#Server'` finds.
  The `ast/README.md` says so, and `dynamic/kind:type` means the folder, not the selector
  class. A later change could make duckeye's selector accept `.type` for definitions; that
  is not in v0.1.0.

Decided (beta.2):

- **D11 `as/`.** Teague, 2026-12-11, section 4.6; into beta.2 on 2026-12-12 ("Add both").
  `.@/F/as/MODEL/[fmt/SUB/]` for every regular file; log level tables gain `.md`.
- **D12 `set-format`.** Teague, 2026-12-11, section 4.7; into beta.2 on 2026-12-12 ("Add
  both"). A `.duckeye-formats` file, `duckeyefs set` (also `duckeye --fs set` and
  `.@/.duckeye/bin/set-format`), read by the CLI too; not added to `.git/info/exclude`.

- **D13 Kind folders linked at the top (proposed for beta.2).** Teague, 2026-12-11,
  section 4.8: yes. Relative symlinks from `.@/F/KIND` to `MODEL/KIND` for the default
  model's kind folders only; reserved top-level names win, and no kind may take one.
- **D14 Line numbers in every view (proposed for beta.2).** Teague, 2026-12-11, section
  4.9: yes. CLI `-n` on documents, a numbered bare `doc` view, block numbers (`¶N`) for
  DOCX, EPUB and HTML, and a `row` column on data and table views. 2026-12-12: the numbered
  view is proposed as `doc/lines`, since a bare `doc` cannot sit beside `doc/`; `¶N` and
  `-n` with `-Q` or `-s` are not built yet.
- **D15 Writing to documents (planned after beta).** Teague, 2026-12-11, section 4.10:
  yes, as a plan. A splice by address through a CLI verb, then `bin/replace`; text formats
  only; a hash check, a dry-run diff and a reparse; the mount stays read-only unless
  `--write`.

Decided (Teague, 2026-12-12):

- **D16 Data with a hierarchy.** Section 4.11: databases, catalog files and remote sources
  under `data/`, in three steps. Step 1, read-only local `.duckdb` and `.sqlite` files, is
  in beta.2 ("Step 1 in beta.2"). Step 2, catalog files with a two-part gate (`+x` on the
  file and `duckeye --fs trust` with a hash) and table macros as executables (his argument
  rule, duckeye's option loop), comes after beta.2. So does step 3: remote sources, HDF5
  and MCP.
- **D17 A control database.** Section 9.1: `state.duckdb` (trust, links, settings) and a
  separate `cache.duckdb`, both under XDG folders, opened per operation; pins stay in
  `.duckeye-formats`. Teague, 2026-12-12: "With catalog files", so with D16 step 2, after
  beta.2.

(The old question on the default of `--bin` went away when `dynamic/` became listed under
both options.)

## 16. Release steps

`duckeyefs-v0.1.0-beta.1` was published as a prerelease on 2026-12-10, after PRs #85,
#86 and #87 merged. The steps below are kept as they were written. After beta.1, `--mount` and
`--unmount` became `duckeye --fs mount|unmount` on branch `feat/fs-mount`, before
duckeye v0.28.0 (3.1).

1. Move `prototypes/duckeyefs` to `crates/duckeyefs` on `duckeye-core`, as its own binary
   (D10). Not done: PR #86 keeps it in `prototypes/` with its own DuckDB code.
2. Build sections 3 to 8, mount mode and linked mode (3.1), and `duckeye --mount`,
   `--unmount` and the optional `eyesup` in the CLI and `install.sh`; pass T1 to T9.
   Built on branches, not merged: PR #86 (duckeyefs, 73 tests pass, T2 waits on PR #85)
   and PR #87 (`duckeye --mount`, `install.sh`).
3. Run G2; record results in `docs/dev/duckeyefs-results.md`. G2 in linked mode passed
   on the PR #86 branch: 16 of 16 in 21 calls, limit 22.
4. Merge the CLI changes in G3.
5. Tag `duckeyefs-v0.1.0-beta.1` and publish, only on Teague's yes (G5).
