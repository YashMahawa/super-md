#!/bin/sh
# Start an installed Reze on a private virtual display (Xvfb, its own
# D-Bus) with a test note, in a clean container of some distribution, and
# check it keeps running with every library and symbol it needs. Saves the
# log and a screenshot in $SMOKE_OUT (default ./smoke-out).
#
#   sh packaging/linux/smoke-distro.sh NAME COMMAND [ARG…]
#   e.g. smoke-distro.sh ubuntu-22.04 "$HOME/.local/bin/reze"
#
# Needs Xvfb and dbus-run-session; xwd and python3 for the screenshot.
# SMOKE_REQUIRE_TLS=1 also requires the note's YouTube thumbnail to arrive
# over HTTPS (GIO's TLS module, glib-networking; needs the network).
set -eu
here=$(dirname -- "$(readlink -f -- "$0")")
name=$1; shift
out=$(mkdir -p "${SMOKE_OUT:-smoke-out}" && cd "${SMOKE_OUT:-smoke-out}" && pwd)
seconds="${SMOKE_SECONDS:-25}"
work=$(mktemp -d "${TMPDIR:-/tmp}/reze-smoke.XXXXXX")
xvfb=""
cleanup() { [ -z "$xvfb" ] || kill "$xvfb" 2>/dev/null || true; rm -rf "$work"; }
trap cleanup EXIT

mkdir -p "$work/home/notes"
note="$work/home/notes/Distro smoke.md"
cat > "$note" <<'NOTE'
# Reze on this distribution

Inline $e^{-a|t|}$ and $\frac{2a}{a^2+\omega^2}$; a **bold** word and `code`.

$$\sum_{n=0}^{\infty} \frac{x^n}{n!} = e^x$$

| Library | Source |
| --- | --- |
| GTK | system or bundled |

```mermaid
graph TD; Start --> Running
```

[![Me at the zoo](https://img.youtube.com/vi/jNQXAC9IVRw/hqdefault.jpg)](https://www.youtube.com/watch?v=jNQXAC9IVRw)
NOTE

Xvfb -displayfd 3 -screen 0 1280x800x24 -nolisten tcp 3>"$work/display" 2>"$work/xvfb.log" &
xvfb=$!
i=0
while [ ! -s "$work/display" ]; do
    i=$((i + 1)); [ "$i" -lt 100 ] || { cat "$work/xvfb.log" >&2; echo "smoke: Xvfb did not start" >&2; exit 1; }
    sleep 0.1
done
DISPLAY=":$(cat "$work/display")"
export DISPLAY
unset WAYLAND_DISPLAY

log="$out/$name.log"
run_app() {
    HOME="$work/home" XDG_CONFIG_HOME="$work/home/.config" XDG_DATA_HOME="$work/home/.local/share" \
        XDG_CACHE_HOME="$work/home/.cache" GDK_BACKEND=x11 RUST_BACKTRACE=1 SUPERMD_TRACE_GRAPHICS=1 \
        SUPERMD_NO_DESKTOP_INTEGRATION=1 "$@" "$note"
}
if command -v dbus-run-session >/dev/null 2>&1; then
    run_app dbus-run-session -- "$@" > "$log" 2>&1 &
else
    run_app "$@" > "$log" 2>&1 &
fi
pid=$!
sleep "$seconds"
status=0
if ! kill -0 "$pid" 2>/dev/null; then
    wait "$pid" || true
    echo "smoke: $name: Reze exited during startup" >&2
    status=1
elif command -v xwd >/dev/null 2>&1 && python=$(command -v python3 || command -v python3.11); then
    xwd -root -silent > "$work/screen.xwd" && "$python" "$here/xwd_png.py" "$work/screen.xwd" "$out/$name.png" &&
        echo "smoke: screenshot $out/$name.png"
fi
kill -TERM "$pid" 2>/dev/null || true
wait "$pid" 2>/dev/null || true
if grep -nE "symbol lookup error|undefined symbol|cannot open shared object|version .GLIBC|panicked at|SIGSEGV|SIGABRT|Aborted|core dumped|Could not register the bundled|-ERROR \*\*|Settings schema .* is not installed|Failed to load icon" "$log"; then
    echo "smoke: $name: errors in the log" >&2
    status=1
fi
if [ "${SMOKE_REQUIRE_TLS-}" = 1 ]; then
    if ls "$work/home/.cache/reze/youtube/"* >/dev/null 2>&1; then
        echo "smoke: $name: the YouTube thumbnail came over HTTPS (GIO TLS)"
    else
        echo "smoke: $name: no YouTube thumbnail: GIO TLS (glib-networking) is not working" >&2
        status=1
    fi
fi
if ! grep -q "^Prepared note" "$log"; then
    echo "smoke: $name: the note was never prepared" >&2
    status=1
fi
echo "--- $name ($(wc -l < "$log") log lines)"
tail -n 25 "$log"
[ "$status" != 0 ] || echo "smoke: $name: Reze ran for ${seconds}s with the note open"
exit "$status"
