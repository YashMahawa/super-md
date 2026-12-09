#!/bin/sh
# Smoke-test an installed Reze package (used by CI in clean containers):
# the command, the shared library closure, desktop integration, the agent
# CLI and a real MCP stdio session.
set -eu
lib=/usr/lib/reze
fail() { echo "FAIL: $*" >&2; exit 1; }

reze --version
# Super MD's command names stay as aliases.
test "$(super-md --version)" = "$(reze --version)" || fail "super-md alias missing"
super-md-agent runtime-status >/dev/null || fail "super-md-agent alias missing"
kind=$(cat "$lib/install-kind")
case "$kind" in deb|rpm|arch|pacman) echo "install-kind: $kind" ;; *) fail "install-kind is $kind" ;; esac
if ldd "$lib/supermd-linux" "$lib/smd-engine" | grep 'not found'; then fail "missing shared libraries"; fi
for file in /usr/share/applications/dev.agichaos.Reze.desktop /usr/share/mime/packages/dev.agichaos.Reze.xml \
    /usr/share/metainfo/dev.agichaos.Reze.metainfo.xml /usr/share/icons/hicolor/scalable/apps/dev.agichaos.Reze.svg \
    /usr/share/applications/dev.supermd.SuperMD.desktop; do
    test -f "$file" || fail "$file missing"
done
if [ -f /usr/share/mime/mime.cache ]; then
    grep -q 'vnd.supermd.smd' /usr/share/mime/globs2 || fail ".smd MIME type not registered"
fi
reze engine --help >/dev/null 2>&1 || [ $? -eq 2 ]

HOME=$(mktemp -d "${RUNNER_TEMP:-/var/tmp}/home.XXXXXX")
export HOME
mkdir -p "$HOME/.codex" "$HOME/notes"
printf '# Smoke\n\nHello from CI.\n' > "$HOME/notes/a.md"
reze agent integrations detect >/dev/null
reze agent setup-runtime
test "$(reze agent runtime-status)" = ready || fail "MCP runtime not ready"
reze agent integrations install --client codex >/dev/null
grep -q '\[mcp_servers.super-md\]' "$HOME/.codex/config.toml" || fail "codex config not written"
test -f "$HOME/.codex/skills/super-md/assets/study-visual-example.png" || fail "skill images missing"
"$HOME/.local/share/reze/agent-runtime/bin/python" -I "$(dirname "$0")/mcp_smoke.py" "$(command -v reze)" "$HOME/notes"
reze agent integrations uninstall >/dev/null
echo "OK: $kind package works"
