# Linux packaging (native GTK edition)

Every format installs the same tree, staged by `stage.py`:
`/usr/bin/super-md` → `/usr/lib/super-md/` (app, engine, launchers, agent
tools, skill, MCP lock) plus the desktop entry, `.smd`/`.fmd` MIME types,
AppStream metadata and hicolor icons. `install-kind` tells the in-app
updater who installs updates.

| Format | Built by | Updates |
| --- | --- | --- |
| `.deb` + signed apt repo on GitHub Pages | `package.py deb`, `package.py apt-repo` | apt |
| `.rpm` + signed dnf repo on GitHub Pages | `package.py rpm-spec` → `rpmbuild`, `package.py rpm-repo` | dnf |
| pacman `super-md` + signed pacman repo on GitHub Pages | `package.py pkgbuild` (`arch/PKGBUILD`) → `makepkg`, `package.py pacman-repo` | pacman |
| AUR `super-md-bin` (coming later) | `package.py pkgbuild` (`aur/`: PKGBUILD + .SRCINFO) | AUR helper |
| COPR (coming later) | the source RPM | dnf |
| Flatpak (optional) | `package.py flatpak` → `flatpak-builder` | flatpak |
| AppImage | `package.py appimage` (appimagetool 1.9.1) | in-app: download, verify the Ed25519-signed `SHA256SUMS-linux`, swap |
| tarball | `package.py tarball` | by hand; source for the packages above |

## Install

Every route is a full desktop install: Super MD shows up in the app
launcher (GNOME, KDE, XFCE, Cinnamon…) with its hicolor icons, `.smd` and
`.fmd` get their MIME type with Super MD under "Open with", Super MD becomes
the default for `.smd` only when no other app claims it, and the desktop and
MIME caches are refreshed.

The easiest is the one-line installer; it picks the right repository below,
or the AppImage elsewhere:

```sh
curl -fsSL https://yashmahawa.github.io/super-md/install.sh | sh
```

All three repositories are signed with the same GPG key,
`7F2F 4DE0 749F CB6C F258  F571 E103 6308 6D93 4BF4`, published at
`https://yashmahawa.github.io/super-md/super-md.asc`.

**Debian 13, Ubuntu 25.04 and newer (apt):**

```sh
sudo curl -fsSLo /usr/share/keyrings/super-md-archive-keyring.gpg https://yashmahawa.github.io/super-md/apt/super-md-archive-keyring.gpg
sudo curl -fsSLo /etc/apt/sources.list.d/super-md.sources https://yashmahawa.github.io/super-md/apt/super-md.sources
sudo apt update && sudo apt install super-md
```

**Arch Linux and derivatives (pacman):**

```sh
curl -fsSLo super-md.asc https://yashmahawa.github.io/super-md/super-md.asc
sudo pacman-key --add super-md.asc
sudo pacman-key --lsign-key 7F2F4DE0749FCB6CF258F571E10363086D934BF4
printf '\n[super-md]\nSigLevel = Required\nServer = https://yashmahawa.github.io/super-md/arch/$arch\n' | sudo tee -a /etc/pacman.conf
sudo pacman -Syu super-md
```

(Or `sudo pacman-key --recv-keys 7F2F4DE0749FCB6CF258F571E10363086D934BF4`
if the key has reached your keyserver.) `pacman -Syu` keeps it updated.

**Fedora 41, 42 and rawhide (dnf):**

```sh
sudo curl -fsSLo /etc/yum.repos.d/super-md.repo https://yashmahawa.github.io/super-md/rpm/super-md.repo
sudo dnf install super-md
```

dnf asks once to import the key (check the fingerprint above). Packages are
signed (`gpgcheck=1`) and so is the repository metadata (`repo_gpgcheck=1`).

**AppImage:** `chmod +x Super-MD-*-x86_64.AppImage` and run it. On its first
start (and after each self-update) it adds itself to the launcher, icons and
file types under `~/.local/share`; `./Super-MD-….AppImage desktop-integration
--remove` takes that out again. `SUPERMD_NO_DESKTOP_INTEGRATION=1` opts out.

**Tarball:** unpack it anywhere (e.g. `~/.local/opt`) and run
`usr/bin/super-md`, or `usr/bin/super-md desktop-integration` to add it to
the launcher without starting it.

Uninstall what the installer set up, including the repository configuration
and its key: `curl -fsSL https://yashmahawa.github.io/super-md/install.sh | sh -s -- --uninstall`.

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
| pacman / AUR `pkgver` | `0.7.0beta.1` (`_upver` keeps the tarball name) | pacman ignores `~` and forbids `-`; a letter after the number sorts first |

The in-app updater (`app_pages.rs`) compares by SemVer precedence and asks
GitHub for the *latest* release, which is never a pre-release; releases
marked `prerelease` are ignored as well. So stable users are never offered
a beta, and a beta build is offered the next stable release (0.7.0 replaces
0.7.0-beta.1) but not newer betas: install those from the release page or
with `install.sh --version`. The package repositories have one channel, so
apt, pacman and dnf users get whatever was published last, betas included.

Publish a beta as a GitHub pre-release so the previous stable stays
"Latest". The one-line installer's AppImage path follows "Latest"; pass
`--version 0.7.0-beta.2` to install a pre-release AppImage. The apt, pacman
and dnf repositories have a single channel, so publishing a beta with
`publish=true` puts it in all three. Each keeps the newest three versions.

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
With root (or sudo/doas) it adds the matching signed repository and installs
the package: apt on Debian/Ubuntu, pacman on Arch and derivatives (the
`[super-md]` section in `/etc/pacman.conf` plus a locally signed key), dnf on
Fedora (`/etc/yum.repos.d/super-md.repo`). It checks the repository key's
fingerprint before trusting it. Anywhere else, or with `--appimage` /
`--version`, it installs the AppImage in `~/.local` with a full desktop
integration. It then sets up the MCP runtime and offers to add the skill and
MCP server to detected agents. `--uninstall [--purge]` removes the package,
the repository configuration and key, the user desktop entries and the
`.smd` default it set.

A per-user AppImage install would shadow a system package (`~/.local/bin`
comes first on PATH and `~/.local/share/applications` overrides the system
menu entry), so after a package install the installer moves an earlier user
install aside into `~/.local/share/super-md/old-user-install-DATE/`;
`--remove-user-install` does only that, and the app's Settings › Updates
offers the same when it finds both. The installer never writes through a
symlink: a `~/.local/bin/super-md` it did not write is moved aside, not
overwritten, and `--uninstall` leaves it alone. Test it without touching your HOME:

```sh
HOME=~/.cache/supermd-installer-test/h sh packaging/linux/install.sh --from dist/linux --yes
```

CI installs from local repositories signed with a throwaway key through
`SUPERMD_TEST_PAGES=file://…` and `SUPERMD_TEST_REPO_KEY=<fingerprint>`.

## Keys

- **Update signing (Ed25519):** public key `packaging/keys/update-signing.pub`
  (built into the app and the installer). The private key stays with the
  maintainer and in the `SUPERMD_UPDATE_SIGNING_KEY` secret.
- **Repositories (GPG, ed25519, `7F2F4DE0749FCB6CF258F571E10363086D934BF4`):**
  the `APT_GPG_PRIVATE_KEY` / `APT_GPG_PASSPHRASE` secrets sign the apt
  repository, the pacman packages and database, and the RPMs and dnf
  metadata. The public key is published as `super-md.asc` (and
  `apt/super-md-archive-keyring.gpg`); `install.sh` pins its fingerprint, so
  update `REPO_KEY` there if the key is ever rotated.

## Publishing

`.github/workflows/linux-packages.yml` builds every format, installs each in
clean containers from locally signed repositories and through `install.sh`
(Debian, Ubuntu, Arch, Fedora 41/42/rawhide, AppImage and tarball,
including the desktop integration), and, with `publish=true`, uploads to the
release and updates the Pages site:

```
site/install.sh, site/super-md.asc
site/apt/…                       dists/stable (InRelease), pool/
site/arch/x86_64/                super-md.db(.sig), super-md.files(.sig), *.pkg.tar.zst(.sig)
site/rpm/super-md.repo
site/rpm/fedora/x86_64/          *.rpm (rpmsign), repodata/repomd.xml(.asc)
```

```sh
gh workflow run linux-packages.yml -f tag=vX.Y.Z -f publish=true   # the tag must match Cargo.toml
gh workflow run linux-packages.yml -f tag=vX.Y.Z -f publish=false  # dry run of the dispatched branch
```

Coming later: AUR, COPR and Flathub take the files from the
`aur-copr-flatpak` artifact (AUR registration is closed for now and the COPR
account is not set up yet):

```sh
# AUR (first time: create the package by pushing to the new repo)
git clone ssh://aur@aur.archlinux.org/super-md-bin.git && cp aur/{PKGBUILD,.SRCINFO} super-md-bin/ \
  && git -C super-md-bin commit -am "Update to X.Y.Z" && git -C super-md-bin push
# COPR
copr-cli build yashmahawa/super-md super-md-X.Y.Z-1.*.src.rpm
# Flathub: open a PR to flathub/flathub with dev.supermd.SuperMD.yml
```
