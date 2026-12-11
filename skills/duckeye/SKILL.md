---
name: duckeye
description: >-
  Use this skill when the user asks about reading, rendering, searching,
  navigating, or converting documents (markdown, HTML, PDF, DOCX, EPUB, LaTeX,
  Jupyter notebooks, ZIM archives) or source code ASTs (Python, Rust,
  Go, C/C++, JS/TS, Java, Kotlin, Swift, Ruby, PHP, Lua, Bash, etc. via sitting_duck)
  in the terminal, or when inspecting structured data files (parquet, CSV, JSON,
  YAML, TOML, XLSX, ZIP, git logs). Also activate when querying code by CSS
  selectors (-Q), or when the user mentions duckeye, dep, der, sitting_duck, or
  duck_block_utils.
version: 0.28.0
---

# duckeye

Reads documents and code as structure, so you print one section or function instead of
the whole file. Piped output is already plain text: no `-t text` or `--color` needed.

```sh
duckeye -T FILE                  # outline: headings, or code definitions
duckeye -S 'Install' FILE        # one section or definition, with its children
duckeye -s 'term' FILE           # the innermost sections that contain term
duckeye -Q '.func#parse' FILE    # code by selector: .func .class#Name .func[name^=test_]
duckeye -n -Q '.func#parse' FILE # same, with file line numbers
duckeye -t md -S 'Usage' FILE    # a section as markdown (-t: md html text pandoc blocks)
duckeye -d FILE                  # data files and a document's blocks as rows
```

- Start with `-T`, or `-s` when you know a word. Then `-S` or `-Q` for the part you need.
- A short file: read it whole. That is one call, not two.
- DOCX, EPUB, ODT, PDF, HTML, notebooks: same flags. `-P 3-5` picks PDF pages.
- `-S` and `-s` exit 1 when nothing matches.
- `-T` on code ends each line with the definition's lines (`parse()  L8-10`), and `-S`
  takes the line as printed. `-T -t md` writes the outline as markdown.

Everything else (data modes, tables as data, ZIM, `-F`/`-R`, style sheets, environment
variables) is in `reference.md` beside this file, and in `duckeye --help`.
