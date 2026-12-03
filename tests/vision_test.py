import base64, json, sys, time, urllib.request

path, model = sys.argv[1], sys.argv[2]
with open(path, "rb") as f:
    b64 = base64.b64encode(f.read()).decode()
payload = {
    "model": model,
    "messages": [{
        "role": "user",
        "content": [
            {"type": "text", "text": (
                "You are transcribing a photo of a note for a task-capture app. "
                "Transcribe every piece of task-like text in the image verbatim, "
                "one item per line, exactly as written. Do not add, complete, "
                "rephrase, summarise, or invent anything. Ignore titles, dates, "
                "and decorations. If the image contains no readable task-like "
                "text, reply with exactly: NO_TASKS")},
            {"type": "image_url", "image_url": {"url": f"data:image/png;base64,{b64}"}},
        ],
    }],
    "temperature": 0.1,
}
req = urllib.request.Request(
    "http://127.0.0.1:13334/v1/chat/completions",
    data=json.dumps(payload).encode(),
    headers={"Content-Type": "application/json"},
)
t0 = time.time()
try:
    with urllib.request.urlopen(req, timeout=600) as r:
        body = json.loads(r.read())
    print(f"[{time.time()-t0:.1f}s] CONTENT:")
    print(body["choices"][0]["message"]["content"])
except urllib.error.HTTPError as e:
    print(f"[{time.time()-t0:.1f}s] HTTP {e.code}: {e.read().decode()[:800]}")
