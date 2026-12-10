import os, sys, time, statistics, subprocess, glob
mnt, src = sys.argv[1], sys.argv[2]
def ms(f, n=1):
    t=time.perf_counter()
    for _ in range(n): f()
    return (time.perf_counter()-t)*1000/n
files=[p for p in glob.glob(src+'/**/*', recursive=True) if os.path.isfile(p) and p.endswith(('.md', '.rs', '.docx', '.epub')) and '/target/' not in p]
rel=[os.path.relpath(p,src) for p in files]
cold=[]
for r in rel:
    t=ms(lambda: open(f"{mnt}/{r}@/outline.md").read())
    cold.append((t,r,os.path.getsize(f"{src}/{r}")))
cold.sort()
print(f"cold build+read outline: n={len(cold)} median={statistics.median(c[0] for c in cold):.1f}ms max={cold[-1][0]:.1f}ms ({cold[-1][1]}, {cold[-1][2]} bytes) total={sum(c[0] for c in cold):.0f}ms")
for c in cold[-5:]: print(f"   {c[0]:7.1f} ms  {c[2]:7d} B  {c[1]}")
# warm reads of view files, in-process
views=[]
for r in rel:
    d=f"{mnt}/{r}@"
    for sub in ("sections","functions"):
        if os.path.isdir(f"{d}/{sub}"):
            views += [f"{d}/{sub}/{n}" for n in sorted(os.listdir(f"{d}/{sub}"))[:3]]
warm=[]
for v in views:
    open(v).read()
    warm += [ms(lambda: open(v).read()) for _ in range(20)]
warm.sort()
print(f"warm open+read in-process: n={len(warm)} median={statistics.median(warm):.3f}ms p95={warm[int(len(warm)*.95)]:.3f}ms max={warm[-1]:.3f}ms")
real=[ms(lambda: open(f"{src}/{r}", "rb").read()) for r in rel for _ in range(5)]
print(f"real file open+read (source tree): median={statistics.median(real):.3f}ms")
def run(cmd): subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
catw=sorted(ms(lambda: run(["cat", v])) for v in views[:40] for _ in range(5))
catr=sorted(ms(lambda: run(["cat", f"{src}/{r}"])) for r in rel[:40] for _ in range(5))
print(f"warm `cat` process, view file: median={statistics.median(catw):.2f}ms p95={catw[int(len(catw)*.95)]:.2f}ms max={catw[-1]:.2f}ms; `cat` of a real file: median={statistics.median(catr):.2f}ms")
