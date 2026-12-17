# How to work with code

A source file in a language that sitting_duck reads gets the `ast` model. The examples
use `src/server.py` (a `WidgetStore` class and a `serve` function) and `src/client.go`.

## Find a definition

```sh
cat src/.@/server.py/outline.tsv
```

```text
file	kind	level	name	start	end	lines	words_incl_subsections	unit
server.py	variable	1	log	4	4	1		ast/var/log
server.py	variable	1	DEFAULT_TIMEOUT	5	5	1		ast/var/DEFAULT_TIMEOUT
server.py	class	1	WidgetStore	8	21	14		ast/type/WidgetStore
server.py	method	2	WidgetStore.__init__	11	12	2		ast/fn/WidgetStore.__init__
server.py	method	2	WidgetStore.add	14	18	5		ast/fn/WidgetStore.add
server.py	method	2	WidgetStore.get	20	21	2		ast/fn/WidgetStore.get
server.py	function	1	serve	24	28	5		ast/fn/serve
```

Methods carry their type: `WidgetStore.add`. In Go, the receiver gives the type:
`Client.Get`.

## Read a function, a type or a variable

```sh
cat src/.@/server.py/ast/fn/WidgetStore.add     # with the file's own line numbers
cat src/.@/server.py/ast/fn/serve.py            # bare code, no line numbers
cat src/.@/server.py/ast/add.py                 # short form, any kind
cat src/.@/client.go/ast/type/Client
```

```text
# Client: type, lines 9-12, 2 fields: Base, Timeout
     9	type Client struct {
    10		Base    string
    11		Timeout time.Duration
    12	}
```

The first line of a type view counts and names the fields, so you do not have to count
them.

Imports are in `ast/imports.tsv`.

## Search one file

```sh
src/.@/server.py/bin/search items
```

```text
ast/fn/WidgetStore.__init__ L12 (unit L11-12):
12	        self.items = {}

ast/fn/WidgetStore.add L16 (unit L14-18):
16	        if key in self.items:
```

The other matches follow in the same form. To get one row per matching function:

```sh
src/.@/server.py/bin/search -f units -k fn items
```

## Select by structure

`bin/select` takes a duckeye CSS selector:

```sh
src/.@/server.py/bin/select '.fn#serve'
```

```text
▍ serve(store, port)

┃ python
┃     24	def serve(store, port=None):
┃     25	    """Start the server."""
┃     26	    port = port or int(os.environ.get("WIDGET_PORT", "8080"))
┃     27	    log.info("listening on %s with timeout %s", port, DEFAULT_TIMEOUT)
┃     28	    return port
```

## Every file in a folder

```sh
cat .@/src/.@/outline.tsv                      # every definition under src
cat '.@/src/.@/dynamic/text:timeout/hits'      # search all files under src
ls .@/src/                                     # the companions of the files in src
```

## Query with SQL

`bin/duckdb` needs a [one-time setup](troubleshooting.md#duckdb-setup-for-bin-verbs).
It gives the views `ast`, `outline`, `fn`, `type`, `var` and `mod`.

```sh
src/.@/server.py/bin/duckdb -c "SELECT name, lines FROM fn WHERE name LIKE '%add%'"
```

```text
│      name       │ lines │
│     varchar     │ int64 │
├─────────────────┼───────┤
│ WidgetStore.add │     5 │
```
