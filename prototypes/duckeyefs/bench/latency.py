#!/usr/bin/env python3
"""Time duckeyefs as an agent uses it: ls and cat on a private mount.

  latency.py BINARY SOURCE OUT.tsv [--corpus NAME] [--commit SHA] [--layout main|dir]
             [--run N] [--ops a,b,c] [--cold-max 20] [--warm-n 10]
  latency.py --summary OUT.tsv [OUT.tsv ...]
  latency.py --compare BASE_BIN HEAD_BIN REPO OUT.tsv [--runs 7] [--factor 1.5] [--floor-ms 50]
             [--base-cli PATH] [--head-cli PATH]

One TSV row per sample. States (the kernel page cache of the source is warm in all):
  cold     fresh process, empty cache folder, first op on that path
  warm     the same op again, --warm-n times, in the same process
  restart  fresh process, the cache folder from the cold run kept
Each op group gets its own fresh process, so a cold sample is never made warm by an
earlier op on the same path. Ops run as `ls` and `cat` child processes (spawn included).
--compare is the CI check. It copies a corpus out of REPO, then runs BASE and HEAD in turn
(order swapped each round), a fresh process and cache each time. It exits 1 if a head median is
over the base median by both the factor and the floor, or if any sample fails. The table goes to
stdout and to $GITHUB_STEP_SUMMARY.
Python standard library only. It never touches a real runtime or state folder: the mount,
XDG_RUNTIME_DIR, XDG_STATE_HOME, XDG_CACHE_HOME and TMPDIR are all private.
--layout dir: folder views are at .@/DIR/.@/ (as in PR 106); main: at .@/DIR/.
"""
import argparse, collections, os, random, re, shutil, signal, subprocess, sys, tempfile, time

COLS = "corpus commit run op path src_bytes state seq ms out_bytes rc note".split()
TIMEOUT = 120
DOC = (".md", ".markdown", ".rst", ".docx", ".odt", ".epub")
AST = (".py", ".rs", ".js", ".ts", ".go", ".c", ".h", ".cpp", ".java", ".rb", ".sh")
DATA = (".csv", ".tsv", ".parquet", ".json", ".jsonl", ".yaml", ".yml", ".xlsx")


def now():
    return time.perf_counter()


class Mount:
    def __init__(self, binary, src, work, cache_dir, extra_env=None):
        self.src, self.work = src, work
        self.mnt = os.path.join(work, "mnt")
        os.makedirs(self.mnt, exist_ok=True)
        self.env = dict(os.environ)
        self.env.update(
            XDG_RUNTIME_DIR=os.path.join(work, "run"), XDG_STATE_HOME=os.path.join(work, "state"),
            XDG_CACHE_HOME=os.path.join(work, "xdgcache"), TMPDIR=cache_dir)
        self.env.update(extra_env or {})
        for k in ("XDG_RUNTIME_DIR", "XDG_STATE_HOME", "XDG_CACHE_HOME", "TMPDIR"):
            os.makedirs(self.env[k], exist_ok=True)
        os.chmod(self.env["XDG_RUNTIME_DIR"], 0o700)
        self.binary = binary
        self.p = None
        self.errlog = os.environ.get("LATENCY_ERRLOG", os.devnull)

    def start(self):
        """Return ms from spawn until the mount answers `ls`."""
        t = now()
        self.p = subprocess.Popen([self.binary, "--foreground", self.src, self.mnt], env=self.env,
                                  stdout=subprocess.DEVNULL, stderr=open(os.path.join(self.work, "server.err"), "ab"))
        while now() - t < TIMEOUT:
            if self.p.poll() is not None:
                return None
            if os.path.ismount(self.mnt):
                try:
                    os.listdir(self.mnt)
                    return (now() - t) * 1000
                except OSError:
                    pass
            time.sleep(0.005)
        return None

    def stop(self):
        if self.p and self.p.poll() is None:
            self.p.send_signal(signal.SIGTERM)
            try:
                self.p.wait(10)
            except subprocess.TimeoutExpired:
                self.p.kill()
                self.p.wait()
        try:
            e = open(os.path.join(self.work, "server.err"), "rb").read()[-1500:]
            if e:
                open(self.errlog, "ab").write(b"## " + self.work.encode() + b"\n" + e + b"\n")
        except OSError:
            pass
        for cmd in (["fusermount3", "-u", self.mnt], ["fusermount3", "-uz", self.mnt]):
            if subprocess.run(cmd, capture_output=True).returncode == 0:
                break


def run(cmd, timeout=TIMEOUT):
    """(ms, out_bytes, rc, note) for one child process."""
    t = now()
    try:
        r = subprocess.run(cmd, capture_output=True, timeout=timeout)
        ms = (now() - t) * 1000
        n = len(r.stdout)
        note = ""
        if r.returncode:
            note = "err:" + r.stderr.decode("utf8", "replace").strip().splitlines()[-1][-80:] if r.stderr.strip() else "err"
        elif n == 0:
            note = "empty"
        elif r.stdout[:200].lstrip().lower().startswith((b"error", b"# error", b"cannot", b"could not")):
            note = "errview"
        return ms, n, r.returncode, note
    except subprocess.TimeoutExpired:
        return (now() - t) * 1000, 0, 124, "timeout"


class Rec:
    def __init__(self, out, corpus, commit, runid):
        self.f = open(out, "a")
        if self.f.tell() == 0:
            self.f.write("\t".join(COLS) + "\n")
        self.base = (corpus, commit, runid)

    def row(self, op, path, src_bytes, state, seq, ms, nb, rc, note=""):
        self.f.write("\t".join(map(str, (*self.base, op, path, src_bytes, state, seq, f"{ms:.2f}", nb, rc, note))) + "\n")
        self.f.flush()


# ---- choosing paths -------------------------------------------------------------------
def walk(src):
    out = []
    for d, ds, fs in os.walk(src):
        ds[:] = sorted(x for x in ds if x not in (".git", ".@"))
        for f in sorted(fs):
            if not f.startswith("."):
                p = os.path.join(d, f)
                out.append(os.path.relpath(p, src))
    return out


def pick(items, n):
    if len(items) <= n:
        return list(items)
    step = len(items) / n
    return [items[int(i * step)] for i in range(n)]


def slug(t):
    return re.sub(r"[^a-z0-9]+", "-", t.lower()).strip("-")


def first_heading(path):
    try:
        for line in open(path, errors="replace"):
            m = re.match(r"#{1,6}\s+(.+?)\s*#*$", line)
            if m:
                return slug(m.group(1))
    except OSError:
        pass
    return None


def first_def(path):
    try:
        for line in open(path, errors="replace"):
            m = re.match(r"\s*(?:pub\s+)?(?:async\s+)?(?:def|fn|function)\s+([A-Za-z_]\w*)", line)
            if m and m.group(1) not in ("main", "new"):
                return m.group(1)
    except OSError:
        pass
    return None


def word_of(path, k=10):
    try:
        ws = re.findall(r"[A-Za-z]{6,}", open(path, errors="replace").read(200000))
        return ws[min(k, len(ws) - 1)].lower() if ws else None
    except OSError:
        return None


def dirs_of(src):
    """top-level folders with file counts (recursive)."""
    out = []
    for d in sorted(os.listdir(src)):
        p = os.path.join(src, d)
        if os.path.isdir(p) and not d.startswith("."):
            n = sum(len(fs) for _, _, fs in os.walk(p))
            out.append((n, d))
    return out


def plan(src, mnt, layout, cold_max):
    files = walk(src)
    docs = [f for f in files if f.endswith(DOC)]
    code = [f for f in files if f.endswith(AST)]
    data = [f for f in files if f.endswith(DATA)]
    logs = [f for f in files if f.endswith(".log")]
    anyf = pick(files, cold_max)
    size = lambda f: os.path.getsize(os.path.join(src, f))
    comp = lambda f: f"{mnt}/{os.path.dirname(f) + '/' if os.path.dirname(f) else ''}.@/{os.path.basename(f)}"
    ops = []  # (op, [(path, src_bytes, kind)])
    ops.append(("ls-root", [(mnt, 0, "dir")]))
    ops.append(("ls-dot", [(f"{mnt}/.@", 0, "dir")]))
    ops.append(("ls-file", [(comp(f) + "/", size(f), "dir") for f in anyf]))
    ops.append(("readme", [(comp(f) + "/README.md", size(f), "file") for f in anyf]))
    ops.append(("outline", [(comp(f) + "/outline.tsv", size(f), "file") for f in anyf]))
    sec = []
    for f in pick(docs, cold_max):
        h = first_heading(os.path.join(src, f))
        if h:
            sec.append((comp(f) + f"/doc/sec/{h}.md", size(f), "file"))
    ops.append(("section", sec))
    unit = []
    for f in pick(code, cold_max):
        n = first_def(os.path.join(src, f))
        if n:
            unit.append((comp(f) + f"/ast/fn/{n}", size(f), "file"))
    ops.append(("unit", unit))
    ops.append(("schema", [(comp(f) + "/data/schema.tsv", size(f), "file") for f in pick(data, cold_max)]))
    ops.append(("log", [(comp(f) + "/log.tsv", size(f), "file") for f in pick(logs, cold_max)]))
    # folders
    ds = dirs_of(src)
    sel_dirs = []
    if ds:
        small = [d for d in ds if d[0] >= 3]
        if small:
            sel_dirs.append(("small", min(small)[1], min(small)[0]))
        sel_dirs.append(("largest", max(ds)[1], max(ds)[0]))
    fv = lambda d: f"{mnt}/.@/{d}/" + (".@/" if layout == "dir" else "")
    dls, dol, ddyn = [], [], []
    for tag, d, n in sel_dirs:
        dls.append((f"{mnt}/.@/{d}/", n, "dir"))
        dol.append((fv(d) + "outline.tsv", n, "file"))
        w = None
        for f in sorted(walk(os.path.join(src, d))):
            w = word_of(os.path.join(src, d, f))
            if w:
                break
        if w:
            ddyn.append((fv(d) + f"dynamic/text:{w}/hits", n, "file"))
    dls.append((f"{mnt}/.@/.@/", len(files), "dir"))
    dol.append((f"{mnt}/.@/.@/outline.tsv", len(files), "file"))
    ops.append(("dir-ls", dls))
    ops.append(("dir-outline", dol))
    dyn = []
    for f in pick(files, 5):
        w = word_of(os.path.join(src, f))
        if w:
            dyn.append((comp(f) + f"/dynamic/text:{w}/hits", size(f), "file"))
    ops.append(("dynamic-file", dyn))
    ops.append(("dynamic-dir", ddyn))
    sel = []
    for f in pick(code, 5):
        sel.append((comp(f) + "/dynamic/sel:function_definition/hits" if f.endswith(".py") else comp(f) + "/dynamic/sel:.function/hits", size(f), "file"))
    ops.append(("sel", sel))
    w = next((w for w in (word_of(os.path.join(src, f)) for f in files[:30]) if w), "error")
    ops.append(("find", [(mnt, len(files), "find")]))
    ops.append(("grep", [(mnt, len(files), f"grep:{w}")]))
    ops.append(("find-src", [(src, len(files), "find")]))
    ops.append(("grep-src", [(src, len(files), f"grep:{w}")]))
    return ops


def cmd_for(kind, path):
    if kind == "dir":
        return ["ls", "-1", path]
    if kind == "find":
        return ["find", path]
    if kind.startswith("grep:"):
        return ["grep", "-r", kind[5:], path]
    return ["cat", path]


# ---- main -----------------------------------------------------------------------------
def readings(path):
    with open(path, "a") as f:
        f.write(f"## {time.strftime('%F %T')}\n")
        for cmd in (["uptime"], ["squeue", "-o", "%i %P %T %C %j"]):
            try:
                f.write(subprocess.run(cmd, capture_output=True, text=True, timeout=20).stdout)
            except Exception as e:
                f.write(f"{cmd[0]}: {e}\n")
        for n in ("cpu", "io", "memory"):
            f.write(f"{n}: {open('/proc/pressure/' + n).read().splitlines()[0]}\n")


def measure(a):
    out = a.out
    readings(out + ".load")
    rec = Rec(out, a.corpus, a.commit, a.run)
    base = tempfile.mkdtemp(prefix="latency-", dir=os.environ.get("TMPDIR"))
    try:
        # plan needs the mount path only as a string
        probe = os.path.join(base, "probe", "mnt")
        ops = plan(a.src, probe, a.layout, a.cold_max)
        want = set(a.ops.split(",")) if a.ops else None
        for op, items in ops:
            if (want and op not in want) or not items:
                continue
            work = os.path.join(base, op)
            cache = os.path.join(work, "cache")  # TMPDIR of the server: cache_dir() lives here
            m = Mount(a.binary, a.src, work, cache)
            warm_n = 3 if op.startswith(("find", "grep")) else a.warm_n
            for state in ("cold", "restart"):
                ms = m.start()
                rec.row("start", "", 0, state, 0, ms or 0, 0, 0 if ms else 1, "" if ms else "no-mount")
                if ms is None:
                    m.stop()
                    break
                for seq, (p, sb, kind) in enumerate(items):
                    p = p.replace(probe, m.mnt)
                    ms_, nb, rc, note = run(cmd_for(kind, p))
                    rec.row(op, os.path.relpath(p, m.mnt) if p.startswith(m.mnt) else "(source)/" + os.path.relpath(p, a.src), sb, state, seq, ms_, nb, rc, note)
                    if state == "cold":
                        for _ in range(warm_n):
                            ms_, nb, rc, note = run(cmd_for(kind, p))
                            rec.row(op, os.path.relpath(p, m.mnt) if p.startswith(m.mnt) else "(source)/" + os.path.relpath(p, a.src), sb, "warm", seq, ms_, nb, rc, note)
                m.stop()
    finally:
        for d in (base,):
            shutil.rmtree(d, ignore_errors=True)
    readings(out + ".load")


def contention(a):
    """ls .@/, a warm README read and a cold README read, while a folder outline builds elsewhere."""
    readings(a.out + ".load")
    rec = Rec(a.out, a.corpus, a.commit, a.run)
    base = tempfile.mkdtemp(prefix="latency-", dir=os.environ.get("TMPDIR"))
    try:
        m = Mount(a.binary, a.src, os.path.join(base, "c"), os.path.join(base, "c", "cache"))
        if m.start() is None:
            return
        files = [f for f in walk(a.src) if f.endswith(DOC + AST)]
        comp = lambda f: f"{m.mnt}/{os.path.dirname(f) + '/' if os.path.dirname(f) else ''}.@/{os.path.basename(f)}"
        ds = dirs_of(a.src)
        big = max(ds)[1] if ds else None
        outside = [f for f in files if not big or not f.startswith(big + "/")]
        if len(outside) < 12 or not big:
            m.stop()
            return
        warm_f, cold_fs = outside[0], outside[1:12]
        run(["cat", comp(warm_f) + "/README.md"])
        target = f"{m.mnt}/.@/{big}/" + (".@/" if a.layout == "dir" else "") + "outline.tsv"
        for state in ("alone", "during-build"):
            bg = None
            if state == "during-build":
                bg = subprocess.Popen(["cat", target], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                time.sleep(0.3)
            i = 0
            while (state == "alone" and i < 10) or (state == "during-build" and bg.poll() is None and i < 200):
                for op, cmd in (("ls-dot", ["ls", "-1", f"{m.mnt}/.@"]), ("readme", ["cat", comp(warm_f) + "/README.md"])):
                    ms, nb, rc, note = run(cmd)
                    rec.row(op, "", 0, "contend-" + state, i, ms, nb, rc, note)
                i += 1
            if state == "alone":
                for j, f in enumerate(cold_fs[:5]):
                    ms, nb, rc, note = run(["cat", comp(f) + "/README.md"])
                    rec.row("readme-cold", f, 0, "contend-alone", j, ms, nb, rc, note)
            else:
                for j, f in enumerate(cold_fs[5:]):
                    ms, nb, rc, note = run(["cat", comp(f) + "/README.md"])
                    rec.row("readme-cold", f, 0, "contend-during-build", j, ms, nb, rc, note)
                t = now()
                bg.wait()
                rec.row("outline-build", big, 0, "contend-during-build", 0, (now() - t) * 1000, 0, bg.returncode, "remaining-after-probes")
        m.stop()
    finally:
        shutil.rmtree(base, ignore_errors=True)
    readings(a.out + ".load")


def pct(v, p):
    v = sorted(v)
    return v[min(len(v) - 1, int(p * len(v)))]


def summary(files):
    g = collections.defaultdict(list)
    allm = collections.defaultdict(list)
    errs = collections.Counter()
    for fn in files:
        with open(fn) as f:
            hdr = f.readline().rstrip("\n").split("\t")
            for line in f:
                r = dict(zip(hdr, line.rstrip("\n").split("\t")))
                k = (r["corpus"], r["op"], r["state"])
                if r["rc"] != "0" or r["note"]:
                    errs[k] += 1
                    allm[k].append(float(r["ms"]))
                else:
                    g[k].append(float(r["ms"]))
                    allm[k].append(float(r["ms"]))
    print("corpus\top\tstate\tn\tp50_ms\tp95_ms\tmax_ms\tbad")
    # p50 and p95 are over good rows only (rc 0, not empty, not an error view); max is over all rows
    for k in sorted(allm):
        v = g[k]
        p50 = f"{pct(v, .5):.1f}" if v else "-"
        p95 = f"{pct(v, .95):.1f}" if len(v) >= 20 else "n<20"
        print("\t".join((*k, str(len(allm[k])), p50, p95, f"{max(allm[k]):.1f}", str(errs[k]))))


# ---- compare base and head (the CI check) ---------------------------------------------
def make_corpus(repo, dest):
    """Copy files of the repo into dest, plus `small/`, a folder of three documents."""
    skip = shutil.ignore_patterns("target", "__pycache__", ".*")
    for d in ("docs", "prototypes/duckeyefs/src", "prototypes/duckeyefs/tests", "prototypes/duckeyefs/bench"):
        shutil.copytree(os.path.join(repo, d), os.path.join(dest, d), ignore=skip)
    os.makedirs(os.path.join(dest, "small"))
    for f in pick(sorted(x for x in os.listdir(os.path.join(dest, "docs/duckeyefs")) if x.endswith(".md")), 3):
        shutil.copy(os.path.join(dest, "docs/duckeyefs", f), os.path.join(dest, "small", f))


def compare_plan(src):
    """(first_path, [(op, kind, [path relative to the mount])]). No file is used by two ops,
    so each first read of a path is cold."""
    comp = lambda f: f"{os.path.dirname(f)}/.@/{os.path.basename(f)}"
    # duckeyefs cuts a long section key, so only documents with a short first heading are used
    docs = [f for f in walk(src) if f.endswith(".md") and not f.startswith("small/")
            and 0 < len(first_heading(os.path.join(src, f)) or "") <= 40]
    code = [f for f in walk(src) if f.endswith((".py", ".rs")) and first_def(os.path.join(src, f))]  # sel needs a match
    if len(docs) < 13 or not code:
        sys.exit(f"corpus too small: {len(docs)} documents, {len(code)} code files")
    d = pick(docs, 13)
    first, d = d[0], d[1:]
    sel = [comp(f) + "/dynamic/sel:" + ("function_definition" if f.endswith(".py") else ".function") + "/hits" for f in pick(code, 2)]
    return comp(first) + "/README.md", [
        ("ls", "dir", [comp(f) + "/" for f in d[0::4]]),
        ("readme", "file", [comp(f) + "/README.md" for f in d[1::4]]),
        ("outline", "file", [comp(f) + "/outline.tsv" for f in d[2::4]]),
        ("section", "file", [comp(f) + f"/doc/sec/{first_heading(os.path.join(src, f))}.md" for f in d[3::4]]),
        ("folder-outline", "file", [".@/small/.@/outline.tsv"]),
        ("sel", "file", sel),
    ]


def one_side(binary, cli, src, work, first, ops, warm_n):
    """One fresh process. Yields (op, state, path, ms, bytes, rc, note)."""
    m = Mount(binary, src, work, os.path.join(work, "cache"), {"DUCKEYEFS_CLI": cli} if cli else None)
    try:
        ms = m.start()
        yield "start", "cold", "", ms or 0, 0, 0 if ms else 1, "" if ms else "no-mount"
        if ms is None:
            return
        # The first view of a process also pays its one-time set-up, so it is a row of its own.
        yield ("first-view", "cold", first, *run(["cat", f"{m.mnt}/{first}"]))
        for op, kind, paths in ops:
            for p in paths:
                for state in ["cold"] + ["warm"] * warm_n:
                    yield (op, state, p, *run(cmd_for(kind, f"{m.mnt}/{p}")))
    finally:
        m.stop()


def median(v):
    v = sorted(v)
    return (v[(len(v) - 1) // 2] + v[len(v) // 2]) / 2


def judge(times, bad, factor, floor):
    """times: {(op, state): {side: {round: [ms]}}}. Return (markdown table, slow or failed rows)."""
    lines = ["| op | state | base ms | head ms | head/base | result |", "|---|---|---|---|---|---|"]
    failed = []
    for (op, state), sides in times.items():
        # median of the paths in a round, then median of the rounds
        b, h = (median([median(v) for v in sides[s].values()]) if sides.get(s) else None for s in ("base", "head"))
        if b is None or h is None:
            res = "NO DATA"
        elif h > b * factor and h - b > floor:
            res = "SLOWER"
        else:
            res = "ok"
        if (op, state) in bad:
            res = "ERROR: " + bad[op, state]
        if res != "ok":
            failed.append(f"{op} ({state}): {res}")
        fmt = lambda x: "-" if x is None else f"{x:.1f}"
        ratio = f"{h / b:.2f}" if b and h is not None else "-"
        lines.append(f"| {op} | {state} | {fmt(b)} | {fmt(h)} | {ratio} | {res.replace('|', '/')} |")
    return "\n".join(lines), failed


def compare(a):
    base_bin, head_bin, repo, out = (os.path.abspath(x) for x in a.pos)
    sides = {"base": (base_bin, a.base_cli), "head": (head_bin, a.head_cli)}
    times, bad = {}, {}
    work = tempfile.mkdtemp(prefix="latency-", dir=os.environ.get("TMPDIR"))
    rec = {s: Rec(out, s, "", 0) for s in sides}
    done = 0
    try:
        src = os.path.join(work, "src")
        make_corpus(repo, src)
        first, ops = compare_plan(src)
        for r in range(a.runs):
            for side in (("base", "head") if r % 2 == 0 else ("head", "base")):
                d = os.path.join(work, "side")
                for op, state, p, ms, nb, rc, note in one_side(*sides[side], src, d, first, ops, a.warm_n):
                    rec[side].row(op, p, 0, state, r, ms, nb, rc, note)
                    times.setdefault((op, state), {}).setdefault(side, {}).setdefault(r, []).append(ms)
                    if rc or note:
                        bad.setdefault((op, state), f"{side} rc={rc} {note}")
                shutil.rmtree(d, ignore_errors=True)
            done += 1
    finally:
        shutil.rmtree(work, ignore_errors=True)
        table, failed = judge(times, bad, a.factor, a.floor_ms)
        if done < a.runs:
            failed.append(f"only {done} of {a.runs} rounds ran")
        verdict = "FAIL: " + "; ".join(failed) if failed else "PASS"
        text = (f"### duckeyefs timing, base against head\n\n{done} rounds. Fails when head > base x{a.factor} "
                f"and by more than {a.floor_ms:g} ms.\n\n{table}\n\n**{verdict}**\n")
        print(text, flush=True)
        if os.environ.get("GITHUB_STEP_SUMMARY"):
            with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as f:
                f.write(text)
    sys.exit(1 if failed else 0)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("pos", nargs="*")
    ap.add_argument("--summary", action="store_true", help="print n, p50, p95, max per corpus, op and state for the TSV files given")
    ap.add_argument("--corpus", default="x")
    ap.add_argument("--commit", default="")
    ap.add_argument("--layout", choices=("main", "dir"), default="main")
    ap.add_argument("--run", default="1")
    ap.add_argument("--ops", default="")
    ap.add_argument("--cold-max", type=int, default=20)
    ap.add_argument("--warm-n", type=int, default=None)
    ap.add_argument("--contention", action="store_true")
    ap.add_argument("--compare", action="store_true", help="time BASE_BIN against HEAD_BIN; exit 1 on a clear slowdown")
    ap.add_argument("--runs", type=int, default=7, help="--compare: rounds of base and head")
    ap.add_argument("--factor", type=float, default=1.5)
    ap.add_argument("--floor-ms", type=float, default=50)
    ap.add_argument("--base-cli", default="", help="--compare: the duckeye that BASE_BIN runs")
    ap.add_argument("--head-cli", default="")
    a = ap.parse_args()
    if a.summary:
        return summary(a.pos)
    if a.warm_n is None:
        a.warm_n = 3 if a.compare else 10
    if a.compare:
        if len(a.pos) != 4 or a.runs < 1:
            ap.error("need BASE_BIN HEAD_BIN REPO OUT.tsv and --runs of 1 or more")
        return compare(a)
    if len(a.pos) != 3:
        ap.error("need BINARY SOURCE OUT.tsv")
    a.binary, a.src, a.out = (os.path.abspath(x) for x in a.pos)
    (contention if a.contention else measure)(a)


if __name__ == "__main__":
    main()
