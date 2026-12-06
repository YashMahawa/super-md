#!/bin/sh
# Smoke test for the built GTK app: in each mode, restore a session of six
# maths-heavy notes on a virtual display and check that the app keeps
# running without a panic or abort. (Formulas left as raw LaTeX after a
# restore are caught by the a_restored_session_of_six_tabs_never_keeps_raw_latex
# unit test; this checks the real binary end to end.)
#
#   xvfb-run -a sh packaging/linux/smoke-gtk.sh target/release/supermd-linux target/release/smd-engine
set -eu
app=$(readlink -f "$1")
engine=$(readlink -f "$2")
seconds="${SMOKE_SECONDS:-20}"
work=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/supermd-smoke.XXXXXX")
trap 'rm -rf "$work"' EXIT

notes="$work/notes"
mkdir -p "$notes"
for i in 1 2 3 4 5 6; do
    cat > "$notes/note-$i.md" <<EOF
# Note $i

Inline \$e^{-a|t|}\$, \$\\frac{2a}{a^2+\\omega^2}\$ and \$\\sqrt[]{2}\$ with \$\\displaystyle\$.

\$\$\\sum_{n=0}^{\\infty} \\frac{x^n}{n!} = e^x \\quad (\\text{note } $i)\$\$

| x | \$f(x)\$ |
| --- | --- |
| 1 | \$\\int_0^1 t^$i\\,dt\$ |

\`\`\`mermaid
graph TD; A$i --> B$i
\`\`\`
EOF
done

status=0
for mode in read live source split; do
    home="$work/home-$mode"
    mkdir -p "$home/.config/super-md"
    printf '[Session]\nMode=%s\nStartup=restore\n' "$mode" > "$home/.config/super-md/native-gtk.ini"
    tabs=""
    for i in 1 2 3 4 5 6; do
        tabs="$tabs${tabs:+,}{\"uri\":\"file://$notes/note-$i.md\",\"untitled\":false}"
    done
    printf '{"version":1,"windows":[{"active":5,"tabs":[%s]}]}\n' "$tabs" > "$home/.config/super-md/native-gtk-session.json"
    log="$work/$mode.log"
    HOME="$home" XDG_CONFIG_HOME="$home/.config" XDG_DATA_HOME="$home/.local/share" XDG_CACHE_HOME="$home/.cache" \
        SUPERMD_ENGINE_PATH="$engine" GDK_BACKEND=x11 GSK_RENDERER=cairo RUST_BACKTRACE=1 SUPERMD_TRACE_GRAPHICS=1 \
        "$app" > "$log" 2>&1 &
    pid=$!
    sleep "$seconds"
    if ! kill -0 "$pid" 2>/dev/null; then
        wait "$pid" || true
        echo "smoke-gtk: $mode mode: the app exited during startup" >&2
        status=1
    else
        kill -TERM "$pid"
        wait "$pid" 2>/dev/null || true
    fi
    if grep -qE "panicked at|SIGSEGV|SIGABRT|Aborted|core dumped" "$log"; then
        echo "smoke-gtk: $mode mode: crash in the log" >&2
        status=1
    fi
    prepared=$(grep -c "^Prepared note" "$log" || true)
    if [ "$prepared" -lt 6 ]; then
        echo "smoke-gtk: $mode mode: only $prepared of 6 restored tabs were prepared" >&2
        status=1
    fi
    echo "--- $mode ($(wc -l < "$log") log lines)"
    tail -n 20 "$log"
done
[ "$status" = 0 ] && echo "smoke-gtk: six restored tabs ran in read, live, source and split mode"
exit "$status"
