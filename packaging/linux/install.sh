#!/bin/sh
# Reze one-line installer for Linux (x86_64).
#
#   curl -fsSL https://yashmahawa.github.io/reze/install.sh | sh
#   curl -fsSL https://yashmahawa.github.io/reze/install.sh | sh -s -- --uninstall
#
# Installs the app with your system's package manager from Reze's
# signed repositories on GitHub Pages (apt on Debian/Ubuntu, pacman on Arch
# and derivatives, dnf on Fedora), or else as an AppImage in ~/.local (no
# root needed). The packages use the system's GTK 4, so they need GTK 4.14
# (Ubuntu 24.04, Debian 13, Fedora 40 or newer); on older systems (Ubuntu
# 22.04, Debian 12, openSUSE Leap 15.6, RHEL 9…) the AppImage, which
# carries its own GTK, is installed instead. Either way Reze appears in the app launcher with its
# icon and opens .smd files. Also installs the `reze` command and the
# MCP runtime, and can set up the Reze skill and MCP server in the AI
# agents it finds (Claude Code, Claude Desktop, Codex, Antigravity, Gemini
# CLI, Cursor). The app keeps those skills up to date.
#
# Options:
#   --appimage        always install the AppImage, even if a package exists
#   --check           say which build fits this system (package or AppImage)
#   --agents          set up every detected agent without asking
#   --no-agents       do not touch any agent
#   --yes             answer yes to every question (agents included)
#   --version V       install this release's AppImage (e.g. 0.7.0-beta.1);
#                     the default is the newest release, betas included
#   --from DIR        use release files already in DIR (offline/testing)
#   --uninstall       remove Reze and what this installer added
#                     (package, repository configuration and signing key)
#   --purge           with --uninstall, also delete the MCP runtime and tokens
#   --remove-user-install
#                     move an AppImage install in ~/.local aside (to
#                     ~/.local/share/reze/old-user-install-*) so the
#                     system package is the one that runs
#   --help
set -eu

REPO="YashMahawa/reze"
RELEASES="https://github.com/$REPO/releases"
# SUPERMD_TEST_PAGES / SUPERMD_TEST_REPO_KEY let CI install from a local
# copy of the repositories (file://…) signed with a throwaway key.
PAGES="${SUPERMD_TEST_PAGES:-https://yashmahawa.github.io/reze}"
APT_URL="$PAGES/apt"
ARCH_URL="$PAGES/arch"
RPM_URL="$PAGES/rpm/fedora/x86_64"
# Fingerprint of the GPG key that signs the apt, pacman and dnf repositories.
REPO_KEY="${SUPERMD_TEST_REPO_KEY:-7F2F4DE0749FCB6CF258F571E10363086D934BF4}"
PACMAN_CONF=/etc/pacman.conf
YUM_REPO=/etc/yum.repos.d/reze.repo
APP_ID="dev.agichaos.Reze"
# Before the rename to Reze: the old repository files and package, and the
# per-user install's names, are cleaned up or migrated when found.
OLD_YUM_REPO=/etc/yum.repos.d/super-md.repo
OLD_APT_SOURCES=/etc/apt/sources.list.d/super-md.sources
OLD_APT_KEYRING=/usr/share/keyrings/super-md-archive-keyring.gpg
OLD_APP_ID="dev.supermd.SuperMD"
# Ed25519 release key (DER, base64): verifies SHA256SUMS-linux.sig.
# SUPERMD_TEST_RELEASE_KEY lets CI test with a throwaway key and --from.
UPDATE_KEY="${SUPERMD_TEST_RELEASE_KEY:-MCowBQYDK2VwAyEAn4frX4LdcGGQSjIpP+IJx2Xg0laH3xsrY9a502/dlTw=}"

DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
CONFIG="${XDG_CONFIG_HOME:-$HOME/.config}"
BIN="$HOME/.local/bin"
LIB="$HOME/.local/lib/reze"
STATE="$DATA/reze/installer"
APPIMAGE="$LIB/Reze.AppImage"
OLD_LIB="$HOME/.local/lib/super-md"
OLD_APPIMAGE="$OLD_LIB/Super-MD.AppImage"
# .smd types this installer (or the AppImage) made Reze the default for.
CLAIMED="$DATA/reze/desktop-claimed"
# The line under the shebang of the launcher this installer writes (Super MD
# installers wrote OLD_MARKER).
MARKER="# Installed by the Reze installer"
OLD_MARKER="# Installed by the Super MD installer"
# A system package (deb, rpm, pacman) installs these. Tests point
# SUPERMD_TEST_SYSTEM_ROOT at a stand-in folder.
SYSTEM_ROOT="${SUPERMD_TEST_SYSTEM_ROOT-}"

method="" agents="ask" assume_yes=0 from="" action="install" purge=0 version=""

say() { printf '\033[1m==>\033[0m %s\n' "$*" >&2; }
note() { printf '    %s\n' "$*" >&2; }
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

# Super MD became Reze: ~/.config/super-md, ~/.local/share/super-md and
# ~/.cache/super-md move to …/reze, and the old name stays as a link to the
# new folder (the app does the same on its first start). When both exist,
# what the new folder lacks is moved over; nothing is deleted.
migrate_dir() { # BASE
    old="$1/super-md" new="$1/reze"
    [ ! -L "$old" ] || return 0
    if [ -d "$old" ]; then
        if [ ! -e "$new" ]; then
            mv "$old" "$new" 2>/dev/null || return 0
        else
            for entry in "$old"/* "$old"/.[!.]*; do
                [ -e "$entry" ] || [ -L "$entry" ] || continue
                [ -e "$new/${entry##*/}" ] || [ -L "$new/${entry##*/}" ] || mv "$entry" "$new/" 2>/dev/null || true
            done
            rmdir "$old" 2>/dev/null ||
                mv "$old" "$new/super-md-leftovers-$(date +%Y%m%d-%H%M%S)" 2>/dev/null || return 0
        fi
    elif [ -e "$old" ]; then
        return 0
    fi
    mkdir -p "$new" 2>/dev/null && ln -s reze "$old" 2>/dev/null || true
}
for base in "$CONFIG" "$DATA" "${XDG_CACHE_HOME:-$HOME/.cache}"; do
    [ -d "$base" ] && migrate_dir "$base"
done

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
        --remove-user-install) action="remove-user-install" ;;
        --check) action="check" ;;
        --help|-h) sed -n '2,35p' "$0" 2>/dev/null | sed 's/^# \{0,1\}//'; exit 0 ;;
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
    [ -z "$tmp" ] || return 0
    # Downloads stay on disk next to the install, not in a RAM-backed /tmp.
    mkdir -p "$STATE"
    tmp=$(mktemp -d "$STATE/download.XXXXXX")
}

fetch() { # URL FILE (release files; --from DIR reads them from DIR)
    if [ -n "$from" ]; then
        cp "$from/${1##*/}" "$2"
    else
        get "$1" "$2"
    fi
}

# Repository files: HTTPS only, or file:// in CI tests.
get() { # URL FILE
    case "$1" in
        file://*) cp "${1#file://}" "$2" ;;
        *) curl -fsSL --proto '=https' --tlsv1.2 --retry 3 -o "$2" "$1" ;;
    esac
}

exists() { # URL
    case "$1" in
        file://*) [ -f "${1#file://}" ] ;;
        *) have curl && curl -fsSL --proto '=https' --tlsv1.2 -o /dev/null "$1" 2>/dev/null ;;
    esac
}

# ── Which build fits this system ─────────────────────────────────────────

# The deb, rpm and pacman packages use the system's GTK and are built on
# Ubuntu 24.04: they need GTK 4.14 and glibc 2.39 (Ubuntu 24.04, Mint 22,
# Pop!_OS 24.04, Debian 13, Fedora 40, Arch and newer). Older systems
# (Ubuntu 22.04, Debian 12, openSUSE Leap 15.6, RHEL/Alma/Rocky 9, Fedora
# 39) get the AppImage, which carries its own GTK and needs glibc 2.34.
NEED_GTK=4.14.0
NEED_GLIBC=2.39

version_ge() { # A B: is dotted version A at least B?
    awk -v a="$1" -v b="$2" 'BEGIN {
        n = split(a, x, "."); m = split(b, y, "."); if (m > n) n = m
        for (i = 1; i <= n; i++) { if (x[i] + 0 > y[i] + 0) exit 0; if (x[i] + 0 < y[i] + 0) exit 1 }
        exit 0 }'
}

# GTK 4's version: pkg-config, else the installed library's file name
# (libgtk-4.so.1.1400.2 is 4.14.2), else what the package manager would
# install. Empty when nothing says.
system_gtk_version() {
    if [ -n "${SUPERMD_TEST_GTK_VERSION+set}" ]; then printf '%s\n' "$SUPERMD_TEST_GTK_VERSION"; return 0; fi
    if have pkg-config; then
        found=$(pkg-config --modversion gtk4 2>/dev/null || true)
        if [ -n "$found" ]; then printf '%s\n' "$found"; return 0; fi
    fi
    found=""
    for file in "$SYSTEM_ROOT"/usr/lib/x86_64-linux-gnu/libgtk-4.so.1.* "$SYSTEM_ROOT"/usr/lib64/libgtk-4.so.1.* \
        "$SYSTEM_ROOT"/usr/lib/libgtk-4.so.1.*; do
        [ -f "$file" ] || continue
        rest=${file##*.so.1.}
        case "$rest" in [0-9]*.[0-9]*) ;; *) continue ;; esac
        minor=${rest%%.*} micro=${rest#*.}
        candidate="4.$((minor / 100)).${micro%%[!0-9]*}"
        if [ -z "$found" ] || ! version_ge "$found" "$candidate"; then found=$candidate; fi
    done
    if [ -n "$found" ]; then printf '%s\n' "$found"; return 0; fi
    [ -z "$SYSTEM_ROOT" ] || return 0
    if have apt-cache; then
        apt-cache policy libgtk-4-1 2>/dev/null | sed -n 's/^ *Candidate: *\([0-9]*:\)\{0,1\}\([0-9][0-9.]*\).*/\2/p' | head -n1
    elif have dnf; then
        dnf -q repoquery --latest-limit 1 --qf '%{version}\n' gtk4 2>/dev/null | grep -E '^[0-9]' | head -n1
    elif have zypper; then
        zypper -q --non-interactive info libgtk-4-1 2>/dev/null | sed -n 's/^Version *: *\([0-9][0-9.]*\).*/\1/p' | head -n1
    elif have pacman; then
        pacman -Si gtk4 2>/dev/null | sed -n 's/^Version *: *\([0-9]*:\)\{0,1\}\([0-9][0-9.]*\).*/\2/p' | head -n1
    fi
}

system_glibc_version() {
    if [ -n "${SUPERMD_TEST_GLIBC_VERSION+set}" ]; then printf '%s\n' "$SUPERMD_TEST_GLIBC_VERSION"; return 0; fi
    getconf GNU_LIBC_VERSION 2>/dev/null | sed -n 's/^glibc \([0-9][0-9.]*\).*/\1/p'
}

# Sets $fit to "package" when the system packages can run here,
# "appimage" when they cannot, or "unknown" when GTK's version could not be
# found (the package manager then decides: a failed install falls back to
# the AppImage), and $fit_reason to why.
check_system() {
    gtk=$(system_gtk_version) glibc=$(system_glibc_version)
    if [ -n "$gtk" ] && ! version_ge "$gtk" "$NEED_GTK"; then
        fit=appimage fit_reason="GTK $gtk is older than $NEED_GTK"
    elif [ -n "$glibc" ] && ! version_ge "$glibc" "$NEED_GLIBC"; then
        fit=appimage fit_reason="glibc $glibc is older than $NEED_GLIBC"
    elif [ -z "$gtk" ]; then
        fit=unknown fit_reason="GTK 4's version is unknown"
    else
        fit=package fit_reason="GTK $gtk${glibc:+, glibc $glibc}"
    fi
}

# ── Package-manager installs ─────────────────────────────────────────────

# Download the repository key and check it is the one this script trusts.
fetch_repo_key() {
    workdir
    get "$PAGES/reze.asc" "$tmp/reze.asc" || return 1
    have gpg || { note "gpg is missing, so the repository key cannot be checked."; return 1; }
    fingerprint=$(GNUPGHOME="$tmp" gpg --batch --with-colons --import-options show-only --import "$tmp/reze.asc" 2>/dev/null |
        awk -F: '/^fpr/ { print $10; exit }')
    [ "$fingerprint" = "$REPO_KEY" ] || { note "The repository key is not Reze's ($fingerprint); skipping the repository."; return 1; }
}

install_apt() {
    exists "$APT_URL/dists/stable/InRelease" || return 1
    say "Adding the Reze apt repository"
    workdir
    get "$APT_URL/reze-archive-keyring.gpg" "$tmp/keyring.gpg"
    as_root install -Dm644 "$tmp/keyring.gpg" /usr/share/keyrings/reze-archive-keyring.gpg
    # Reze's repository entry replaces Super MD's.
    as_root rm -f "$OLD_APT_SOURCES" "$OLD_APT_KEYRING"
    printf 'Types: deb\nURIs: %s\nSuites: stable\nComponents: main\nArchitectures: amd64\nSigned-By: /usr/share/keyrings/reze-archive-keyring.gpg\n' \
        "$APT_URL" | as_root tee /etc/apt/sources.list.d/reze.sources >/dev/null
    as_root apt-get update -o Dir::Etc::sourcelist=sources.list.d/reze.sources \
        -o Dir::Etc::sourceparts=- -o APT::Get::List-Cleanup=0 >/dev/null
    # reze replaces the super-md package, which apt removes.
    as_root env DEBIAN_FRONTEND=noninteractive apt-get install -y reze </dev/null || { remove_apt_repo; return 1; }
}

remove_apt_repo() {
    as_root rm -f /etc/apt/sources.list.d/reze.sources /usr/share/keyrings/reze-archive-keyring.gpg \
        "$OLD_APT_SOURCES" "$OLD_APT_KEYRING"
}

install_pacman() {
    exists "$ARCH_URL/x86_64/reze.db" || return 1
    fetch_repo_key || return 1
    say "Adding the Reze pacman repository"
    as_root pacman-key --add "$tmp/reze.asc" >/dev/null 2>&1 || return 1
    # Local signing needs pacman's own key, which a fresh keyring lacks.
    as_root pacman-key --lsign-key "$REPO_KEY" >/dev/null 2>&1 ||
        { as_root pacman-key --init >/dev/null 2>&1 && as_root pacman-key --lsign-key "$REPO_KEY" >/dev/null 2>&1; } ||
        { remove_pacman_repo; return 1; }
    # Reze's [reze] section replaces Super MD's [super-md].
    remove_pacman_section super-md
    if ! grep -qx '\[reze\]' "$PACMAN_CONF"; then
        printf '\n# Reze (added by install.sh; removed by install.sh --uninstall)\n[reze]\nSigLevel = Required\nServer = %s/$arch\n' \
            "$ARCH_URL" | as_root tee -a "$PACMAN_CONF" >/dev/null
    fi
    # reze replaces the super-md package.
    as_root pacman -Sy --needed --noconfirm reze </dev/null || { remove_pacman_repo; return 1; }
}

remove_pacman_section() { # NAME (reze, or super-md from before the rename)
    if [ -f "$PACMAN_CONF" ] && grep -qx "\\[$1\\]" "$PACMAN_CONF"; then
        workdir
        # Drop the section, its comment and the blank line before it.
        SECTION="[$1]" awk 'function flush() { if (blank) print ""; blank = 0 }
             $0 == ENVIRON["SECTION"] { skip = 1; blank = 0; next }
             /^\[/ || /^$/ { skip = 0 }
             skip { next }
             /^# (Reze|Super MD) \(added by install\.sh/ { blank = 0; next }
             /^$/ { flush(); blank = 1; next }
             { flush(); print }
             END { flush() }' "$PACMAN_CONF" > "$tmp/pacman.conf"
        as_root cp "$tmp/pacman.conf" "$PACMAN_CONF"
    fi
}

remove_pacman_repo() {
    remove_pacman_section reze
    remove_pacman_section super-md
    if have pacman-key && as_root pacman-key --list-keys "$REPO_KEY" >/dev/null 2>&1; then
        as_root pacman-key --delete "$REPO_KEY" >/dev/null 2>&1 || true
    fi
}

install_dnf() {
    exists "$RPM_URL/repodata/repomd.xml" || return 1
    fetch_repo_key || return 1
    say "Adding the Reze dnf repository"
    # Reze's repository file replaces Super MD's.
    as_root rm -f "$OLD_YUM_REPO"
    printf '[reze]\nname=Reze\nbaseurl=%s\nenabled=1\ngpgcheck=1\nrepo_gpgcheck=1\ngpgkey=%s\nmetadata_expire=6h\n' \
        "$RPM_URL" "$PAGES/reze.asc" | as_root tee "$YUM_REPO" >/dev/null
    # reze obsoletes the super-md package, which dnf replaces.
    as_root dnf -y install reze </dev/null || { remove_dnf_repo; return 1; }
}

remove_dnf_repo() {
    as_root rm -f "$YUM_REPO" "$OLD_YUM_REPO"
    have rpm || return 0
    # rpm 6 keeps keys by fingerprint; older rpm as gpg-pubkey-<short id> packages.
    as_root rpmkeys --delete "$REPO_KEY" >/dev/null 2>&1 ||
        as_root rpm -e --allmatches "gpg-pubkey-$(printf '%s' "$REPO_KEY" | tail -c 8 | tr 'A-F' 'a-f')" >/dev/null 2>&1 || true
}

# AUR helpers stay a fallback for Arch while the pacman repository is unreachable.
install_aur() {
    for helper in paru yay; do
        if have "$helper"; then
            say "Installing reze-bin from the AUR with $helper"
            "$helper" -S --needed --noconfirm reze-bin && return 0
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
        -in "$1" -sigfile "$2" >/dev/null 2>&1 || die "the release signature does not match Reze's key; nothing was installed"
}

# The newest published release, pre-releases included (GitHub's "latest"
# skips them, which would install 0.6.34 instead of the 0.7.0 betas). The
# releases list is newest first and shows no drafts to anonymous callers.
newest_release() {
    if [ -z "$from" ] && have curl; then
        tag=$(curl -fsSL --proto '=https' --tlsv1.2 --retry 3 -H 'Accept: application/vnd.github+json' \
                "https://api.github.com/repos/$REPO/releases?per_page=20" 2>/dev/null |
            sed -n 's/^ *"tag_name": *"\(v[0-9][0-9A-Za-z.+~-]*\)",*$/\1/p' | head -n1)
        if [ -n "$tag" ]; then
            echo "$RELEASES/download/$tag"
            return 0
        fi
    fi
    echo "$RELEASES/latest/download"
}

install_appimage() {
    [ "$(uname -m)" = x86_64 ] || die "Reze for Linux is built for x86_64 only"
    have curl || [ -n "$from" ] || die "curl is required"
    workdir
    case "$version" in
        "") base=$(newest_release) ;;
        *[!0-9A-Za-z.-]*) die "not a version: $version" ;;
        *) base="$RELEASES/download/v$version" ;;
    esac
    say "Downloading Reze${version:+ $version}"
    fetch "$base/SHA256SUMS-linux" "$tmp/SHA256SUMS-linux" ||
        die "no Linux build found at $base (for a pre-release, pass --version, e.g. --version 0.7.0-beta.1)"
    fetch "$base/SHA256SUMS-linux.sig" "$tmp/SHA256SUMS-linux.sig"
    verify_signature "$tmp/SHA256SUMS-linux" "$tmp/SHA256SUMS-linux.sig"
    name=$(sed -n 's/^[0-9a-f]\{64\}  \(Reze-[0-9][0-9A-Za-z.+~-]*-x86_64\.AppImage\)$/\1/p' "$tmp/SHA256SUMS-linux" | head -n1)
    # Releases from before the rename to Reze.
    [ -n "$name" ] ||
        name=$(sed -n 's/^[0-9a-f]\{64\}  \(Super-MD-[0-9][0-9A-Za-z.+~-]*-x86_64\.AppImage\)$/\1/p' "$tmp/SHA256SUMS-linux" | head -n1)
    [ -n "$name" ] || die "the release has no AppImage"
    expected=$(grep "  $name\$" "$tmp/SHA256SUMS-linux" | cut -d' ' -f1)
    fetch "$base/$name" "$tmp/$name"
    actual=$(sha256sum "$tmp/$name" | cut -d' ' -f1)
    [ "$actual" = "$expected" ] || die "$name does not match its signed checksum; nothing was installed"
    chmod 755 "$tmp/$name"

    mkdir -p "$LIB" "$BIN"
    [ ! -L "$APPIMAGE" ] || backup "$APPIMAGE"
    mv -f "$tmp/$name" "$APPIMAGE"
    run="$APPIMAGE"
    if ! have fusermount3 && ! have fusermount; then
        note "FUSE is missing, so the AppImage runs by unpacking itself each time (slower)."
        note "Install fuse3 (or libfuse2) to start it faster."
    fi
    # Never write through a link or over someone else's reze command. The
    # super-md command (Reze's former name) is kept when it was ours.
    if { [ -e "$BIN/reze" ] || [ -L "$BIN/reze" ]; } && ! ours "$BIN/reze"; then
        backup "$BIN/reze"
        note "Moved the existing $BIN/reze (not written by this installer) to $backup_dir."
    fi
    cat > "$tmp/launcher" <<EOF
#!/bin/sh
$MARKER; runs the AppImage.
if ! command -v fusermount3 >/dev/null 2>&1 && ! command -v fusermount >/dev/null 2>&1; then
    export APPIMAGE_EXTRACT_AND_RUN=1
fi
exec "$run" "\$@"
EOF
    chmod 755 "$tmp/launcher"
    put "$tmp/launcher" "$BIN/reze"
    if ours "$BIN/super-md"; then put "$tmp/launcher" "$BIN/super-md"; fi
    # The AppImage from before the rename is replaced by this one.
    rm -f "$OLD_APPIMAGE" "$OLD_APPIMAGE.previous"
    rmdir "$OLD_LIB" 2>/dev/null || true
    integrate_desktop
    echo appimage > "$STATE/method"
}

# The desktop entry, icons and the .smd MIME type from inside the AppImage.
integrate_desktop() {
    say "Adding Reze to your app launcher and file manager"
    (cd "$tmp" && APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGE" --appimage-extract 'usr/share/*' >/dev/null 2>&1) ||
        die "could not read the desktop files from the AppImage"
    share="$tmp/squashfs-root/usr/share"
    mkdir -p "$DATA/applications" "$DATA/mime/packages"
    # X-SuperMD-Source tells the AppImage (which refreshes this entry on
    # its first start and after each update) to keep the wrapper as Exec.
    EXEC_LINE="Exec=$(desktop_quote "$BIN/reze") %F" TRY_LINE="TryExec=$BIN/reze" \
    SOURCE_LINE="X-SuperMD-Source=$(readlink -f "$APPIMAGE")" \
        awk '/^Exec=/ { print ENVIRON["EXEC_LINE"]; next }
             /^TryExec=/ { print ENVIRON["TRY_LINE"]; next }
             /^X-SuperMD-Source=/ { next }
             { print }
             END { print ENVIRON["SOURCE_LINE"] }' "$share/applications/$APP_ID.desktop" > "$tmp/$APP_ID.desktop"
    put "$tmp/$APP_ID.desktop" "$DATA/applications/$APP_ID.desktop"
    # Super MD's entry stays as a hidden alias for launchers pinned to it.
    if [ -f "$share/applications/$OLD_APP_ID.desktop" ]; then
        EXEC_LINE="Exec=$(desktop_quote "$BIN/reze") %F" TRY_LINE="TryExec=$BIN/reze" \
        SOURCE_LINE="X-SuperMD-Source=$(readlink -f "$APPIMAGE")" \
            awk '/^Exec=/ { print ENVIRON["EXEC_LINE"]; next }
                 /^TryExec=/ { print ENVIRON["TRY_LINE"]; next }
                 { print }
                 END { print ENVIRON["SOURCE_LINE"] }' "$share/applications/$OLD_APP_ID.desktop" > "$tmp/$OLD_APP_ID.desktop"
        put "$tmp/$OLD_APP_ID.desktop" "$DATA/applications/$OLD_APP_ID.desktop"
    fi
    rm -f "$DATA/mime/packages/$OLD_APP_ID.xml" "$DATA"/icons/hicolor/*/apps/$OLD_APP_ID.*
    put "$share/mime/packages/$APP_ID.xml" "$DATA/mime/packages/$APP_ID.xml"
    for icon in "$share"/icons/hicolor/*/apps/$APP_ID.* "$share"/icons/hicolor/*/apps/$APP_ID-symbolic.svg; do
        [ -f "$icon" ] || continue
        size=$(basename "$(dirname "$(dirname "$icon")")")
        mkdir -p "$DATA/icons/hicolor/$size/apps"
        put "$icon" "$DATA/icons/hicolor/$size/apps/${icon##*/}"
    done
    refresh_caches
}

# A desktop-entry Exec argument: plain when safe, else quoted per the spec.
desktop_quote() {
    case "$1" in
        *[!A-Za-z0-9._/+@=,:-]*)
            printf '"%s"' "$(printf '%s' "$1" | sed -e 's/[\\"`$]/\\\\&/g' -e 's/%/%%/g')" ;;
        *) printf '%s' "$1" ;;
    esac
}

# Copy SRC to DEST through a temporary file and a rename, so a link at
# DEST is replaced, never written through.
put() { # SRC DEST
    cp "$1" "$2.reze-new.$$" && chmod 644 "$2.reze-new.$$" &&
        { [ ! -x "$1" ] || chmod 755 "$2.reze-new.$$"; } && mv -f "$2.reze-new.$$" "$2"
}

# The launcher this installer wrote: a plain file with its marker line.
ours() { [ -f "$1" ] && [ ! -L "$1" ] && grep -q -e "^$MARKER" -e "^$OLD_MARKER" "$1" 2>/dev/null; }

# Move PATH (a link is moved as the link) into this run's backup folder,
# keeping its place under $HOME.
backup_dir=""
backup() { # PATH
    [ -e "$1" ] || [ -L "$1" ] || return 0
    [ -n "$backup_dir" ] || backup_dir="$DATA/reze/old-user-install-$(date +%Y%m%d-%H%M%S)"
    rel=${1#"$HOME"/}
    mkdir -p "$backup_dir/$(dirname "$rel")"
    mv -f "$1" "$backup_dir/$rel"
}

system_installed() {
    [ -f "$SYSTEM_ROOT/usr/share/applications/$APP_ID.desktop" ] || [ -f "$SYSTEM_ROOT/usr/lib/reze/install-kind" ] ||
        [ -f "$SYSTEM_ROOT/usr/share/applications/$OLD_APP_ID.desktop" ] || [ -f "$SYSTEM_ROOT/usr/lib/super-md/install-kind" ]
}

# What an AppImage install (this installer's or the AppImage's own) put in
# ~/.local, under Reze's names and Super MD's. Any reze or super-md command
# there shadows the package's too.
user_install_files() {
    for file in "$BIN/reze" "$BIN/super-md" "$APPIMAGE" "$APPIMAGE.previous" "$OLD_APPIMAGE" "$OLD_APPIMAGE.previous" \
        "$DATA/applications/$APP_ID.desktop" "$DATA/applications/$OLD_APP_ID.desktop" \
        "$DATA/mime/packages/$APP_ID.xml" "$DATA/mime/packages/$OLD_APP_ID.xml" \
        "$DATA"/icons/hicolor/*/apps/$APP_ID.* "$DATA"/icons/hicolor/*/apps/$APP_ID-symbolic.svg \
        "$DATA"/icons/hicolor/*/apps/$OLD_APP_ID.*; do
        if [ -e "$file" ] || [ -L "$file" ]; then printf '%s\n' "$file"; fi
    done
}

# Move an earlier user-level install aside so the system package runs.
migrate_user_install() {
    files=$(user_install_files)
    [ -n "$files" ] || return 0
    old_ifs=$IFS; IFS='
'
    for file in $files; do backup "$file"; done
    IFS=$old_ifs
    rm -f "$DATA/reze/desktop-integration"
    rmdir "$LIB" "$OLD_LIB" 2>/dev/null || true
    refresh_caches
    note "Moved the earlier user install (AppImage, launcher, menu entry) to $backup_dir so the system package runs."
}

refresh_caches() {
    have update-mime-database && update-mime-database "$DATA/mime" >/dev/null 2>&1 || true
    have update-desktop-database && update-desktop-database -q "$DATA/applications" 2>/dev/null || true
    have gtk-update-icon-cache && [ -f "$DATA/icons/hicolor/index.theme" ] &&
        gtk-update-icon-cache -q -t "$DATA/icons/hicolor" 2>/dev/null || true
    touch "$DATA/icons/hicolor" 2>/dev/null || true
}

# ── File associations ────────────────────────────────────────────────────

# .smd/.fmd open in Reze unless another app already claims them; for
# Markdown Reze is only offered under "Open with", so the current
# default app (if any) is pinned before Reze's entry appears.
pin_markdown_default() {
    have xdg-mime || return 0
    current=$(xdg-mime query default text/markdown 2>/dev/null || true)
    case "$current" in
        ""|"$APP_ID.desktop"|"$OLD_APP_ID.desktop") ;;
        *) xdg-mime default "$current" text/markdown 2>/dev/null && echo "$current" > "$STATE/markdown-default" || true ;;
    esac
}

claim_smd_if_free() {
    have xdg-mime || return 0
    for type in application/vnd.supermd.smd application/vnd.supermd.fmd; do
        current=$(xdg-mime query default "$type" 2>/dev/null || true)
        if [ -z "$current" ]; then
            xdg-mime default "$APP_ID.desktop" "$type" 2>/dev/null && echo "$type" >> "$CLAIMED" || true
        fi
    done
}

# ── Agents ───────────────────────────────────────────────────────────────

reze_command() {
    if [ -x "$BIN/reze" ] && [ "$(cat "$STATE/method" 2>/dev/null)" = appimage ]; then "$BIN/reze" "$@"
    elif have reze; then reze "$@"
    elif have super-md; then super-md "$@"
    else return 127
    fi
}

launcher_path() {
    if [ "$(cat "$STATE/method" 2>/dev/null)" = appimage ]; then echo "$BIN/reze"
    else command -v reze || command -v super-md
    fi
}

setup_runtime() {
    say "Setting up the MCP runtime (Python 3.10+)"
    reze_command agent setup-runtime || note "Skipped: the MCP server needs Python 3.10+ with venv; agents can still be added later."
}

setup_agents() {
    [ "$agents" = no ] && return 0
    detected=$(reze_command agent integrations detect 2>/dev/null |
        sed -n '/"client"/{s/.*"client": "\([^"]*\)".*/\1/;h};/"detected": true/{x;p}' | tr '\n' ' ')
    if [ -z "$detected" ]; then
        note "No AI agents found. Add them later in Settings › AI agents, or run: reze agent integrations install --all-detected"
        return 0
    fi
    if [ "$agents" = ask ] && ! ask "Install the Reze skill and MCP server into these agents: ${detected% }?"; then
        note "Skipped. Settings › AI agents in the app can add them any time."
        return 0
    fi
    set --
    for client in $detected; do set -- "$@" --client "$client"; done
    reze_command agent integrations install --launcher "$(launcher_path)" "$@" >"$STATE/agents.json" ||
        { note "Some agents could not be set up:"; cat "$STATE/agents.json" >&2; return 0; }
    for client in $detected; do note "Added to $client"; done
    note "Restart the agents to pick up Reze. The app keeps their skill up to date."
}

# ── Install / uninstall ──────────────────────────────────────────────────

do_install() {
    mkdir -p "$STATE"
    pin_markdown_default
    fit=unknown fit_reason=""
    if [ -z "$method" ]; then
        check_system
        if [ "$fit" = appimage ]; then
            say "This system's libraries are too old for the Reze packages ($fit_reason)."
            note "Installing the AppImage, which carries its own GTK."
            method=appimage
        fi
    fi
    if [ -z "$method" ] && [ -z "$from" ] && can_root; then
        if have apt-get && install_apt; then method=apt
        elif have pacman && install_pacman; then method=pacman
        elif have dnf && install_dnf; then method=dnf
        elif have pacman && install_aur; then method=aur
        fi
        [ -n "$method" ] && echo "$method" > "$STATE/method"
    fi
    if [ -n "$method" ] && [ "$method" != appimage ]; then
        migrate_user_install
    else
        method=appimage
        # A system package that cannot run here goes: one copy of Reze only.
        if [ "$fit" = appimage ] && system_installed; then
            if [ -n "$SYSTEM_ROOT" ]; then
                say "Removing the system package of Reze, which cannot run here (test: skipped)"
            elif can_root; then
                say "Removing the system package of Reze, which cannot run here"
                remove_packages ""
            else
                note "A system package of Reze is installed but cannot run here; the AppImage in ~/.local runs instead."
            fi
        fi
        if system_installed; then
            say "Reze is also installed system-wide by your package manager."
            if [ "$assume_yes" = 0 ] && ask "Keep only the system package (skip the AppImage, move any user copy aside)?"; then
                migrate_user_install
                say "Reze is installed (system package)."
                return 0
            fi
            note "The AppImage in ~/.local will run instead of the system package. To undo:"
            note "curl -fsSL $PAGES/install.sh | sh -s -- --remove-user-install"
        fi
        install_appimage
    fi
    claim_smd_if_free
    setup_runtime
    setup_agents
    say "Reze is installed ($method)."
    case ":$PATH:" in
        *":$BIN:"*) ;;
        *) [ "$method" = appimage ] && note "Add $BIN to your PATH to use the reze command." ;;
    esac
    note "Open it from your app launcher, or run: reze"
    note "Uninstall: curl -fsSL $PAGES/install.sh | sh -s -- --uninstall"
}

# Remove the package (deb, rpm, pacman, AUR) and Reze's repository.
remove_packages() { # METHOD (the installer's record; may be empty)
    # Repositories are removed even when this HOME has no record of them.
    if [ "$1" = apt ] || [ -f /etc/apt/sources.list.d/reze.sources ] || [ -f "$OLD_APT_SOURCES" ] ||
        { have dpkg && dpkg -s reze >/dev/null 2>&1; }; then
        say "Removing the package and the Reze apt repository"
        for package in reze super-md; do
            if dpkg -s "$package" >/dev/null 2>&1; then as_root env DEBIAN_FRONTEND=noninteractive apt-get remove -y "$package" </dev/null || true; fi
        done
        remove_apt_repo || true
    fi
    if [ "$1" = pacman ] || grep -qx -e '\[reze\]' -e '\[super-md\]' "$PACMAN_CONF" 2>/dev/null; then
        say "Removing the package and the Reze pacman repository"
        for package in reze super-md; do
            if pacman -Q "$package" >/dev/null 2>&1; then as_root pacman -Rns --noconfirm "$package" </dev/null || true; fi
        done
        remove_pacman_repo || true
    fi
    if [ "$1" = dnf ] || [ -f "$YUM_REPO" ] || [ -f "$OLD_YUM_REPO" ] ||
        { have dnf && have rpm && rpm -q reze >/dev/null 2>&1; }; then
        say "Removing the package and the Reze dnf repository"
        for package in reze super-md; do
            if rpm -q "$package" >/dev/null 2>&1; then as_root dnf -y remove "$package" </dev/null || true; fi
        done
        remove_dnf_repo || true
    fi
    if [ "$1" = aur ]; then
        say "Removing the package"
        for package in reze-bin super-md-bin; do
            if pacman -Q "$package" >/dev/null 2>&1; then as_root pacman -R --noconfirm "$package" </dev/null || true; fi
        done
    fi
}

do_uninstall() {
    method=$(cat "$STATE/method" 2>/dev/null || echo "")
    if [ -f "$CONFIG/reze/agent-integrations.json" ] || [ -f "$CONFIG/super-md/agent-integrations.json" ]; then
        say "Removing Reze from your AI agents"
        reze_command agent integrations uninstall >/dev/null 2>&1 || note "Could not reach the reze command; agent configs were left as they are."
    fi
    remove_packages "$method"
    say "Removing the app files"
    for command in "$BIN/reze" "$BIN/super-md"; do
        if ours "$command"; then rm -f "$command"
        elif [ -e "$command" ] || [ -L "$command" ]; then note "Left $command alone: this installer did not write it."
        fi
    done
    rm -f "$APPIMAGE" "$APPIMAGE.previous" "$OLD_APPIMAGE" "$OLD_APPIMAGE.previous" \
        "$DATA/applications/$APP_ID.desktop" "$DATA/mime/packages/$APP_ID.xml" "$DATA/reze/desktop-integration" \
        "$DATA/mime/packages/$OLD_APP_ID.xml"
    if grep -q '^X-SuperMD-Source=' "$DATA/applications/$OLD_APP_ID.desktop" 2>/dev/null; then
        rm -f "$DATA/applications/$OLD_APP_ID.desktop"
    fi
    rm -f "$DATA"/icons/hicolor/*/apps/$APP_ID.* "$DATA"/icons/hicolor/*/apps/$APP_ID-symbolic.svg \
        "$DATA"/icons/hicolor/*/apps/$OLD_APP_ID.*
    rmdir "$LIB" "$OLD_LIB" 2>/dev/null || true
    # Forget Reze as the .smd default only where it was set by us.
    if [ -f "$CLAIMED" ] && [ -f "$CONFIG/mimeapps.list" ]; then
        while read -r type; do
            sed -i -e "/^$(printf '%s' "$type" | sed 's|[/.]|\\&|g')=$APP_ID\.desktop;\{0,1\}\$/d" \
                -e "/^$(printf '%s' "$type" | sed 's|[/.]|\\&|g')=$OLD_APP_ID\.desktop;\{0,1\}\$/d" "$CONFIG/mimeapps.list"
        done < "$CLAIMED"
    fi
    rm -f "$CLAIMED"
    refresh_caches
    if [ "$purge" = 1 ]; then
        rm -rf "$DATA/reze/agent-runtime" "$DATA/reze/cloud-mcp"
    else
        note "Kept your notes, settings and the MCP runtime (add --purge to remove the runtime and tokens)."
    fi
    rm -rf "$STATE"
    say "Reze is uninstalled."
}

case "$action" in
    uninstall) do_uninstall ;;
    check)
        check_system
        case "$fit" in
            package) echo "package: the system packages fit ($fit_reason)" ;;
            appimage) echo "appimage: the AppImage with its own GTK fits ($fit_reason)" ;;
            *) echo "unknown: $fit_reason; the installer tries the package, then the AppImage" ;;
        esac ;;
    remove-user-install)
        if [ -z "$(user_install_files)" ]; then say "There is no user install of Reze in ~/.local."
        else
            migrate_user_install
            system_installed || note "No system package of Reze was found: rerun this installer to get one."
        fi ;;
    *) do_install ;;
esac
