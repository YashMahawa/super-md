#!/usr/bin/env bash
# End-to-end Live Agent pairing on an emulator against a locally run relay:
# relay (../../agent-relay) behind a self-signed TLS proxy on :8443, the app
# joins with a fresh pairing file, and agent.py (an MCP client) lists, reads
# and patches the scratch note, then checks a stale revision is refused.
# Usage: ANDROID_SERIAL=emulator-5554 android/tools/agent-pairing-e2e/run.sh
# Needs Node 20+, Python 3, openssl, and the debug + androidTest APKs installed.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; repo="$here/../../.."
export E2E_DIR="${E2E_DIR:-$(mktemp -d)}"
serial="${ANDROID_SERIAL:?set ANDROID_SERIAL to the emulator, e.g. emulator-5554}"
[[ "$serial" == emulator-* ]] || { echo "Refusing to run on a physical device ($serial)"; exit 2; }
openssl req -x509 -newkey rsa:2048 -nodes -keyout "$E2E_DIR/key.pem" -out "$E2E_DIR/cert.pem" -days 2 \
  -subj "/CN=localhost" -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" 2>/dev/null
(cd "$repo/agent-relay" && [[ -d node_modules ]] || npm ci --no-audit --no-fund >/dev/null; cd "$repo/agent-relay" && npm run -s build)
PUBLIC_HOST=localhost:8443 HOST=127.0.0.1 PORT=8787 node "$repo/agent-relay/dist/index.js" > "$E2E_DIR/relay.log" 2>&1 & relay=$!
node "$here/tlsproxy.mjs" > "$E2E_DIR/proxy.log" 2>&1 & proxy=$!
trap 'kill $relay $proxy 2>/dev/null; adb -s "$serial" reverse --remove tcp:8443 2>/dev/null || true' EXIT
sleep 2
adb -s "$serial" reverse tcp:8443 tcp:8443
pairing="$(python3 "$here/agent.py" pair)"; cert="$(base64 -w0 "$E2E_DIR/cert.pem")"
adb -s "$serial" shell am instrument -w -e relayPairing "$pairing" -e relayCert "$cert" \
  -e class dev.supermd.studio.AgentPairingEndToEndTest dev.supermd.studio.test/androidx.test.runner.AndroidJUnitRunner > "$E2E_DIR/instrument.log" 2>&1 & test=$!
sleep 8
python3 "$here/agent.py" run
wait $test; cat "$E2E_DIR/instrument.log"; grep -q "^OK (1 test)" "$E2E_DIR/instrument.log"
