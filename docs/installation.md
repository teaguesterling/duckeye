# Installation

`duckeye` is distributed as a single executable script accompanied by an automatic multi-platform installer.

## Prerequisites

* **DuckDB**: Version 2.0.0 or newer. Teague dropped DuckDB 1.5.x on 2026-11-10,
  when `-S` and `-s` moved onto panduck's narrow functions. Those need panduck v0.10.0,
  and the 1.5.x track stays on panduck v0.7.0, which has neither `match := 'glob'` nor
  the `blocks` variants.
* **panduck 0.15.0 or newer.** Format detection without `-f`, and `-x` / `-E table:N`
  table reads, call panduck functions that arrived in 0.15.0. On an older panduck
  they exit 2 with a line that says to run `duckeye --update`.
* **`http_client` from Query.Farm** for `-F` and `-R`. `duckeye --init` installs it. The requests, and a `DUCKEYE_LLM_KEY` or `DUCKEYE_API_KEY`, go through DuckDB, not curl. The key goes to DuckDB on stdin, so it stays off `ps`. A key sent over `http://` to a host that is not loopback prints a warning and is still sent.
* **`-f log`** needs `duck_hunt`, which `duckeye --init` and `duckeye --update` install.
  It needs no panduck. Without duck_hunt it exits 2 with a line that says to run
  `duckeye --update`.
  `-f transcript` needs no panduck. It needs the `quackie_stack` extension. Install it with
  `INSTALL quackie_stack FROM community`.
* **Pandoc** is not needed. `.rst`, `.docx`, `.epub`, `.odt`, `.tex`, `.org`, `.ipynb`, `.rtf`, `.textile` and `.mediawiki` read through the `panduck` extension.

---

## Quick Install

### One-line Install (via `curl`)

```bash
curl -fsSL https://raw.githubusercontent.com/teaguesterling/duckeye/main/install.sh | bash
```

### Local Checkout

```bash
git clone https://github.com/teaguesterling/duckeye.git
cd duckeye
./install.sh
```

By default, `install.sh`:

1. Installs or symlinks `duckeye` into `~/.local/bin/duckeye`.
2. Creates convenient command aliases:
   - `de` &rarr; short alias for `duckeye`
   - `dep` &rarr; automatically pages output through `$DUCKEYE_PAGER` (`less -R`)
   - `der` &rarr; forces raw data / tabular AST output mode
3. Runs `duckeye --init` to install all official and community DuckDB extensions.
4. Automatically detects AI coding harnesses (`~/.gemini/config`, `~/.claude`, `~/.config/opencode`) and installs the `duckeye` agent skill.

---

## Installer Options

```bash
# Install globally (requires sudo)
./install.sh --global

# Skip creating de, dep, and der aliases
./install.sh --no-aliases

# Skip installing the binary (skills only)
./install.sh --no-bin

# Install skills for specific harnesses
./install.sh --agy --claude --no-opencode

# Skip running duckeye --init after installation
./install.sh --no-init

# Uninstall duckeye binary, aliases, and agent skills
./install.sh --uninstall
```

---

## Manual Installation

If you prefer to install manually:

```bash
# 1. Symlink binary
ln -sf "$PWD/duckeye" ~/.local/bin/duckeye

# 2. Install required DuckDB extensions
duckeye --init
```

---

## Extension Initialization & Updates

### Initializing Extensions
Running `duckeye --init` installs:

* **Official extensions** (`DUCKEYE_OFFICIAL`): `http`, `aws`, `excel`
* **Community extensions** (`DUCKEYE_COMMUNITY`): `duck_block_utils`, `markdown`, `webbed`, `zim`, `pdf`, `yaml`, `toml`, `read_lines`, `duck_tails`, `zipfs`, `sitting_duck`, `panduck`, `dmb`, `duck_hunt`
* **Query.Farm extensions** (`DUCKEYE_QUERYFARM`): `textplot`, `http_client`

`--init` prints one line for each extension. On DuckDB v2.0.1 the community registry has no
`toml` build, so `--init` reports it as unavailable and `.toml` files do not read. `--init`
also reports `quackie_stack` as not installed, because it does not install it. Run
`INSTALL quackie_stack FROM community`.

```console
$ duckeye --init
http                 core       installed
…
toml                 community  UNAVAILABLE for this DuckDB version — .toml will not read
…
duck_hunt            community  installed
textplot             query_farm installed
http_client          query_farm installed
quackie_stack        -          not installed: INSTALL quackie_stack FROM community; -f transcript needs it
…
```

### Query.Farm extensions

`textplot` and `http_client` come from Query.Farm's own repository, a third-party source.
`textplot` draws the `-Z` sparklines. `http_client` sends the `-F` and `-R` requests.
duckeye always sets `QUERY_FARM_TELEMETRY_OPT_OUT=1`, so these extensions do not contact
Query.Farm when they load.

To decline Query.Farm, set the variable to empty before `--init`:

```bash
DUCKEYE_QUERYFARM= duckeye --init
```

Without these extensions, `-Z` has no sparklines, and `-F` and `-R` do not work.
`DUCKEYE_QUERYFARM_URL` sets the repository prefix
(default: `https://duckdb-extensions.query.farm`).

### Updating Extensions & Script
Keep DuckDB extensions, `duckeye`, and AI skills updated with:

```bash
duckeye --update
```

`--update` does these steps:

1. It runs DuckDB's `UPDATE EXTENSIONS;`.
2. If `duckeye` is in a git checkout, it runs `git pull --ff-only` there, then `install.sh --no-init`.
   Otherwise it downloads the latest `duckeye` and `install.sh` from GitHub.
3. It runs `duckeye --init`.
