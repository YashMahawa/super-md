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

## Versions and pre-releases

The version comes from `desktop/linux-gtk/Cargo.toml` (SemVer, e.g.
`0.7.0-beta.1`). Each format spells a pre-release so that it sorts before
its release (`stage.py`, checked by `test_packaging.py`):

| Where | `0.7.0-beta.1` becomes | Why |
| --- | --- | --- |
| tag, AppImage, tarball, file names | `0.7.0-beta.1` | SemVer; `~` is unsafe in GitHub asset names |
| `.deb` control `Version` | `0.7.0~beta.1` | dpkg sorts `~` first |
| RPM `Version` | `0.7.0~beta.1` (Release `1`) | rpm ≥ 4.10 sorts `~` first |
| AUR `pkgver` | `0.7.0beta.1` (`_upver` keeps the tarball name) | pacman ignores `~` and forbids `-`; a letter after the number sorts first |

The in-app updater (`app_pages.rs`) compares by SemVer precedence and asks
GitHub for the *latest* release, which is never a pre-release; releases
marked `prerelease` are ignored as well. So stable users are never offered
a beta, and a beta build is offered the next stable release (0.7.0 replaces
0.7.0-beta.1) but not newer betas: install those from the release page or
with `install.sh --version`.

Publish a beta as a GitHub pre-release so the previous stable stays
"Latest". The one-line installer's AppImage path follows "Latest"; pass
`--version 0.7.0-beta.1` to install a pre-release. The apt repository has a
single `stable` suite, so publishing a beta with `publish=true` puts it in
apt as well.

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
