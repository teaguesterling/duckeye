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

* **Official Extensions**: `http`, `aws`, `excel`
* **Community Extensions**: `duck_block_utils`, `markdown`, `webbed`, `zim`, `pdf`, `sitting_duck`, `panduck`, `yaml`, `toml`, `read_lines`, `duck_tails`, `zipfs`, `textplot`

### Updating Extensions & Script
Keep DuckDB extensions, `duckeye`, and AI skills updated with:

```bash
duckeye --update
```

This runs DuckDB's `UPDATE EXTENSIONS;`, verifies that all required extensions are installed, and pulls the latest `duckeye` updates.
