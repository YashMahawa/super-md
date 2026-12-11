"""Talk MCP over stdio to Reze.app's bundled `reze mcp` with nothing but the
standard library, and read a note as an agent would; then export it to PDF
with the bundled engine. Usage: mcp_smoke.py REZE [ARGS...]
(e.g. mcp_smoke.py /Volumes/Reze/Reze.app/Contents/Resources/bin/reze)"""
import json
import subprocess
import sys
import tempfile
from pathlib import Path


def main(command: list[str]) -> None:
    notes = Path(tempfile.mkdtemp(prefix="reze-mcp-"))
    (notes / "a.md").write_text("# Smoke\n\nInline maths $e^{i\\pi} + 1 = 0$.\n", encoding="utf-8")
    server = subprocess.Popen([*command, "mcp", "--root", str(notes)], cwd=notes, text=True,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    ids = iter(range(1, 100))

    def request(method: str, params: dict) -> dict:
        number = next(ids)
        server.stdin.write(json.dumps({"jsonrpc": "2.0", "id": number, "method": method, "params": params}) + "\n")
        server.stdin.flush()
        while True:
            line = server.stdout.readline()
            if not line:
                raise SystemExit(f"MCP server closed during {method} (exit {server.poll()})")
            message = json.loads(line)
            if message.get("id") == number:
                if "error" in message:
                    raise SystemExit(f"{method} failed: {message['error']}")
                return message["result"]

    try:
        hello = request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                       "clientInfo": {"name": "reze-macos-smoke", "version": "1"}})
        server.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
        server.stdin.flush()
        tools = request("tools/list", {})["tools"]
        names = sorted(tool["name"] for tool in tools)
        assert len(names) >= 5, names
        inspected = request("tools/call", {"name": "document_inspect", "arguments": {"path": "a.md"}})
        assert not inspected.get("isError"), inspected
        print(f"MCP OK: {hello['serverInfo']['name']} with {len(names)} tools; a.md inspected")
        exported = request("tools/call", {"name": "document_action", "arguments": {
            "action": "export", "path": "a.md", "format": "pdf", "output_path": str(notes / "a.pdf")}})
        assert not exported.get("isError"), json.dumps(exported)[:1000]
        assert (notes / "a.pdf").read_bytes()[:5] == b"%PDF-", "export wrote no PDF"
        print("PDF export through the bundled engine OK")
    finally:
        server.stdin.close()
        server.wait(timeout=20)


if __name__ == "__main__":
    main(sys.argv[1:])
