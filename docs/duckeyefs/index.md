# duckeyefs (beta)

!!! warning "Beta, Linux only"
    duckeyefs v0.1.0 is a beta. Paths and options can change in a minor version until
    1.0; the change log names each change.

duckeyefs shows duckeye's views of your files as plain files. Each folder gets a hidden
entry, `.@`. In it, each document, source file, log and data file has a folder of views:
an outline, each section, each function, each table, each column. Any tool that reads
files can use them: `ls`, `cat`, shell globs, editors and coding agents.

```sh
cat docs/.@/guide.md/outline.tsv               # one row per section
cat docs/.@/guide.md/doc/sec/ports             # one section, with line numbers
cat src/.@/server.py/ast/fn/WidgetStore.add    # one method
cat data/.@/users.csv/data/col/email           # one column
cat .@/.@/outline.tsv                          # every file's outline
```

duckeyefs uses the same column names for its tables as the `duckeye` CLI, so a pipeline
works on either.

duckeyefs is a separate program from `duckeye`, in the same repository, with its own
release. `duckeye` does not need it. `duckeye --fs ...` calls it when it is installed.

## Where to start

| You want to | Read |
|---|---|
| try it in ten minutes | [Getting started](getting-started.md) |
| work with one kind of file | [Documents](howto-documents.md), [code](howto-code.md), [logs](howto-logs.md), [data files](howto-data.md), [archives](howto-archives.md) |
| give it to a coding agent | [Use it from an agent](howto-agent.md) |
| look up a path, a query or a flag | [Paths](paths.md), [queries and verbs](queries.md), [modes, options and errors](modes.md) |
| know why it exists, and when not to use it | [Why a mount](explanation.md) |
| fix a problem | [Troubleshooting](troubleshooting.md) |

## Two modes

| Mode | Command | Use it for |
|---|---|---|
| Linked | `duckeye --fs mount` in the project (or `duckeyefs mount ~/proj`) | Your own projects. `.@` appears in the real folders, and the files stay editable |
| Mount | `duckeyefs ~/proj ~/mnt/proj` | A read-only copy, for example for an agent or a container |

Both modes use the same view builder. See [Modes, options and errors](modes.md).
