import base64, json, sys, time, urllib.request, urllib.error

path, url, user = sys.argv[1], sys.argv[2], sys.argv[3]
with open(path, "rb") as f:
    b64 = base64.b64encode(f.read()).decode()
payload = {"image": f"data:image/png;base64,{b64}"}
req = urllib.request.Request(url, data=json.dumps(payload).encode(),
    headers={"Content-Type": "application/json", "X-Phone-Number": user,
             "X-Available-Minutes": "30", "X-Energy": "medium"})
t0 = time.time()
try:
    with urllib.request.urlopen(req, timeout=900) as r:
        body = json.loads(r.read())
        print(f"[{time.time()-t0:.1f}s] HTTP {r.status}")
        print(json.dumps(body, indent=2)[:3000])
except urllib.error.HTTPError as e:
    print(f"[{time.time()-t0:.1f}s] HTTP {e.code}: {e.read().decode()[:600]}")
