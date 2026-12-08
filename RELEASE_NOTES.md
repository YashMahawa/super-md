## Super MD is now Reze

Reze — fast native Markdown notes. Same app, new name, logo and website
([reze.vexlor.dev](https://reze.vexlor.dev)).

- **Linux:** the package is now `reze` (commands `reze` and `reze-agent`; `super-md` and `super-md-agent` keep working for this release). Existing apt, dnf and pacman setups move to it on the next update; running the one-line installer again also switches the repository entry to Reze's. Your notes, settings and agent setup carry over: `~/.config/super-md` and `~/.local/share/super-md` move to `…/reze` on the first start.
- **Android:** Reze installs as a new app (`dev.agichaos.reze`) next to Super MD, because Android cannot rename an installed app. Super MD cannot update itself to it: download the Reze APK below, open it and choose your notes folder again; your notes stay where they are. Settings start fresh. Once Reze has your folder, you can uninstall Super MD.
- `.smd` notes open as before.

**Beta, not a stable release.** This is the third beta of Super MD 0.7: the native Linux app and the Android app. v0.6.34 stays the latest stable release, and nothing on the stable channel updates to this beta by itself. Betas can have rough edges: keep a backup of notes you care about, and please report problems in [Issues](https://github.com/YashMahawa/reze/issues).

## What's new since beta 2

### Maths and PDF export
- **Maths never stays as raw LaTeX.** Reopening many tabs at once could make formulas time out and then show their TeX source for good (seen on large notes in beta 2). Formula jobs now share one bounded queue (on-screen first), and a failed formula is retried instead of being dropped, in Read, Live and tables.
- **PDF export no longer fails on** a bare `\displaystyle` or other empty style switches (`{\bf}`, `\sqrt[]{2}`), or on notes with `smd-chart` blocks, which are now drawn as static charts at their saved slider values.
- `\text{(or with }` keeps its spaces, and `|t|` inside table cells prints as an absolute value again (PDF and reader).
- Before exporting, Super MD offers the LaTeX review's safe repairs ("Repair & Export" or "Export anyway"). A failed export has **Show details** with the engine's readable error and the source it came from.
- **LaTeX repair no longer corrupts formulas.** In beta 2, applying "Enclose an inline formula missing dollar signs" to a formula in a table cell added one more `$` each time (`$$\dfrac{2a}{b}$`). Repairs are now safe to apply repeatedly, and a new repair, "Collapse repeated math dollar delimiters", fixes notes that were already damaged. Until you repair them, the reader and PDF export show those formulas properly instead of raw LaTeX or a stray `$`.

### App
- **Step decks in Markdown.** An `smd-steps` block can now hold plain Markdown: an optional `# Title`, an introduction, then one `## heading` per step whose body can include maths, pictures, GIFs, code, tables and diagrams. Steps show as slide-like cards with Previous/Next, swipe and keyboard navigation, and the expand button or F5 presents them full screen. PDF export prints every step in order. JSON decks still work.
- **Export to Obsidian** as a Markdown ZIP: one `.md` file per note plus an `assets/` folder. Step cards become collapsible callouts, and diagrams and charts become images.
- **Your reading place stays put** when you go full screen, resize the window, or switch theme or mode. In beta 2 it could jump to another section.
- **Your theme is no longer reset at startup.** Importing settings from the older Qt app could overwrite the theme you chose in the GTK app; a saved theme is now always kept.
- The custom colour picker follows your drag smoothly.
- **Commands in the quick switcher:** type `>` in Ctrl+P to list commands (export PDF, share, LaTeX repairs, light/dark theme, move to a new window, insert media) and every keyboard shortcut. The note menu shows the word and character counts and the reading time.
- YAML frontmatter shows as a small, quiet Properties block in Live, as it already did in Read.
- The themed PDF option uses your theme's accent colour.
- Settings › Custom theme has **Export template…** and **Authoring guide** again.
- **Folders** are a tree that folds and unfolds and remembers its state; folders without any note inside are hidden and reappear as soon as a note is added.
- **Recent notes** can be removed, pinned or cleared.
- **Image and diagram viewer**: edge-to-edge, with floating controls that fade away; zoom, Fit and 1:1. GIFs animate in the viewer too, a link to a picture opens it in the viewer, and a link to a missing picture or document no longer creates "name.gif.md".
- **Diagrams in the viewer look as they do on the page.** Themed SVG diagrams no longer show dark boxes in dark mode (or light ones in light mode) when opened in the viewer.
- **Memory** is handed back after closing notes (in one test, closing a large note dropped the app from 280 to 155 MB), and touchpad scrolling glides on at any scroll speed (now up to 500%).
- **Cloud MCP in one button**: Settings › AI agents › Cloud MCP › Get a link installs cloudflared if needed (no sudo; checked against Cloudflare's published SHA-256), starts a quick tunnel and shows a link to copy into claude.ai, ChatGPT or any MCP client. The same from a terminal: `super-md agent mcp --quick-tunnel --root ~/Notes`.
- `super-md agent export` finds the bundled engine on its own and exports notes with Mermaid diagrams and charts.

### Android

The Android app (0.7.0-beta.3) catches up with the Linux app:

- **Obsidian-style editing** in Live and Source: lists, tasks and quotes continue on Enter, brackets and maths pair up, a `/` command menu and `[[` note-link suggestions, and pasted links, YouTube cards, rich text and pictures handled the same way as on Linux.
- **Folders and Recent** work as on Linux: a folding folder tree that hides folders without notes, and Recent notes you can remove, pin or clear.
- **Immersive picture and diagram viewer** with pinch zoom, double-tap zoom and animated GIFs.
- The splash screen follows the app's theme, and GIFs pause when they are off screen or when system animations are turned off.

Install `Super-MD-0.7.0-beta.3-arm64-release.apk` below over 0.6.34 (it is signed with the same key, so your notes and settings stay). Its in-app updater follows stable releases only.

### Installing
- **One install at a time.** If an earlier AppImage install in `~/.local` would hide the apt, pacman or dnf package (it comes first in the launcher and on PATH), the installer moves it to `~/.local/share/super-md/old-user-install-DATE/` and says so. `install.sh --remove-user-install` does only that, and Settings › Updates offers **Use the package only** when it finds both.
- The installer never writes through a symlink: a `~/.local/bin/super-md` it did not create (for example a link to another app) is moved aside, not overwritten, and `--uninstall` leaves it alone.

## Install

**One line, any distribution** (uses your package manager where Super MD has a repository, otherwise the AppImage):

```sh
curl -fsSL https://yashmahawa.github.io/reze/install.sh | sh
```

On Debian, Ubuntu, Arch and Fedora this installs from the repositories, which carry this beta. Elsewhere it installs the latest *stable* AppImage; add `-s -- --version 0.7.0-beta.3` for this beta. Uninstall with `curl -fsSL https://yashmahawa.github.io/reze/install.sh | sh -s -- --uninstall` (add `--purge` to remove the MCP runtime and tokens too).

**Debian 13, Ubuntu 25.04 and newer (apt):**

```sh
sudo curl -fsSLo /usr/share/keyrings/super-md-archive-keyring.gpg https://yashmahawa.github.io/reze/apt/super-md-archive-keyring.gpg
sudo curl -fsSLo /etc/apt/sources.list.d/super-md.sources https://yashmahawa.github.io/reze/apt/super-md.sources
sudo apt update && sudo apt install super-md
```

**Arch Linux and derivatives (pacman):**

```sh
curl -fsSLo super-md.asc https://yashmahawa.github.io/reze/super-md.asc
sudo pacman-key --add super-md.asc
sudo pacman-key --lsign-key 7F2F4DE0749FCB6CF258F571E10363086D934BF4
printf '\n[super-md]\nSigLevel = Required\nServer = https://yashmahawa.github.io/reze/arch/$arch\n' | sudo tee -a /etc/pacman.conf
sudo pacman -Syu super-md
```

**Fedora 41, 42 and rawhide (dnf):**

```sh
sudo curl -fsSLo /etc/yum.repos.d/super-md.repo https://yashmahawa.github.io/reze/rpm/super-md.repo
sudo dnf install super-md
```

dnf asks once to import the key; check it matches the fingerprint above.

## Linux packages

| Format | Install by hand |
| --- | --- |
| `.deb` (Debian 13, Ubuntu 25.04 and newer) | `sudo apt install ./super-md_0.7.0-beta.3_amd64.deb` |
| `.rpm` (Fedora 41 and newer) | `sudo dnf install ./super-md-0.7.0.beta.3-1.fc42.x86_64.rpm` |
| pacman package (Arch) | `sudo pacman -U super-md-0.7.0beta.3-1-x86_64.pkg.tar.zst` |
| AppImage (any distribution with GTK 4.14+) | `chmod +x Super-MD-0.7.0-beta.3-x86_64.AppImage` and run it; it integrates and updates itself |
| Tarball | unpack `super-md-0.7.0-beta.3-x86_64.tar.gz` and run `usr/bin/super-md` (or `usr/bin/super-md desktop-integration`) |

`SHA256SUMS-linux` lists every file and is signed with Super MD's Ed25519 release key (`SHA256SUMS-linux.sig`, public key in `packaging/keys/update-signing.pub`). The AppImage's in-app updater and the installer both check that signature.

## Native GTK app (from beta 1)

See the [beta 1 notes](https://github.com/YashMahawa/reze/releases/tag/v0.7.0-beta.1) for the full feature list: Live, Source and Read modes with native LaTeX, Mermaid and SVG, Obsidian-style writing, tabs and quick switcher, 20 languages, export to `.smd`, Markdown and PDF, and AI agent integration.

## Known limits

- Needs **GTK 4.14+ and Pango 1.56+**: Ubuntu 25.04, Debian 13, Fedora 41, Arch, or newer. Ubuntu 24.04 LTS and Debian 12 cannot run it.
- x86_64 only.
- The AI agent tools need Python 3.10+.
- Coming later: AUR (`super-md-bin`), COPR and Flathub packages. Until then use the repositories above.
- The apt, pacman and dnf repositories have one channel, so they carry betas as well as stable releases.
- The AppImage and the in-app updater follow stable releases: a beta AppImage is offered the next stable release, not newer betas.
- This is a beta: back up notes you care about, and please report problems in Issues.
