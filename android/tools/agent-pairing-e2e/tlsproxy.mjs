import tls from "node:tls"; import net from "node:net"; import fs from "node:fs";
const dir = process.env.E2E_DIR ?? new URL(".", import.meta.url).pathname;
const [key, cert] = [fs.readFileSync(`${dir}/key.pem`), fs.readFileSync(`${dir}/cert.pem`)];
tls.createServer({ key, cert }, (s) => { const u = net.connect(8787, "127.0.0.1"); s.pipe(u).pipe(s); u.on("error", () => s.destroy()); s.on("error", () => u.destroy()); })
  .listen(8443, "127.0.0.1", () => console.log("tls proxy on 8443"));
