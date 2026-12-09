**Beta, not a stable release.** This is the fourth beta of 0.7: the native Linux app and the Android app. v0.6.34 stays the latest stable release, and nothing on the stable channel updates to this beta by itself. Keep a backup of notes you care about, and please report problems in [Issues](https://github.com/YashMahawa/reze/issues).

## Super MD is now Reze

Reze — fast native Markdown notes. Same app, new name, logo and website: [reze.vexlor.dev](https://reze.vexlor.dev).

- **Linux:** the package is now `reze`, with the commands `reze` and `reze-agent` (`super-md` and `super-md-agent` keep working for this release). apt, dnf and pacman setups from Super MD move to `reze` on their next update, with nothing to change by hand; running the one-line installer again also switches the repository entry to Reze's. Super MD AppImages update themselves into Reze.
- **Your notes and settings carry over.** On the first start `~/.config/super-md`, `~/.local/share/super-md` and `~/.cache/super-md` move to `…/reze`, with a link left under the old name. If both already exist, nothing is overwritten. Agent setups and `.smd` notes work as before.
- **Android:** Reze installs as a new app (`dev.agichaos.reze`) beside Super MD, because Android cannot rename an installed app, and Super MD cannot update itself into it. Install the Reze APK below, open it and choose your notes folder again: your notes stay where they are, and settings start fresh. Once Reze has your folder you can uninstall Super MD.

## What's new since beta 3

### Reading, zoom and layout (Linux)
- **Zoom magnifies the page like a PDF** and keeps it sharp; a magnified page no longer opens with its line starts cut off, and a settled zoom-out re-fits wide blocks.
- Wide tables balance their columns and wrap prose before scrolling; long code lines wrap in Read; wide equations scroll sideways (breaking them onto lines is optional) and are never clipped.
- Split keeps the edited block steady, marks it in the preview, fits pictures on first layout and reflows when the sidebar opens or closes. Step decks no longer freeze Split, and the presenter lays each step out for its content.
- Read keeps its place when the note changes under it, shows the text cursor only over text, and its selection hugs each line.
- Line breaks inside table cells show in Read and Live.

### Maths and diagrams
- Long maths notes use much less memory; Live typesets each formula once, shows formulas right away above 100% zoom, and lines with tall inline fractions no longer touch.
- Dark pages invert only a diagram's neutral greys; themed diagrams keep their own palette on light pages, plot areas stay clear and lines keep their contrast.
- PDF export wraps long code and formulas instead of shrinking them, and prints `|t|` in tables correctly.

### Copy and menus
- Right-click copies pictures, GIFs, tables, code and formulas everywhere, with a Copied toast. Code blocks get a header with a one-click copy button; copy buttons work on the first click, also beside narrow tables and over tall pictures.
- Context menus open at full height.

### Themes
- Theme colour swatches, multicolour palettes with quiet background patterns, and Material 3 tonal surfaces for every accent (including the secondary and tertiary roles, as on Android).

### Stability (Linux)
- Page Up/Down no longer abort the app in Live and Read; Live no longer crashes when the pointer lands just under a line; switching between Live and other modes is safer.
- A file dropped in a margin or below the text lands at the nearest place.
- Recent notes skip scratch files.

### Agents
- Agents can see the open note, its visible section and the selection (`view_current`, optionally with an image).

### Android
- Split shows the reader beside Live with linked scrolling (tablets).
- Read matches Linux for tables, callouts, wide content, pictures and properties; step cards, note tools and Obsidian export.
- Tap a picture or diagram in Live to open the viewer; long-press a link for a preview card.

## Install

**One line, any distribution** (your package manager where Reze has a repository, otherwise the newest AppImage, betas included):

```sh
curl -fsSL https://yashmahawa.github.io/reze/install.sh | sh
```

Uninstall with `curl -fsSL https://yashmahawa.github.io/reze/install.sh | sh -s -- --uninstall` (add `--purge` to remove the MCP runtime and tokens too).

**Debian 13, Ubuntu 25.04 and newer (apt):**

```sh
sudo curl -fsSLo /usr/share/keyrings/reze-archive-keyring.gpg https://yashmahawa.github.io/reze/apt/reze-archive-keyring.gpg
sudo curl -fsSLo /etc/apt/sources.list.d/reze.sources https://yashmahawa.github.io/reze/apt/reze.sources
sudo apt update && sudo apt install reze
```

**Arch Linux and derivatives (pacman):**

```sh
curl -fsSLo reze.asc https://yashmahawa.github.io/reze/reze.asc
sudo pacman-key --add reze.asc
sudo pacman-key --lsign-key 7F2F4DE0749FCB6CF258F571E10363086D934BF4
printf '\n[reze]\nSigLevel = Required\nServer = https://yashmahawa.github.io/reze/arch/$arch\n' | sudo tee -a /etc/pacman.conf
sudo pacman -Syu reze
```

**Fedora 41, 42 and rawhide (dnf):**

```sh
sudo curl -fsSLo /etc/yum.repos.d/reze.repo https://yashmahawa.github.io/reze/rpm/reze.repo
sudo dnf install reze
```

dnf asks once to import the key; check it matches the fingerprint `7F2F 4DE0 749F CB6C F258 F571 E103 6308 6D93 4BF4` (the same key as before, now also named for Reze).

**Android 8 or newer (ARM64):** `Reze-0.7.0-beta.4-arm64-release.apk` below.

## Linux packages

| Format | Install by hand |
| --- | --- |
| `.deb` (Debian 13, Ubuntu 25.04 and newer) | `sudo apt install ./reze_0.7.0-beta.4_amd64.deb` |
| `.rpm` (Fedora 41 and newer) | `sudo dnf install ./reze-0.7.0.beta.4-1.fc42.x86_64.rpm` |
| pacman package (Arch) | `sudo pacman -U reze-0.7.0beta.4-1-x86_64.pkg.tar.zst` |
| AppImage (any distribution with GTK 4.14+) | `chmod +x Reze-0.7.0-beta.4-x86_64.AppImage` and run it; it integrates and updates itself |
| Tarball | unpack `reze-0.7.0-beta.4-x86_64.tar.gz` and run `usr/bin/reze` (or `usr/bin/reze desktop-integration`) |

`Super-MD-0.7.0-beta.4-x86_64.AppImage` is the same AppImage under its old name, so Super MD AppImages can update themselves; you do not need it for a new install.

`SHA256SUMS-linux` lists every file and is signed with the Ed25519 release key (`SHA256SUMS-linux.sig`, public key in `packaging/keys/update-signing.pub`). The AppImage's in-app updater and the installer both check that signature.

## Known limits

- Needs **GTK 4.14+ and Pango 1.56+**: Ubuntu 25.04, Debian 13, Fedora 41, Arch, or newer. Ubuntu 24.04 LTS and Debian 12 cannot run it.
- x86_64 only on Linux; ARM64 only on Android.
- Windows and macOS stay on 0.6.34 until their native apps land.
