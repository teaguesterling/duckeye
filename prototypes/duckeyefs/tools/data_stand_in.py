"""Stand-in readers for the duckeyefs prototype: this container has no `yaml` or `excel`
DuckDB extension (no network to install them), so the mount converts YAML to JSON Lines and
each XLSX sheet to CSV with Python, then reads them with DuckDB as v0.1.0's read_yaml and
read_xlsx would. Usage: data_stand_in.py yaml|xlsx SOURCE OUTDIR. Prints the files written,
one per line (for xlsx, `SHEET<TAB>PATH`, in workbook order)."""
import contextlib, csv, datetime, json, os, sys

kind, src, out = sys.argv[1], sys.argv[2], sys.argv[3]
os.makedirs(out, exist_ok=True)

@contextlib.contextmanager
def atomic(p, **kw):
    """Write to a file of our own, then rename it over `p`: a reader of the same file at the
    same time sees the old or the new whole file, never half of one."""
    tmp = f"{p}.tmp{os.getpid()}"
    try:
        with open(tmp, "w", encoding="utf-8", **kw) as f:
            yield f
        os.replace(tmp, p)
    finally:
        if os.path.exists(tmp):
            os.remove(tmp)

def plain(v):
    if isinstance(v, (datetime.date, datetime.datetime, datetime.time)):
        return v.isoformat()
    return str(v)

if kind == "yaml":
    import yaml
    with open(src, encoding="utf-8") as f:
        docs = [d for d in yaml.safe_load_all(f) if d is not None]
    rows = []
    for d in docs:
        rows.extend(d if isinstance(d, list) else [d])
    p = os.path.join(out, "rows.jsonl")
    with atomic(p) as f:
        for r in rows:
            f.write(json.dumps(r if isinstance(r, dict) else {"value": r}, default=plain) + "\n")
    print(p)
elif kind == "xlsx":
    import openpyxl
    wb = openpyxl.load_workbook(src, read_only=True, data_only=True)
    for i, ws in enumerate(wb.worksheets):
        p = os.path.join(out, f"sheet{i}.csv")
        with atomic(p, newline="") as f:
            w = csv.writer(f)
            for row in ws.iter_rows(values_only=True):
                if all(c is None for c in row):
                    continue
                w.writerow(["" if c is None else plain(c) for c in row])
        print(f"{ws.title}\t{p}")
else:
    sys.exit(f"unknown kind {kind}")
