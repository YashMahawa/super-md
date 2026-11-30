# Native desktop UI

The Qt/QML desktop migration lives in `desktop/`. Version 0.4.0 packages this
native desktop host using a self-contained one-directory PyInstaller build.
The installer retains application data separately; local per-user installs keep
the previous launcher and binary available for rollback. Published releases are
gated on CI and all platform installers, including the signed Android APK.

## Linux GTK experiment

The experimental Linux entry point lives in `desktop/linux-gtk`. Build it with
`cargo build --release --locked --manifest-path desktop/linux-gtk/Cargo.toml`
and run `supermd-linux path/to/note.md` from its target directory. It depends on
GTK 4.10 and Pango 1.56 or newer. The build bundles the same toolbar icon artwork as Qt using
`glib-compile-resources` and `rsvg-convert`. The shared `smd-document` crate produces
styled Markdown runs. GTK owns text shaping, selection, undo, and scrolling.
Source saves use a version-checked atomic replacement and reject an external
file edit instead of overwriting it. Portable SMD and legacy FMD open in the same
tab strip as Markdown. Portable saves preserve the original envelope format and
embedded assets. Ctrl+Tab switches tabs and Ctrl+W closes the current tab.

Live and Source share GTK's Markdown undo history. Live formats headings,
emphasis, strikethrough, callouts, and horizontal rules. It renders inline and
display LaTeX, tables, SVG, Mermaid, and local or embedded images near the
viewport. The active line reveals its Markdown. The code button on a table opens
its Markdown for editing in the same document. Find can reveal matches inside
projected content. Selecting or cutting rendered content copies the original
source, including its delimiters. Source highlights Markdown and LaTeX syntax.
The mode indicator uses a spring transition and follows GTK's animation
preference.

The reader paints callout boxes, tables, horizontal rules, native LaTeX,
attached or embedded raster images, SVG, and Mermaid. Inline math uses the
formula's typeset baseline and inline and display math scale with the reading
font. Copying a text selection that includes a rendered equation preserves its
LaTeX source. One unsupported expression leaves valid equations visible.
Offscreen images can release their textures and reload as the reader returns
to them. Double-click
an image in Read, Live, or the reading side of Split to open the full-window
viewer. Pinch follows the gesture immediately and prepares higher-resolution
detail once the gesture ends. Zoom buttons and Fit use a spring. F11 enters study
fullscreen and Esc restores the document chrome without reloading the note.
Mermaid uses the Rust Ondine compiler with an adaptive light/dark palette.
Unsupported diagrams retain a placeholder. Clickable Mermaid nodes and
embedded Mermaid images still need support. The PDF engine uses the same
compiler to export Mermaid as vector graphics. For LaTeX and PDF,
place the Rust `smd-engine` binary next to `supermd-linux` or set
`SUPERMD_ENGINE_PATH` to its absolute path. PDF export has controls for paper,
font, margins, text and paragraph spacing, page numbers, and the light theme.
The Export dialog also writes a compressed Portable SMD copy, Markdown with
adjacent images, or a single Markdown ZIP. ZIP export includes supported
Mermaid and SVG fences as linked vector images. Existing image files with
different contents are preserved, and exports cannot overwrite the open note.

Open a folder from the launcher or show the folder sidebar within a note.
Both keep a shared list of recently opened notes and let you pin entries.
Ctrl+N or Ctrl+Shift+N opens a separate window.
Drag tabs to change their order or drop one onto a different Super MD window.
Right-click a tab and choose Move to new window to give it its own window.
Edits and undo history move with the tab.
In Read and the Split preview, click an inline Markdown link to go to a
heading, open a linked workspace note in a tab, or open a web or email link.
In Live, hold Ctrl while clicking the link.
Use Ctrl+F to search the current document, F3 for the next match and Shift+F3
for the previous one. Search supports case, whole words, and regular
expressions. The sidebar provides a folder filter and a heading outline.
Use Ctrl+Shift+F or the Folder panel to search a folder, its subfolders, and
open tabs, including unsaved text. Workspace matches open the exact selection
in Source. Match case and diagram source are optional. Scans run off the GTK
thread, cancel on query changes, and skip embedded image data.
Reading appearance lets you choose a system font, text size, width, vertical
spacing, and touchpad scroll speed. Package `smd-core/fonts/Manrope.ttf` alongside
the GTK binary for the same default reading font as the Qt edition.
Each open tab has a 40–300% content zoom slider and editable percentage. The
zoom applies to text, tables, and math. You can also pinch on a note. The
viewport previews the scale during the gesture and reflows at the final zoom.
Ctrl++ and Ctrl+- change zoom and Ctrl+0 resets the current tab while keeping
the default reading size.

The Appearance pane offers light, dark, and black palettes, the bundled presets,
and import for Super MD theme JSON files. GTK applies palette colors and reader,
sidebar, and toolbar artwork. Images and diagrams have separate appearance
settings that also apply in the diagram viewer. Settings blur the document and
chrome behind the panel inside the application window.

Three interleaved runs per toolkit at `594419be` on 2026-11-29 measured the launch-to-visible
Read viewport and process-tree proportional memory 1.8 seconds after the first
frame, in the same isolated Linux Wayland session:

| Note | GTK | Qt preview at `8291965b` |
|---|---:|---:|
| Quantum Physics Markdown | 237 ms / 66.6 MiB | 520 ms / 562.1 MiB |
| DSA quiz 3 portable SMD | 272 ms / 66.3 MiB | 616 ms / 514.3 MiB |
| DM Major Notes portable SMD | 270 ms / 71.3 MiB | 630 ms / 560.5 MiB |

With all three GTK tabs open, the median time from handling a warm tab click to
GTK's next frame callback was 1.6–1.7 ms per tab. A sample embedded SVG decoded and
painted in 39 ms and a sample PNG in 82 ms at that revision.

The richer `fb3bf891` build measured the following in three interleaved runs
per toolkit on 2026-11-30. The first number is time to the first visible
reading frame. Memory is process-tree PSS 1.8 seconds later.

| Note | GTK | Qt preview at `8291965b` |
|---|---:|---:|
| Quantum Physics Markdown | 350 ms / 103.2 MiB | 656 ms / 566.3 MiB |
| DSA quiz 3 portable SMD | 318 ms / 101.9 MiB | 673 ms / 528.6 MiB |
| DM Major Notes portable SMD | 311 ms / 107.4 MiB | 638 ms / 604.8 MiB |

A same-session comparison against the early GTK preview `594419be` measured
8.2–9.3 MiB more memory on the richer build. This controls for variation between
the November 29 and November 30 runs.

On 2026-11-29, five paired launches on the same isolated Linux Wayland desktop
showed a 35,101-byte Markdown note in a median 697 ms with GTK and 1,669 ms
with the Qt preview at `3da42e36`. Median process-tree proportional memory
after drawing the note was 66.7 MiB and 232.7 MiB respectively. This compares
the two apps on plain Markdown Read. Rich rendering, Live editing, and workspace
features still need parity before these figures apply to a replacement build.

Five interleaved launches of the 218,516-byte `ECE.md` measured 753 ms to visible
page content and 107.6 MiB of settled proportional memory in GTK at `21f5285b`.
The installed Qt/WebEngine preview at `8291965b` measured 1,696 ms and 584.2 MiB. Memory
was sampled 1.8 seconds after visible content. This measures the first reading
viewport. GTK still needs complete rendering and editing parity across the note.

## Architecture

- PySide6 / Qt Quick provides native window management, tabs, file navigation,
  toolbars, settings, dialogs, sliders and keyboard shortcuts.
- The shared React/CodeMirror/KaTeX/Mermaid renderer remains inside a Qt WebEngine
  **document pane**. The application chrome is not HTML or a Tauri window. This
  is not a claim that the entire document renderer is browser-free.
- Rust `smd-engine` / Typst typesets PDFs; export does not print the DOM.
- Google's Material Color Utilities (maintained Python bindings) generates paired
  light and dark semantic roles. System mode accepts Qt/OS appearance events and
  optional local Material palette providers, with contrast checks. No specific
  desktop shell is required or branded in the app.
- Slow file, network, PDF and Python work runs off the UI thread. Saves and draft
  recovery have one ordered write queue shared by windows. Zoom-only updates
  reuse the unchanged parsed document. Motion can be disabled.

## Design references and licensing

Material 3 Expressive's shape changes, grouped choices, substantial slider handles
and motion are the reference, not a blanket promise that Qt's stock Material
style implements the entire Expressive specification:

- https://m3.material.io/
- https://doc.qt.io/qt-6/qtquickcontrols-material.html
- https://github.com/AvengeMedia/dank-qml-common (MIT; design reference)

The user's local Qt/QML desktop shell was inspected for visual behavior and
semantic color pairing. Its GPL source was **not copied** into these controls.
The skins in this project are independently implemented on native Qt Controls,
retaining keyboard input and accessibility behavior. The desktop icons are
Google's official Material Symbols Rounded SVGs at weight 600, imported by
`scripts/build-qt-icons.mjs` (Apache-2.0, pinned source and license bundled).
Qt/PySide redistribution needs the applicable Qt/PySide and bundled component
license notices and compliance checks when building installers.

## Development and verification

Use a project-local virtual environment and `desktop/requirements.txt`. Build the
shared document assets with `npm run build`, and build `smd-engine` using
`cargo build --manifest-path smd-core/Cargo.toml --bin smd-engine`.

```
desktop/.venv/bin/python desktop/main.py
desktop/.venv/bin/python -m unittest discover -s desktop -p 'test_*.py'
desktop/.venv/bin/python desktop/main.py --visual-smoke
```

Visual smoke uses isolated preferences and draft recovery. It checks the real
renderer, verifies the zoom field's height, and captures the application's own
presented pixels in system/light/dark/black, settings, font popup and narrow
window states. On a multi-monitor Wayland desktop, apply a compositor rule for
`dev.supermd.studio-test` to the laptop panel without stealing initial focus.
The entry point also prefers the laptop's Qt screen before showing the window.

## System integration

Super MD opens as an ordinary resizable window. Tiling/floating placement belongs
to the desktop compositor; do not install a forced-floating application rule.
Study fullscreen is explicit (Fullscreen / F11), Esc exits, and a maximized
window returns maximized. The default file manager remains unchanged.

Linux uses Qt's bundled XDG desktop portal theme for system file/folder pickers.
Folder selection checks for FileChooser portal v3+ asynchronously and reports
an unavailable system picker instead of opening an in-app folder browser.
Windows/macOS use the native Qt platform picker. The desktop entry supports
`inode/directory`; passing a local directory to `super-md` opens its sidebar.
Windows installs an Open folder with Super MD context-menu action. macOS handles
native file-open events and declares folder support to Launch Services.
Reference: https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.FileChooser.html

Tabs use native drag-and-drop for reorder, cross-window moves and detaching.
Window ownership is transferred only after the renderer's final edit snapshot;
Source undo/caret and bounded plot view metadata travel with the note. Shared
recovery has one owner per dirty note. Closed windows release their QML engine.
Rounded scroll indicators keep a fixed gutter and reveal only during scrolling
or gutter hover. See `docs/PLATFORM-PARITY.md` for Android interactions and the
remaining OS-adapter differences.

Remaining work includes complete OS sharing adapters and wider
interactive-feature regression coverage. The current
feature/agent format guide is `docs/AUTHORING.md`. Keep the
working published release available for rollback.
