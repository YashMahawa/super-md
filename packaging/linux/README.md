# Linux packaging (native GTK edition)

Every format installs the same tree, staged by `stage.py`:
`/usr/bin/super-md` → `/usr/lib/super-md/` (app, engine, launchers, agent
tools, skill, MCP lock) plus the desktop entry, `.smd`/`.fmd` MIME types,
AppStream metadata and hicolor icons. `install-kind` tells the in-app
updater who installs updates.

| Format | Built by | Updates |
| --- | --- | --- |
| `.deb` + signed apt repo on GitHub Pages | `package.py deb`, `package.py apt-repo` | apt |
| `.rpm` (COPR) | `package.py rpm-spec` → `rpmbuild` | dnf |
| AUR `super-md-bin` | `package.py pkgbuild` (PKGBUILD + .SRCINFO) | pacman / AUR helper |
| Flatpak (optional) | `package.py flatpak` → `flatpak-builder` | flatpak |
| AppImage | `package.py appimage` (appimagetool 1.9.1) | in-app: download, verify the Ed25519-signed `SHA256SUMS-linux`, swap |
| tarball | `package.py tarball` | by hand; source for AUR/COPR/Flatpak |

The GTK app needs GTK ≥ 4.14 and Pango ≥ 1.56 (Debian 13, Ubuntu 25.04,
Fedora 41, Arch or newer). The AppImage uses the system's GTK.

## Build locally

```sh
export CARGO_TARGET_DIR=~/.cache/supermd-targets/target
cargo build --release --manifest-path desktop/linux-gtk/Cargo.toml
cargo build --release --manifest-path smd-core/Cargo.toml --bin smd-engine
for kind in tarball deb rpm-spec pkgbuild flatpak; do packaging/linux/package.py $kind --out dist/linux; done
packaging/linux/package.py appimage --out dist/linux --tool ~/.cache/supermd-tools/appimagetool-1.9.1-x86_64.AppImage
packaging/linux/package.py sums --dir dist/linux --key ~/.config/super-md-release/update-signing-ed25519.pem
```

## One-line installer

`install.sh` is published at `https://yashmahawa.github.io/super-md/install.sh`.
It uses the apt repository, COPR or the AUR when available and the
AppImage otherwise, sets up the MCP runtime, and offers to add the skill
and MCP server to detected agents. `--uninstall [--purge]` removes it all.
Test it without touching your HOME:

```sh
HOME=~/.cache/supermd-installer-test/h sh packaging/linux/install.sh --from dist/linux --yes
```

## Keys

- **Update signing (Ed25519):** public key `packaging/keys/update-signing.pub`
  (built into the app and the installer). The private key stays with the
  maintainer and in the `SUPERMD_UPDATE_SIGNING_KEY` secret.
- **apt repository (GPG):** `APT_GPG_PRIVATE_KEY` / `APT_GPG_PASSPHRASE`
  secrets; the public key is published as `apt/super-md-archive-keyring.gpg`.

## Publishing

`.github/workflows/linux-packages.yml` builds every format, installs each in a
clean container (Debian, Ubuntu, Fedora, Arch, AppImage + installer) and,
with `publish=true`, uploads to the release and updates the Pages apt repo:

```sh
gh workflow run linux-packages.yml -f tag=vX.Y.Z -f publish=true
```

AUR, COPR and Flathub take the files from the `aur-copr-flatpak` artifact:

```sh
# AUR (first time: create the package by pushing to the new repo)
git clone ssh://aur@aur.archlinux.org/super-md-bin.git && cp aur/{PKGBUILD,.SRCINFO} super-md-bin/ \
  && git -C super-md-bin commit -am "Update to X.Y.Z" && git -C super-md-bin push
# COPR
copr-cli build yashmahawa/super-md super-md-X.Y.Z-1.*.src.rpm
# Flathub: open a PR to flathub/flathub with dev.supermd.SuperMD.yml
```
