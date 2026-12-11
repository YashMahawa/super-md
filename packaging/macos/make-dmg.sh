#!/usr/bin/env bash
# Build Reze.app (universal: Apple silicon + Intel) and a drag-to-Applications
# DMG. Usage: packaging/macos/make-dmg.sh VERSION OUTDIR
# The app is ad-hoc signed (Apple silicon refuses unsigned code); without a
# Developer ID it is not notarized, so the first open needs right-click → Open.
#
# The agent tools (the `reze` CLI, `reze mcp` stdio MCP server, quick tunnel and
# Live Agent Access) are frozen with PyInstaller from desktop/agent-cli.spec, as
# on Windows, once per entry of REZE_AGENT_PYTHON (default: python3): PYTHON or
# ARCH:PYTHON, e.g. "arm64:python3 x86_64:python3" with a universal2 Python for
# a CLI on both kinds of Mac (agent-overrides-x86_64.txt pins what no longer
# ships Intel wheels):
#   Contents/Resources/bin/reze           launcher; picks the build for this Mac
#   Contents/Resources/agent/<arch>/reze  frozen CLI (+ _internal/, smd-engine link)
set -euo pipefail
version=${1:?version}
out=$(mkdir -p "${2:?outdir}" && cd "$2" && pwd)
root=$(cd "$(dirname "$0")/../.." && pwd)
manifest="$root/desktop/macos-native/Cargo.toml"
target=${CARGO_TARGET_DIR:-$root/desktop/macos-native/target}
export MACOSX_DEPLOYMENT_TARGET=11.0

for triple in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --locked --release --manifest-path "$manifest" --target "$triple"
  # The shared engine exports PDF, Obsidian ZIP and portable notes.
  cargo build --locked --release --manifest-path "$root/smd-core/Cargo.toml" --bin smd-engine --target "$triple"
done

app="$out/Reze.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create -output "$app/Contents/MacOS/Reze" \
  "$target/aarch64-apple-darwin/release/Reze" "$target/x86_64-apple-darwin/release/Reze"
lipo -create -output "$app/Contents/MacOS/smd-engine" \
  "$target/aarch64-apple-darwin/release/smd-engine" "$target/x86_64-apple-darwin/release/smd-engine"

# The agent tools, frozen per architecture (PyInstaller cannot cross-build and
# the locked native wheels are single-architecture).
agent_work=$(mktemp -d)
built=""
for spec in ${REZE_AGENT_PYTHON:-python3}; do
  # ARCH:PYTHON builds ARCH from a universal2 Python; plain PYTHON builds its own.
  case $spec in
    *:*) arch=${spec%%:*}; python=${spec#*:} ;;
    *) python=$spec; arch=$("$python" -c 'import platform; print(platform.machine())') ;;
  esac
  case $arch in arm64|x86_64) ;; *) echo "unexpected agent architecture: $arch" >&2; exit 1 ;; esac
  case " $built " in *" $arch "*) echo "two agent Pythons for $arch" >&2; exit 1 ;; esac
  "$python" -m venv --copies "$agent_work/venv-$arch"
  venv="$agent_work/venv-$arch/bin/python"
  # Thin the venv's interpreter to one architecture, so pip picks that
  # architecture's wheels and PyInstaller (and every Python it starts) runs
  # as it, under Rosetta for x86_64 on Apple silicon.
  for exe in "$agent_work/venv-$arch"/bin/python*; do
    if [ -f "$exe" ] && [ ! -L "$exe" ] && file -b "$exe" | grep -q 'Mach-O'; then
      archs=$(lipo -archs "$exe")
      if [ "$archs" != "$arch" ]; then
        lipo "$exe" -thin "$arch" -output "$exe.thin"
        mv "$exe.thin" "$exe"
        codesign --force --sign - "$exe"
      fi
    fi
  done
  real=$("$venv" -c 'import platform; print(platform.machine())')
  [ "$real" = "$arch" ] || { echo "agent Python for $arch runs as $real" >&2; exit 1; }
  # The locked agent dependencies, with any per-architecture overrides
  # (packaging/macos/agent-overrides-ARCH.txt replaces those packages).
  requirements="$root/packaging/linux/agent-requirements.lock"
  overrides="$root/packaging/macos/agent-overrides-$arch.txt"
  if [ -f "$overrides" ]; then
    "$venv" -I - "$requirements" "$overrides" "$agent_work/requirements-$arch.txt" <<'MERGE'
import re, sys
lock, overrides = (open(path, encoding="utf-8").read() for path in sys.argv[1:3])
out = sys.argv[3]
name = lambda line: re.match(r"[A-Za-z0-9_.-]+", line).group(0).lower().replace("_", "-")
replaced = {name(line) for line in overrides.splitlines() if line[:1].isalnum()}
kept, skipping = [], False
for line in lock.splitlines():
    if line[:1].isalnum():
        skipping = name(line) in replaced
    elif line[:1] == "#":
        skipping = False
    if not skipping:
        kept.append(line)
missing = replaced - {name(line) for line in lock.splitlines() if line[:1].isalnum()}
if missing:
    sys.exit(f"overrides name packages the lock does not have: {sorted(missing)}")
open(out, "w", encoding="utf-8").write("\n".join(kept) + "\n" + overrides)
MERGE
    requirements="$agent_work/requirements-$arch.txt"
  fi
  "$venv" -m pip install --disable-pip-version-check -q --require-hashes -r "$requirements"
  "$venv" -m pip install --disable-pip-version-check -q --require-hashes -r "$root/packaging/linux/agent-build-requirements.lock"
  # Every native extension must run as this architecture.
  find "$agent_work/venv-$arch/lib" -name '*.so' | while IFS= read -r so; do
    lipo -archs "$so" | tr ' ' '\n' | grep -qx "$arch" || { echo "agent $arch: $so is $(lipo -archs "$so")" >&2; exit 1; }
  done
  REZE_AGENT_NAME=reze "$venv" -m PyInstaller --noconfirm --log-level WARN \
    --distpath "$agent_work/dist-$arch" --workpath "$agent_work/build-$arch" "$root/desktop/agent-cli.spec"
  mkdir -p "$app/Contents/Resources/agent"
  cp -R "$agent_work/dist-$arch/reze" "$app/Contents/Resources/agent/$arch"
  # The frozen agent looks for the export engine beside itself.
  ln -s ../../../MacOS/smd-engine "$app/Contents/Resources/agent/$arch/smd-engine"
  built="$built $arch"
done
rm -rf "$agent_work"
mkdir -p "$app/Contents/Resources/bin"
cat > "$app/Contents/Resources/bin/reze" <<'LAUNCHER'
#!/bin/sh
# Reze's agent CLI; `reze mcp` is its stdio MCP server. Runs the build for
# this Mac (Apple silicon falls back to the Intel one under Rosetta).
self=$0
while [ -L "$self" ]; do
  link=$(readlink "$self")
  case $link in /*) self=$link ;; *) self=$(dirname "$self")/$link ;; esac
done
agent=$(cd "$(dirname "$self")/../agent" && pwd -P) || exit 1
if [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ] && [ -x "$agent/arm64/reze" ]; then
  exec "$agent/arm64/reze" "$@"
fi
if [ -x "$agent/x86_64/reze" ]; then
  exec "$agent/x86_64/reze" "$@"
fi
echo "reze: this Reze.app has no agent tools for $(uname -m)" >&2
exit 1
LAUNCHER
chmod 755 "$app/Contents/Resources/bin/reze"

cp "$root/desktop/brand/icon.icns" "$app/Contents/Resources/Reze.icns"
cp "$root/LICENSE" "$app/Contents/Resources/LICENSE.txt"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>dev.agichaos.reze</string>
  <key>CFBundleName</key><string>Reze</string>
  <key>CFBundleDisplayName</key><string>Reze</string>
  <key>CFBundleExecutable</key><string>Reze</string>
  <key>CFBundleIconFile</key><string>Reze</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${version%%-*}</string>
  <key>CFBundleVersion</key><string>${version}</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  <key>NSHumanReadableCopyright</key><string>MIT licence</string>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Note</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>reze</string><string>smd</string><string>fmd</string><string>md</string><string>markdown</string></array>
    </dict>
  </array>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app/Contents/MacOS/smd-engine"
# Inside out: every Mach-O of the frozen agents, any framework bundle they
# carry, then each agent executable, then the app that seals them all.
find "$app/Contents/Resources/agent" -type f ! -path '*.framework/*' | while IFS= read -r file; do
  if file -b "$file" | grep -q 'Mach-O'; then codesign --force --sign - "$file"; fi
done
find "$app/Contents/Resources/agent" -type d -name '*.framework' -prune | while IFS= read -r framework; do
  codesign --force --deep --sign - "$framework"
done
for arch in $built; do codesign --force --sign - "$app/Contents/Resources/agent/$arch/reze"; done
codesign --force --sign - "$app"
codesign --verify --strict --deep "$app"
lipo -archs "$app/Contents/MacOS/Reze"
for arch in $built; do
  echo "agent $arch: $(lipo -archs "$app/Contents/Resources/agent/$arch/reze")"
  "$app/Contents/Resources/agent/$arch/reze" mcp --help >/dev/null
done
"$app/Contents/Resources/bin/reze" mcp --help >/dev/null

stage=$(mktemp -d)
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
dmg="$out/Reze-$version-macos-universal.dmg"
rm -f "$dmg"
hdiutil create -quiet -volname "Reze $version" -srcfolder "$stage" -fs HFS+ -format UDZO -ov "$dmg"
rm -rf "$stage"
echo "$dmg"
