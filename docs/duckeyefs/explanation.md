# Why a mount

A coding agent, an editor or a shell script can read files. duckeyefs gives them duckeye's
parsed views as files. So they need no new program and no plugin.

## The question

The idea came with a doubt: does a mount save an agent anything that `grep` does not? A
spike answered it with A/B tests. The same questions went to agents with plain files, with
the mount, and with the `duckeye` CLI. The full notes are in
[the spike's README](https://github.com/teaguesterling/duckeye/blob/main/prototypes/duckeyefs/README.md).

## What the rounds showed

| Question kind | Result |
|---|---|
| A word to search for | plain tools were level or ahead |
| Lookup of a named function or heading | all three were right; one `grep -A` did as well |
| Questions about structure | plain and mount both used 9 calls (CLI 11); the mount used fewer tokens, almost all from one EPUB |
| Longest functions, sections and log errors over many files | the parsed table was right where plain scripts were fragile |
| Data files | mount 12/12 in 17 calls, CLI 21 calls, plain 18, with 13% fewer tokens for the mount |

Details that matter:

- In one round, two plain agents were wrong: raw strings broke an `awk` brace match, and
  `grep -c ERROR` counted traceback lines.
- When the same table went into the CLI (`duckeye -T --tsv`, `duckeye -f log --tsv`), the
  CLI tied the mount.
- On 16 lookup and search questions, the mount passed its bar in mount mode (16/16 in 19
  calls, against 22) and in linked mode (16/16 in 21 calls).
- A warm read of a view took about 1 ms.

## The verdict

**The table is the product, not the mount.** Where the mount won, the table did the work.

## Limits of those tests

- Most tasks ran once per arm. A one-call difference is noise: the same prompt gave 23 and
  then 19 calls.
- The corpus was the duckeye repository and a few public files. DOCX and EPUB files made
  from markdown are cleaner than real ones.
- The data round used a stand-in reader for YAML and XLSX. duckeyefs still uses it.
- Token savings stayed under 20% in most rounds.

## When to use what

| Use | When |
|---|---|
| `grep`, `rg` | you have a word to search for, in plain text files |
| the `duckeye` CLI | you can run programs, or you want one table over many files |
| duckeyefs | a tool reads only files; you want `cat`, globs and `awk` over parsed views; or an agent works in a folder you mount read only |

Use the CLI instead of duckeyefs on macOS or Windows, for PDF or HTML files, for archive
members, and for any place with no FUSE.
