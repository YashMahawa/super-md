#!/bin/sh
# Super MD one-line installer for Linux (x86_64).
#
#   curl -fsSL https://yashmahawa.github.io/super-md/install.sh | sh
#   curl -fsSL https://yashmahawa.github.io/super-md/install.sh | sh -s -- --uninstall
#
# Installs the app with your system's package manager when Super MD has a
# repository for it (apt, dnf via COPR, the AUR through yay/paru), or else
# as an AppImage in ~/.local (no root needed). Also installs the `super-md`
# command and the MCP runtime, and can set up the Super MD skill and MCP
# server in the AI agents it finds (Claude Code, Claude Desktop, Codex,
# Antigravity, Gemini CLI, Cursor). The app keeps those skills up to date.
#
# Options:
#   --appimage        always install the AppImage, even if a package exists
#   --agents          set up every detected agent without asking
#   --no-agents       do not touch any agent
#   --yes             answer yes to every question (agents included)
#   --version V       install this release's AppImage (e.g. 0.7.0-beta.1);
#                     the default is the latest stable release
#   --from DIR        use release files already in DIR (offline/testing)
#   --uninstall       remove Super MD and what this installer added
#   --purge           with --uninstall, also delete the MCP runtime and tokens
#   --help
set -eu

REPO="YashMahawa/super-md"
RELEASES="https://github.com/$REPO/releases"
PAGES="https://yashmahawa.github.io/super-md"
APT_URL="$PAGES/apt"
COPR="yashmahawa/super-md"
APP_ID="dev.supermd.SuperMD"
# Ed25519 release key (DER, base64): verifies SHA256SUMS-linux.sig.
# SUPERMD_TEST_RELEASE_KEY lets CI test with a throwaway key and --from.
UPDATE_KEY="${SUPERMD_TEST_RELEASE_KEY:-MCowBQYDK2VwAyEAn4frX4LdcGGQSjIpP+IJx2Xg0laH3xsrY9a502/dlTw=}"

DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
CONFIG="${XDG_CONFIG_HOME:-$HOME/.config}"
BIN="$HOME/.local/bin"
LIB="$HOME/.local/lib/super-md"
STATE="$DATA/super-md/installer"
APPIMAGE="$LIB/Super-MD.AppImage"

method="" agents="ask" assume_yes=0 from="" action="install" purge=0 version=""

say() { printf '\033[1m==>\033[0m %s\n' "$*" >&2; }
note() { printf '    %s\n' "$*" >&2; }
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

while [ $# -gt 0 ]; do
    case "$1" in
        --appimage) method="appimage" ;;
        --agents) agents="yes" ;;
        --no-agents) agents="no" ;;
        --yes|-y) assume_yes=1 ;;
        --from) shift; from="${1:?--from needs a folder}" ;;
        --version) shift; version="${1:?--version needs a version, e.g. 0.7.0-beta.1}"; version="${version#v}"; method="appimage" ;;
        --uninstall) action="uninstall" ;;
        --purge) purge=1 ;;
        --help|-h) sed -n '2,26p' "$0" 2>/dev/null | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) die "unknown option: $1 (see --help)" ;;
    esac
    shift
done

# Questions read the terminal: stdin is this script when piped from curl.
ask() {
    if [ "$assume_yes" = 1 ]; then return 0; fi
    # A subshell: a failed redirection on a special builtin would end the script.
    if ! (exec </dev/tty) 2>/dev/null; then return 1; fi
    printf '%s [Y/n] ' "$1" >/dev/tty
    read -r answer </dev/tty || return 1
    case "$answer" in ""|y|Y|yes|Yes) return 0 ;; *) return 1 ;; esac
}

as_root() {
    if [ "$(id -u)" = 0 ]; then "$@"
    elif have sudo; then sudo "$@"
    elif have doas; then doas "$@"
    else return 1
    fi
}

can_root() { [ "$(id -u)" = 0 ] || have sudo || have doas; }

tmp=""
cleanup() { if [ -n "$tmp" ]; then rm -rf "$tmp"; fi; }
trap cleanup EXIT INT TERM
workdir() {
    # Downloads stay on disk next to the install, not in a RAM-backed /tmp.
    mkdir -p "$STATE"
    tmp=$(mktemp -d "$STATE/download.XXXXXX")
}

fetch() { # URL FILE
    if [ -n "$from" ]; then
        cp "$from/${1##*/}" "$2"
    else
        curl -fsSL --proto '=https' --tlsv1.2 --retry 3 -o "$2" "$1"
    fi
}

# ── Package-manager installs ─────────────────────────────────────────────

install_apt() {
    curl -fsSL --proto '=https' -o /dev/null "$APT_URL/dists/stable/InRelease" 2>/dev/null || return 1
    say "Adding the Super MD apt repository"
    workdir
    fetch "$APT_URL/super-md-archive-keyring.gpg" "$tmp/keyring.gpg"
    as_root install -Dm644 "$tmp/keyring.gpg" /usr/share/keyrings/super-md-archive-keyring.gpg
    printf 'Types: deb\nURIs: %s\nSuites: stable\nComponents: main\nArchitectures: amd64\nSigned-By: /usr/share/keyrings/super-md-archive-keyring.gpg\n' \
        "$APT_URL" | as_root tee /etc/apt/sources.list.d/super-md.sources >/dev/null
    as_root apt-get update -o Dir::Etc::sourcelist=sources.list.d/super-md.sources \
        -o Dir::Etc::sourceparts=- -o APT::Get::List-Cleanup=0 >/dev/null
    as_root apt-get install -y super-md || {
        as_root rm -f /etc/apt/sources.list.d/super-md.sources /usr/share/keyrings/super-md-archive-keyring.gpg
        return 1
    }
}

install_dnf() {
    say "Enabling the Super MD COPR repository"
    as_root dnf -y copr enable "$COPR" >/dev/null 2>&1 || return 1
    as_root dnf -y install super-md || { as_root dnf -y copr remove "$COPR" >/dev/null 2>&1 || true; return 1; }
}

install_aur() {
    for helper in paru yay; do
        if have "$helper"; then
            say "Installing super-md-bin from the AUR with $helper"
            "$helper" -S --needed --noconfirm super-md-bin && return 0
        fi
    done
    return 1
}

# ── AppImage install (per user) ──────────────────────────────────────────

verify_signature() { # SUMS SIG
    if ! have openssl || ! openssl pkeyutl -help 2>&1 | grep -q -- '-rawin'; then
        note "OpenSSL 3 is not available: checked the SHA-256 over HTTPS but not the release signature."
        return 0
    fi
    printf '%s' "$UPDATE_KEY" | base64 -d > "$tmp/key.der"
    openssl pkeyutl -verify -pubin -keyform DER -inkey "$tmp/key.der" -rawin \
        -in "$1" -sigfile "$2" >/dev/null 2>&1 || die "the release signature does not match Super MD's key; nothing was installed"
}

install_appimage() {
    [ "$(uname -m)" = x86_64 ] || die "Super MD for Linux is built for x86_64 only"
    have curl || [ -n "$from" ] || die "curl is required"
    workdir
    case "$version" in
        "") base="$RELEASES/latest/download" ;;
        *[!0-9A-Za-z.-]*) die "not a version: $version" ;;
        *) base="$RELEASES/download/v$version" ;;
    esac
    say "Downloading Super MD${version:+ $version}"
    fetch "$base/SHA256SUMS-linux" "$tmp/SHA256SUMS-linux" ||
        die "no Linux build found at $base (for a pre-release, pass --version, e.g. --version 0.7.0-beta.1)"
    fetch "$base/SHA256SUMS-linux.sig" "$tmp/SHA256SUMS-linux.sig"
    verify_signature "$tmp/SHA256SUMS-linux" "$tmp/SHA256SUMS-linux.sig"
    name=$(sed -n 's/^[0-9a-f]\{64\}  \(Super-MD-[0-9][0-9A-Za-z.+~-]*-x86_64\.AppImage\)$/\1/p' "$tmp/SHA256SUMS-linux" | head -n1)
    [ -n "$name" ] || die "the release has no AppImage"
    expected=$(grep "  $name\$" "$tmp/SHA256SUMS-linux" | cut -d' ' -f1)
    fetch "$base/$name" "$tmp/$name"
    actual=$(sha256sum "$tmp/$name" | cut -d' ' -f1)
    [ "$actual" = "$expected" ] || die "$name does not match its signed checksum; nothing was installed"
    chmod 755 "$tmp/$name"

    mkdir -p "$LIB" "$BIN"
    mv -f "$tmp/$name" "$APPIMAGE"
    run="$APPIMAGE"
    if ! have fusermount3 && ! have fusermount; then
        note "FUSE is missing, so the AppImage runs by unpacking itself each time (slower)."
        note "Install fuse3 (or libfuse2) to start it faster."
    fi
    cat > "$BIN/super-md" <<EOF
#!/bin/sh
# Installed by the Super MD installer; runs the AppImage.
if ! command -v fusermount3 >/dev/null 2>&1 && ! command -v fusermount >/dev/null 2>&1; then
    export APPIMAGE_EXTRACT_AND_RUN=1
fi
exec "$run" "\$@"
EOF
    chmod 755 "$BIN/super-md"
    integrate_desktop
    echo appimage > "$STATE/method"
}

# The desktop entry, icons and the .smd MIME type from inside the AppImage.
integrate_desktop() {
    say "Adding Super MD to your app launcher and file manager"
    (cd "$tmp" && APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGE" --appimage-extract 'usr/share/*' >/dev/null 2>&1) ||
        die "could not read the desktop files from the AppImage"
    share="$tmp/squashfs-root/usr/share"
    mkdir -p "$DATA/applications" "$DATA/mime/packages"
    sed -e "s|^Exec=.*|Exec=$BIN/super-md %F|" -e "s|^TryExec=.*|TryExec=$BIN/super-md|" \
        "$share/applications/$APP_ID.desktop" > "$DATA/applications/$APP_ID.desktop"
    cp "$share/mime/packages/$APP_ID.xml" "$DATA/mime/packages/$APP_ID.xml"
    for icon in "$share"/icons/hicolor/*/apps/$APP_ID.*; do
        size=$(basename "$(dirname "$(dirname "$icon")")")
        mkdir -p "$DATA/icons/hicolor/$size/apps"
        cp "$icon" "$DATA/icons/hicolor/$size/apps/"
    done
    refresh_caches
}

refresh_caches() {
    have update-mime-database && update-mime-database "$DATA/mime" >/dev/null 2>&1 || true
    have update-desktop-database && update-desktop-database -q "$DATA/applications" 2>/dev/null || true
    have gtk-update-icon-cache && [ -f "$DATA/icons/hicolor/index.theme" ] &&
        gtk-update-icon-cache -q -t "$DATA/icons/hicolor" 2>/dev/null || true
    touch "$DATA/icons/hicolor" 2>/dev/null || true
}

# ── File associations ────────────────────────────────────────────────────

# .smd/.fmd open in Super MD unless another app already claims them; for
# Markdown Super MD is only offered under "Open with", so the current
# default app (if any) is pinned before Super MD's entry appears.
pin_markdown_default() {
    have xdg-mime || return 0
    current=$(xdg-mime query default text/markdown 2>/dev/null || true)
    case "$current" in
        ""|"$APP_ID.desktop") ;;
        *) xdg-mime default "$current" text/markdown 2>/dev/null && echo "$current" > "$STATE/markdown-default" || true ;;
    esac
}

claim_smd_if_free() {
    have xdg-mime || return 0
    for type in application/vnd.supermd.smd application/vnd.supermd.fmd; do
        current=$(xdg-mime query default "$type" 2>/dev/null || true)
        if [ -z "$current" ]; then
            xdg-mime default "$APP_ID.desktop" "$type" 2>/dev/null && echo "$type" >> "$STATE/claimed" || true
        fi
    done
}

# ── Agents ───────────────────────────────────────────────────────────────

super_md() {
    if [ -x "$BIN/super-md" ] && [ "$(cat "$STATE/method" 2>/dev/null)" = appimage ]; then "$BIN/super-md" "$@"
    elif have super-md; then super-md "$@"
    else return 127
    fi
}

launcher_path() {
    if [ "$(cat "$STATE/method" 2>/dev/null)" = appimage ]; then echo "$BIN/super-md"
    else command -v super-md
    fi
}

setup_runtime() {
    say "Setting up the MCP runtime (Python 3.10+)"
    super_md agent setup-runtime || note "Skipped: the MCP server needs Python 3.10+ with venv; agents can still be added later."
}

setup_agents() {
    [ "$agents" = no ] && return 0
    detected=$(super_md agent integrations detect 2>/dev/null |
        sed -n '/"client"/{s/.*"client": "\([^"]*\)".*/\1/;h};/"detected": true/{x;p}' | tr '\n' ' ')
    if [ -z "$detected" ]; then
        note "No AI agents found. Add them later in Settings › AI agents, or run: super-md agent integrations install --all-detected"
        return 0
    fi
    if [ "$agents" = ask ] && ! ask "Install the Super MD skill and MCP server into these agents: ${detected% }?"; then
        note "Skipped. Settings › AI agents in the app can add them any time."
        return 0
    fi
    set --
    for client in $detected; do set -- "$@" --client "$client"; done
    super_md agent integrations install --launcher "$(launcher_path)" "$@" >"$STATE/agents.json" ||
        { note "Some agents could not be set up:"; cat "$STATE/agents.json" >&2; return 0; }
    for client in $detected; do note "Added to $client"; done
    note "Restart the agents to pick up Super MD. The app keeps their skill up to date."
}

# ── Install / uninstall ──────────────────────────────────────────────────

do_install() {
    mkdir -p "$STATE"
    pin_markdown_default
    if [ -z "$method" ] && [ -z "$from" ] && can_root; then
        if have apt-get && install_apt; then method=apt
        elif have dnf && install_dnf; then method=dnf
        elif have pacman && install_aur; then method=aur
        fi
        [ -n "$method" ] && echo "$method" > "$STATE/method"
    fi
    if [ -z "$method" ] || [ "$method" = appimage ]; then
        method=appimage
        install_appimage
    fi
    claim_smd_if_free
    setup_runtime
    setup_agents
    say "Super MD is installed ($method)."
    case ":$PATH:" in
        *":$BIN:"*) ;;
        *) [ "$method" = appimage ] && note "Add $BIN to your PATH to use the super-md command." ;;
    esac
    note "Open it from your app launcher, or run: super-md"
    note "Uninstall: curl -fsSL $PAGES/install.sh | sh -s -- --uninstall"
}

do_uninstall() {
    method=$(cat "$STATE/method" 2>/dev/null || echo "")
    if [ -f "$CONFIG/super-md/agent-integrations.json" ]; then
        say "Removing Super MD from your AI agents"
        super_md agent integrations uninstall >/dev/null 2>&1 || note "Could not reach the super-md command; agent configs were left as they are."
    fi
    case "$method" in
        apt) say "Removing the package"; as_root apt-get remove -y super-md || true
             as_root rm -f /etc/apt/sources.list.d/super-md.sources /usr/share/keyrings/super-md-archive-keyring.gpg ;;
        dnf) say "Removing the package"; as_root dnf -y remove super-md || true
             as_root dnf -y copr remove "$COPR" >/dev/null 2>&1 || true ;;
        aur) say "Removing the package"; as_root pacman -R --noconfirm super-md-bin || true ;;
    esac
    say "Removing the app files"
    rm -f "$APPIMAGE" "$APPIMAGE.previous" "$BIN/super-md" "$DATA/applications/$APP_ID.desktop" \
        "$DATA/mime/packages/$APP_ID.xml"
    rm -f "$DATA"/icons/hicolor/*/apps/$APP_ID.*
    rmdir "$LIB" 2>/dev/null || true
    if have xdg-mime && [ -f "$CONFIG/mimeapps.list" ]; then
        # Forget Super MD as the .smd default only where this installer set it.
        if [ -f "$STATE/claimed" ]; then
            while read -r type; do
                sed -i "/^$(printf '%s' "$type" | sed 's|[/.]|\\&|g')=$APP_ID\.desktop;\{0,1\}\$/d" "$CONFIG/mimeapps.list"
            done < "$STATE/claimed"
        fi
    fi
    refresh_caches
    if [ "$purge" = 1 ]; then
        rm -rf "$DATA/super-md/agent-runtime" "$DATA/super-md/cloud-mcp"
    else
        note "Kept your notes, settings and the MCP runtime (add --purge to remove the runtime and tokens)."
    fi
    rm -rf "$STATE"
    say "Super MD is uninstalled."
}

if [ "$action" = uninstall ]; then do_uninstall; else do_install; fi
