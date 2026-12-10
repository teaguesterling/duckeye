import random, json, csv, datetime, openpyxl
random.seed(11)
D='/tmp/dt'
# inventory.tsv with a slash in a column name
skus=[f"SKU-{i:03d}" for i in range(1,41)]
with open(f'{D}/inventory.tsv','w') as f:
    f.write("sku\titem\twarehouse\ton_hand\tunits/case\treorder_at\n")
    for i,s in enumerate(skus):
        item=random.choice(["bolt","nut","washer","bracket","hinge","spring"])+f" {random.choice(['M4','M6','M8','S','L'])}"
        wh=random.choice(["Reno","Austin","Leeds"])
        oh=random.randint(0,900); upc=random.choice([6,12,24,50,100]); ro=random.randint(50,300)
        if s=="SKU-027": item="gasket XL"; upc=144; oh=40; ro=120; wh="Leeds"
        f.write(f"{s}\t{item}\t{wh}\t{oh}\t{upc}\t{ro}\n")
# suppliers.csv in Latin-1
rows=[("S01","Acme Fasteners","Reno","US"),("S02","Bauer Teile GmbH","München","DE"),("S03","Lindqvist AB","Göteborg","SE"),
      ("S04","Huber & Söhne","Zürich","CH"),("S05","Ferro Ibérica","Málaga","ES"),("S06","Northwind","Leeds","GB")]
with open(f'{D}/suppliers.csv','w',encoding='latin-1',newline='') as f:
    w=csv.writer(f); w.writerow(["supplier_id","name","city","country"]); w.writerows(rows)
# users.json nested
cities=["Berlin","Austin","Lisbon","Osaka","Toronto","Leeds"]
users=[]
for i in range(1,26):
    c=random.choice(cities)
    if i==17: c="Lisbon"
    elif c=="Lisbon": c="Toronto"
    users.append({"id":i,"name":f"user{i:02d}","address":{"city":c,"zip":f"{random.randint(10000,99999)}"},
                  "tags":random.sample(["beta","admin","trial","vip","churn-risk"],k=random.randint(0,2)),"active":random.random()>0.2})
users[16]["name"]="mara.silva"; users[16]["tags"]=["vip","beta"]
json.dump(users,open(f'{D}/users.json','w'),indent=2)
# logs.jsonl nested http
paths=["/api/orders","/api/users","/health","/api/search","/login"]
t0=datetime.datetime(2026,12,1,8,0,0)
with open(f'{D}/logs.jsonl','w') as f:
    for i in range(300):
        p=random.choice(paths); st=random.choices([200,404,500,503],[85,6,3,6])[0]
        if p=="/api/search" and random.random()<0.25: st=503
        f.write(json.dumps({"ts":(t0+datetime.timedelta(seconds=37*i)).isoformat(),"level":"error" if st>=500 else "info",
            "http":{"method":"GET" if p!="/login" else "POST","path":p,"status":st,"ms":random.randint(3,900)}})+"\n")
# config.yaml
open(f'{D}/config.yaml','w').write("""app: shop
version: 3.2.1
services:
  - name: web
    port: 8080
    replicas: 3
    env: {LOG_LEVEL: info}
  - name: api
    port: 9000
    replicas: 4
    env: {LOG_LEVEL: debug, CACHE: redis}
  - name: auth
    port: 8443
    replicas: 2
    env: {LOG_LEVEL: warn, TLS: "on"}
  - name: worker
    port: 9100
    replicas: 6
    env: {LOG_LEVEL: info}
database:
  host: db.internal
  pool: 20
""")
# budget.xlsx two sheets, formula totals (no cached values)
wb=openpyxl.Workbook(); ws=wb.active; ws.title="Q1"
depts=["Sales","Support","R&D","Ops","Marketing"]
data={"Q1":[(120,118),(80,85),(200,190),(60,61),(90,99)],"Q2":[(125,121),(80,79),(210,236),(60,58),(95,104)]}
for k,sheet in enumerate(["Q1","Q2"]):
    s=ws if k==0 else wb.create_sheet(sheet)
    s.append(["dept","budget_k","actual_k"])
    for d,(b,a) in zip(depts,data[sheet]): s.append([d,b,a])
    s.append(["Total","=SUM(B2:B6)","=SUM(C2:C6)"])
wb.save(f'{D}/budget.xlsx')
# events.parquet was made with DuckDB:
# COPY (SELECT TIMESTAMP '2026-11-01' + to_seconds(range*613) AS ts, (range*7919)%40+1 AS user_id,
#   ['view','click','purchase','signup'][(range*31)%4+1] AS event, (range*104729)%5000 AS duration_ms,
#   ['US','DE','FR','JP','DE','BR'][(range*13)%6+1] AS country FROM range(500)) TO 'events.parquet' (FORMAT parquet)
# sales.csv came from an earlier script (random.seed(7)); it is copied into bench/round11/data/.
