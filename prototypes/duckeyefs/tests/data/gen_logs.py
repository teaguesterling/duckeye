import random, datetime
random.seed(11)
srcs=['api','db','auth','cache','worker','queue']
base={'api':(0.05,0.08),'db':(0.06,0.05),'auth':(0.04,0.04),'cache':(0.03,0.03),'worker':(0.05,0.06),'queue':(0.04,0.07)}
msgs={'INFO':['request served in {n} ms','job {n} done','connected to node {n}','retry policy set to WARN threshold {n}','cache warmed, {n} keys'],
'DEBUG':['tick {n}','span {n} closed','ERROR budget at {n}%'],
'WARN':['slow query {n} ms','retrying job {n}','pool near limit ({n})'],
'ERROR':['request {n} failed','deadlock on txn {n}','token check failed for {n}','job {n} crashed']}
for d in range(1,13):
    day=datetime.date(2026,11,d)
    t=datetime.datetime(2026,11,d,6,0,0)
    lines=[]
    bad = (d==7)  # an incident day
    while t.hour<22:
        t+=datetime.timedelta(seconds=random.randint(4,22))
        s=random.choice(srcs)
        w,e=base[s]
        if bad and s=='db': e*=4
        if d in (3,10) and s=='queue': e*=2.5
        r=random.random()
        lv='ERROR' if r<e else 'WARN' if r<e+w else 'DEBUG' if r<e+w+0.22 else 'INFO'
        m=random.choice(msgs[lv]).format(n=random.randint(1,9999))
        lines.append(f"{t.isoformat()}Z {lv} {s}: {m}")
        if lv=='ERROR' and random.random()<0.5:
            lines.append(f"    at {s}.handler (src/{s}.rs:{random.randint(10,400)})")
            if random.random()<0.4: lines.append("    Caused by: ERROR 1205 lock wait timeout exceeded")
    open(f'/tmp/many/app-{day.isoformat()}.log','w').write('\n'.join(lines)+'\n')
