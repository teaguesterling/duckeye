# How to use duckeyefs from an agent

A coding agent that can read files can use duckeyefs. It needs to know the paths, because
`ls`, `grep` and `rg` do not show `.@` unless asked.

## Give it a read-only mount

```sh
duckeyefs ~/proj ~/mnt/proj
```

Then tell the agent the mount path. It cannot write to your files through the mount. For
a container, mount first and bind the mount point into the container.

## What to tell it

Name the paths directly. This is a prompt that passed our test, with your mount path:

> The files are in `~/mnt/proj`. Each file F has a folder `~/mnt/proj/.@/F/` (ls and rg
> skip `.@`) with: `bin/search WORDS` (each matching block or code line, with its section
> or definition and line range), `outline.tsv`, `doc/sec/<slug>` (one section; the first
> words of the heading, lowercase with dashes, are enough), `ast/fn/<Name>` (one function;
> methods as `Type.name`), `ast/type/<Name>` (one struct or class; its first line counts
> and names the fields), `doc.md` (whole text). Code line numbers are the file's own. To
> search all files: `~/mnt/proj/.@/.@/bin/search WORDS`.

For a file in a subfolder, the folder is `sub/.@/F/`, not `.@/sub/F/`. Say so if your
project has subfolders.

## What we learned from tests

The numbers come from the spike's A/B rounds on the duckeye repository. See
[Why a mount](explanation.md) for their limits.

- **Name the paths.** "Start with the README.md" cost about one extra call per question.
- **Say that types count their fields.** Agents counted fields wrong until the type view
  gave the count.
- **Say how method keys look** (`Type.name`), so that the agent guesses the path.
- **Ask for search first.** "Grep first, then read only those lines" cut a plain agent's
  reading on large files by about 80%. This advice helps with or without duckeyefs.
- **Do not expect cheaper lookups** on a question that has a word to search for. Plain
  `grep` did as well there.

## Linked folders

An agent in your own project folder can use `duckeye --fs mount` paths in the same way.
The `.@` entries are links to a per-user server. A sandbox that hides that server sees
broken links; give it a mount instead.
