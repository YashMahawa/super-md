# A permanent address for the MCP server on your computer

`super-md agent mcp --quick-tunnel` gives a new `trycloudflare.com` address on
every run. With a Cloudflare account and a domain on it you can keep one
address instead, through a **named tunnel**. The MCP server still runs on your
own computer; Cloudflare only carries the connection. No other server is
involved.

The example uses the tunnel name `mynotes` and the hostname `notes.example.com`;
use your own.

## 1. Make the tunnel (once)

```sh
cloudflared tunnel login                      # pick the domain in the browser
cloudflared tunnel create mynotes             # writes ~/.cloudflared/<ID>.json
cloudflared tunnel route dns mynotes notes.example.com
```

`route dns` adds a proxied `CNAME` for `notes.example.com` to the tunnel. If a
record for that name already exists, Cloudflare refuses; remove or rename it
in the dashboard first.

If `cloudflared` is missing, `super-md agent cloudflared --install` puts
Cloudflare's own binary in `~/.local/share/super-md/bin`.

## 2. Start the server on the tunnel

```sh
super-md agent mcp --named-tunnel mynotes --public-host notes.example.com
```

The server starts `cloudflared tunnel run mynotes` itself, pointed at its own
loopback port, and prints the links once the tunnel is connected:

- **MCP URL** `https://notes.example.com/mcp`, with the header
  `Authorization: Bearer <token>`;
- **Connector URL** `https://notes.example.com/s/<token>/mcp` for claude.ai or
  ChatGPT (the URL contains the token, so treat it as a secret);
- a ready `claude mcp add` command for Claude Code.

The token is made on the first run and kept in
`~/.config/super-md/tunnels/mynotes.token` (mode 600), so the links stay the same
after restarts. Delete that file to change the token. Like `--quick-tunnel`,
this serves the notes open in Reze (turn on Live Agent Access first); add
`--root DIR` to serve a folder instead. `~/.cloudflared/config.yml` is ignored,
so its ingress rules cannot send this hostname anywhere else.

## 3. Keep it running (Linux, systemd user service)

```sh
mkdir -p ~/.config/systemd/user
cat > ~/.config/systemd/user/notes-mcp-tunnel.service <<'UNIT'
[Unit]
Description=Reze MCP server on notes.example.com
After=network-online.target
Wants=network-online.target

[Service]
ExecStart=/usr/bin/super-md agent mcp --named-tunnel mynotes --public-host notes.example.com
Restart=on-failure
RestartSec=5

[Install]
WantedBy=default.target
UNIT
systemctl --user daemon-reload
systemctl --user enable --now notes-mcp-tunnel
journalctl --user -u notes-mcp-tunnel -f          # shows the links
```

Change `/usr/bin/super-md` to what `command -v super-md` prints. Add
`loginctl enable-linger $USER` if it should run while you are logged out.

## Before this option: server and tunnel run separately

Releases without `--named-tunnel` can do the same with two processes. Run the
tunnel from `~/.cloudflared/config.yml`:

```yaml
tunnel: <TUNNEL-ID>
credentials-file: /home/<you>/.cloudflared/<TUNNEL-ID>.json
ingress:
  - hostname: notes.example.com
    service: http://127.0.0.1:8765
  - service: http_status:404
```

```sh
cloudflared tunnel run mynotes
```

and the server with a fixed token file:

```sh
mkdir -p ~/.config/super-md
python3 -c "import secrets; print(secrets.token_urlsafe(32))" > ~/.config/super-md/mcp.token
chmod 600 ~/.config/super-md/mcp.token
super-md agent mcp --transport streamable-http --port 8765 \
  --public-host notes.example.com --tunnel --path-token \
  --token-file ~/.config/super-md/mcp.token
```
