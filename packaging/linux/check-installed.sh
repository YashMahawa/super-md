#!/bin/sh
# Smoke-test an installed Super MD package (used by CI in clean containers):
# the command, the shared library closure, desktop integration, the agent
# CLI and a real MCP stdio session.
set -eu
lib=/usr/lib/super-md
fail() { echo "FAIL: $*" >&2; exit 1; }

super-md --version
kind=$(cat "$lib/install-kind")
case "$kind" in deb|rpm|arch|pacman) echo "install-kind: $kind" ;; *) fail "install-kind is $kind" ;; esac
if ldd "$lib/supermd-linux" "$lib/smd-engine" | grep 'not found'; then fail "missing shared libraries"; fi
for file in /usr/share/applications/dev.supermd.SuperMD.desktop /usr/share/mime/packages/dev.supermd.SuperMD.xml \
    /usr/share/metainfo/dev.supermd.SuperMD.metainfo.xml /usr/share/icons/hicolor/scalable/apps/dev.supermd.SuperMD.svg; do
    test -f "$file" || fail "$file missing"
done
if [ -f /usr/share/mime/mime.cache ]; then
    grep -q 'vnd.supermd.smd' /usr/share/mime/globs2 || fail ".smd MIME type not registered"
fi
super-md engine --help >/dev/null 2>&1 || [ $? -eq 2 ]

HOME=$(mktemp -d "${RUNNER_TEMP:-/var/tmp}/home.XXXXXX")
export HOME
mkdir -p "$HOME/.codex" "$HOME/notes"
printf '# Smoke\n\nHello from CI.\n' > "$HOME/notes/a.md"
super-md agent integrations detect >/dev/null
super-md agent setup-runtime
test "$(super-md agent runtime-status)" = ready || fail "MCP runtime not ready"
super-md agent integrations install --client codex >/dev/null
grep -q '\[mcp_servers.super-md\]' "$HOME/.codex/config.toml" || fail "codex config not written"
test -f "$HOME/.codex/skills/super-md/assets/study-visual-example.png" || fail "skill images missing"
"$HOME/.local/share/super-md/agent-runtime/bin/python" -I "$(dirname "$0")/mcp_smoke.py" "$(command -v super-md)" "$HOME/notes"
super-md agent integrations uninstall >/dev/null
echo "OK: $kind package works"
