"""Host-side MCP client: makes a pairing file, then patches the scratch note."""
import base64, hashlib, json, os, secrets, ssl, sys, time, urllib.request
S = os.environ.get("E2E_DIR") or os.path.dirname(os.path.abspath(__file__))
ORIGIN = "https://localhost:8443"
if sys.argv[1] == "pair":
    pk, ck = secrets.token_urlsafe(32), secrets.token_urlsafe(32)
    gid = hashlib.sha256(f"supermd-group-v1\0{pk}\0{hashlib.sha256(ck.encode()).hexdigest()}".encode()).hexdigest()[:32]
    pairing = {"format": "supermd-agent-pairing", "version": 1, "serverOrigin": ORIGIN, "groupId": gid, "pairingKey": pk, "connectorKey": ck}
    json.dump(pairing, open(f"{S}/pairing.json", "w"))
    print(base64.b64encode(json.dumps(pairing).encode()).decode()); sys.exit()
p = json.load(open(f"{S}/pairing.json"))
url = f"{ORIGIN}/mcp/{p['groupId']}/{p['connectorKey']}"
ctx = ssl.create_default_context(cafile=f"{S}/cert.pem")
session = None
def rpc(method, params=None, rid=[0]):
    global session
    rid[0] += 1
    body = {"jsonrpc": "2.0", "id": rid[0], "method": method}
    if params is not None: body["params"] = params
    h = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream", "MCP-Protocol-Version": "2025-06-18"}
    if session: h["Mcp-Session-Id"] = session
    r = urllib.request.urlopen(urllib.request.Request(url, json.dumps(body).encode(), h), context=ctx, timeout=60)
    session = r.headers.get("Mcp-Session-Id") or session
    raw = r.read().decode()
    if "text/event-stream" in (r.headers.get("Content-Type") or ""):
        raw = [l[5:].strip() for l in raw.splitlines() if l.startswith("data:")][-1]
    return json.loads(raw)
def call(name, args):
    res = rpc("tools/call", {"name": name, "arguments": args})
    if "error" in res: raise RuntimeError(res["error"])
    r = res["result"]; text = "".join(c.get("text", "") for c in r["content"] if c["type"] == "text")
    if r.get("isError"): raise RuntimeError(text)
    try: return json.loads(text)
    except Exception: return text
init = rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "1"}})
print("server:", init["result"]["serverInfo"])
try: rpc("notifications/initialized")
except Exception: pass
print("tools:", [t["name"] for t in rpc("tools/list")["result"]["tools"]])
deadline = time.time() + 90
while True:
    try:
        devices = call("list_devices", {}); break
    except Exception as e:
        if time.time() > deadline: raise
        time.sleep(2)
print("devices:", json.dumps(devices)[:600])
deadline = time.time() + 90
while True:
    try: tabs = call("list_tabs", {})
    except Exception as e:
        if time.time() > deadline: raise
        print("retry list_tabs:", str(e)[:120]); time.sleep(2); continue
    found = [t for t in (tabs.get("tabs") if isinstance(tabs, dict) else tabs) or [] if "Agent scratch" in json.dumps(t)]
    if found: break
    if time.time() > deadline: raise SystemExit("scratch tab never appeared: " + json.dumps(tabs)[:800])
    time.sleep(2)
tab = found[0]; print("tab:", json.dumps(tab)[:400])
read = call("read_tab", {"tabId": tab["tabId"] if "tabId" in tab else tab["id"]})
print("read:", json.dumps(read)[:600])
rev = read.get("revision") or read.get("expectedRevision") or read.get("sha256")
patched = call("patch_tab", {"tabId": tab.get("tabId", tab.get("id")), "expectedRevision": rev,
    "operations": [{"type": "replace", "old": "AGENT_E2E_MARKER", "new": "Edited by an agent over the local relay ✓"}]})
print("patch:", json.dumps(patched)[:600])
try:
    call("patch_tab", {"tabId": tab.get("tabId", tab.get("id")), "expectedRevision": rev, "operations": [{"type": "insert", "line": 1, "text": "stale"}]})
    raise SystemExit("STALE PATCH WAS ACCEPTED (bug)")
except RuntimeError as e: print("stale revision rejected:", str(e)[:200])
