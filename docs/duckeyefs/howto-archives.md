# How to work with archives

duckeyefs has **no archive model**. A `.zip` file has no views of its members.

DOCX, ODT and EPUB files are zip files inside, but duckeyefs reads them as documents. See
[How to work with documents](howto-documents.md#docx-odt-epub-and-rst).

## What you get for a `.zip`

```sh
cat data/.@/docs.zip/README.md
```

```text
# .@/docs.zip/

duckeye has no default model for `docs.zip`. Read it as one under `as/`:
```

The list of `as/` paths follows. None of them reads the members of a zip file.

## List the members with the CLI

The `duckeye` CLI reads archives, and duckeyefs does not replace it here:

```sh
duckeye data/docs.zip
```

```text
{"file_name":"docs/","file_size":"0","is_directory":true,"is_encrypted":false}
{"file_name":"docs/guide.docx","file_size":"10583","is_directory":false,"is_encrypted":false}
{"file_name":"docs/api.md","file_size":"128","is_directory":false,"is_encrypted":false}
{"file_name":"docs/guide.md","file_size":"521","is_directory":false,"is_encrypted":false}
```

To read the members as views, unpack the archive into a new, empty folder and mount that
folder.

For ZIM archives, see [ZIM archives](../zim_archives.md).
