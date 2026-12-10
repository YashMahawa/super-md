import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { once } from "node:events";
import { connect } from "node:net";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import WebSocket from "ws";

const token = () => randomBytes(32).toString("base64url");
const sha = (v: string) => createHash("sha256").update(v).digest("hex");

async function startRelay(t: { after: (fn: () => void) => void }, env: Record<string, string>) {
  const port = 18000 + Math.floor(Math.random() * 15000);
  const host = "127.0.0.1:" + port;
  const base = "http://" + host;
  const child = spawn(process.execPath, [fileURLToPath(new URL("../dist/index.js", import.meta.url))], {
    env: { ...process.env, PORT: String(port), HOST: "127.0.0.1", PUBLIC_HOST: host, ...env }, stdio: "ignore",
  });
  t.after(() => child.kill("SIGTERM"));
  for (let i = 0; i < 100; i++) {
    if (child.exitCode !== null) throw new Error("Relay child exited before health check");
    try { if ((await fetch(base + "/health")).ok) return { host, base, port, child }; } catch { /* starting */ }
    await delay(50);
  }
  throw new Error("Relay did not start");
}

function workspace() {
  const pairingKey = token(), connectorKey = token(), deviceKey = token(), deviceId = randomUUID();
  const connectorHash = sha(connectorKey);
  const groupId = createHash("sha256").update("supermd-group-v1\0" + pairingKey + "\0" + connectorHash).digest("hex").slice(0, 32);
  return { pairingKey, connectorKey, deviceKey, deviceId, connectorHash, groupId };
}
type Workspace = ReturnType<typeof workspace>;

const enroll = (base: string, w: Workspace) => fetch(base + "/device/enroll", {
  method: "POST", headers: { "content-type": "application/json" },
  body: JSON.stringify({ groupId: w.groupId, pairingKey: w.pairingKey, connectorKey: w.connectorKey, deviceId: w.deviceId, deviceKey: w.deviceKey, displayName: "Test", platform: "desktop" }),
});
const connector = (base: string, w: Workspace) => base + "/mcp/" + w.groupId + "/" + w.connectorKey;
const probe = async (base: string, w: Workspace) => (await fetch(connector(base, w), { method: "HEAD" })).status;

async function connectDevice(host: string, w: Workspace): Promise<WebSocket> {
  const ws = new WebSocket("ws://" + host + "/device?groupId=" + w.groupId + "&deviceId=" + w.deviceId, {
    headers: { authorization: "Bearer " + w.deviceKey, "x-supermd-connector-hash": w.connectorHash },
  });
  const [raw] = await once(ws, "message");
  assert.equal(JSON.parse(String(raw)).type, "registered");
  return ws;
}

function rawRequest(port: number, text: string, hangUp = false): Promise<string> {
  return new Promise((resolve) => {
    const socket = connect(port, "127.0.0.1");
    let reply = "";
    socket.on("data", (chunk) => { reply += chunk.toString(); });
    socket.on("error", () => resolve(reply));
    socket.on("close", () => resolve(reply));
    socket.on("connect", () => { socket.write(text); if (hangUp) socket.resetAndDestroy(); });
    setTimeout(() => { socket.destroy(); resolve(reply); }, 1500);
  });
}

test("malformed or aborted WebSocket upgrades are refused without crashing the relay", async (t) => {
  const relay = await startRelay(t, {});
  const upgrade = (hostHeader: string, path = "/device?groupId=x") =>
    `GET ${path} HTTP/1.1\r\nHost: ${hostHeader}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ${randomBytes(16).toString("base64")}\r\nSec-WebSocket-Version: 13\r\n\r\n`;
  const answer = await rawRequest(relay.port, upgrade("[::1"));
  assert.match(answer, /^HTTP\/1\.1 40[01]/);
  await rawRequest(relay.port, upgrade("exa mple"));
  await rawRequest(relay.port, upgrade(relay.host, "//[bad"));
  await rawRequest(relay.port, upgrade(relay.host), true);
  await rawRequest(relay.port, "GET / HTTP/1.1\r\nHost: \u0001\r\n\r\n", true);
  await delay(100);
  assert.equal(relay.child.exitCode, null, "the relay process is still running");
  assert.equal((await fetch(relay.base + "/health")).status, 200);
});

test("pending enrollments cannot lock out other workspaces, and expire quickly", async (t) => {
  const relay = await startRelay(t, { MAX_GROUPS: "2", PENDING_DEVICE_TTL_MS: "1500", SWEEP_INTERVAL_MS: "200" });
  const live = workspace(), pendingA = workspace(), pendingB = workspace();
  assert.equal((await enroll(relay.base, live)).status, 200);
  const socket = await connectDevice(relay.host, live);
  t.after(() => socket.close());
  assert.equal((await enroll(relay.base, pendingA)).status, 200);
  // Capacity is full; the oldest never-connected workspace gives way.
  assert.equal((await enroll(relay.base, pendingB)).status, 200);
  assert.equal(await probe(relay.base, pendingA), 401);
  assert.equal(await probe(relay.base, pendingB), 200);
  assert.equal(await probe(relay.base, live), 200, "a connected workspace is never evicted");
  await delay(2200);
  assert.equal(await probe(relay.base, pendingB), 401, "an enrollment whose device never connected expires");
  assert.equal(await probe(relay.base, live), 200);
});

test("new workspaces are rate limited per client when the client address is known", async (t) => {
  const relay = await startRelay(t, { TRUST_PROXY_HOPS: "0", NEW_GROUPS_PER_CLIENT_PER_HOUR: "2" });
  const first = workspace(), second = workspace(), third = workspace();
  assert.equal((await enroll(relay.base, first)).status, 200);
  assert.equal((await enroll(relay.base, second)).status, 200);
  assert.equal((await enroll(relay.base, third)).status, 429);
  assert.equal((await enroll(relay.base, first)).status, 200, "re-enrolling an existing workspace is not limited");
});

test("revoking the last device ends the connector URL and its open streams; connector URLs are never cached", async (t) => {
  const relay = await startRelay(t, { MAX_SSE_PER_GROUP: "2" });
  const w = workspace();
  assert.equal((await enroll(relay.base, w)).status, 200);
  const socket = await connectDevice(relay.host, w);
  const streams: AbortController[] = [];
  const openStream = async () => {
    const controller = new AbortController();
    streams.push(controller);
    return fetch(connector(relay.base, w), { headers: { accept: "text/event-stream" }, signal: controller.signal });
  };
  t.after(() => { for (const stream of streams) stream.abort(); socket.close(); });
  const sse = await openStream();
  assert.equal(sse.status, 200);
  assert.equal(sse.headers.get("cache-control"), "no-store, no-transform");
  assert.equal(sse.headers.get("referrer-policy"), "no-referrer");
  const head = await fetch(connector(relay.base, w), { method: "HEAD" });
  assert.equal(head.headers.get("cache-control"), "no-store, no-transform");
  assert.equal((await openStream()).status, 200);
  assert.equal((await openStream()).status, 429, "one workspace cannot open unbounded SSE sessions");
  const reader = sse.body!.getReader();
  await reader.read();
  const closed = once(socket, "close");
  const revoked = await fetch(relay.base + "/device/revoke", {
    method: "POST", headers: { "content-type": "application/json" },
    body: JSON.stringify({ groupId: w.groupId, pairingKey: w.pairingKey, deviceId: w.deviceId }),
  });
  assert.equal(revoked.status, 200);
  await closed;
  assert.equal(await probe(relay.base, w), 401, "the connector key stops authenticating");
  const ended = await Promise.race([
    (async () => { for (;;) { const chunk = await reader.read(); if (chunk.done) return true; } })().catch(() => true),
    delay(2000).then(() => false),
  ]);
  assert.equal(ended, true, "the open SSE stream is closed by revocation");
});
