<p align="center">
  <img src="public/brand-mark-fixed.svg" width="72" height="72" alt="Super MD">
</p>

<h1 align="center">Super MD</h1>

<p align="center">
  Your notes. More possibilities.<br>
  A native Markdown workspace for reading, writing, and learning.
</p>

<p align="center">
  <a href="https://github.com/YashMahawa/super-md/releases/latest">Download</a> ·
  <a href="#see-it-in-action">Demo</a> ·
  <a href="docs/AUTHORING.md">Authoring guide</a> ·
  <a href="#build-and-contribute">Build from source</a> ·
  <a href="LICENSE">MIT License</a>
</p>

Super MD brings expressive native controls, focused reading, and interactive study tools to ordinary Markdown. Open a file or folder and get started—no vault, import process, account, or proprietary note database.

Write in `.md`. Carry a note and its images together in a losslessly compressed `.smd`. Export a properly typeset PDF when it is time to share.

## Native reader experiment

On desktop, run `super-md --native-reader note.md` to open a compatible
Markdown note in the Qt text surface. Selection, find, heading navigation,
zoom, and reading position work there without starting a Chromium renderer.
Editing, export, portable notebooks, custom themes, and advanced Markdown use
the full reader. **Open full reader** in the note context menu also switches
the window to the full reader. Choose **Read** again on a compatible note to
release the full reader and return to native rendering.

The desktop experiment uses the same project formats and does not migrate
notes. Android still uses the shared reader. Use an isolated data profile when
trying an experimental build alongside the normal installation.

## See it in action

https://github.com/user-attachments/assets/471e6025-3ce8-4daf-ba2b-ee66b53b006a

**[Watch or download the walkthrough](https://github.com/YashMahawa/super-md/releases/download/v0.5.1/super-md-demo.mp4)** — 2 minutes 39 seconds, 1440p, with narration. Explore themes, fonts, reading modes, images, interactive graphs, search, Python, PDF options, LaTeX repair, and independent windows.

### A workspace that moves with you

Hold and drag to reorder tabs, move a note between desktop windows, or detach it into a new window. Bring it back without losing the note's assets or editing state. Moving the last tab out retires the empty window.

![Detach a note into a second desktop window and merge it back](docs/media/desktop-multiwindow.gif)

### Notes that can run the example

Execute trusted Python cells directly from the note. A single code container keeps Copy, Run, and the result together. NumPy and Matplotlib support worked examples and generated figures, including static 3D plots.

![Run a Python example and view its output inside the note](docs/media/desktop-python.gif)

Code runs only when you press **Run**, never when opening a note or exporting it. A separate worker is not a security sandbox; run only code you trust.

### The same notes on Android

Native Material 3 Expressive controls, a compact phone workspace, and layouts that adapt to larger Android windows. Open ordinary files or a self-contained SMD note, then navigate and study without a desktop-sized interface squeezed onto a phone.

<table>
  <tr>
    <td width="33%" align="center"><strong>Focused reading</strong></td>
    <td width="33%" align="center"><strong>A navigable outline</strong></td>
    <td width="33%" align="center"><strong>Tools within reach</strong></td>
  </tr>
  <tr>
    <td valign="top"><a href="docs/media/android-reading.jpg"><img src="docs/media/android-reading.jpg" width="100%" alt="Android reading view with a themed callout, equations, and a worked table"></a></td>
    <td valign="top"><a href="docs/media/android-outline.jpg"><img src="docs/media/android-outline.jpg" width="100%" alt="Android contents drawer with a collapsible heading outline and recent notes"></a></td>
    <td valign="top"><a href="docs/media/android-note-tools.jpg"><img src="docs/media/android-note-tools.jpg" width="100%" alt="Android note menu with LaTeX repair, search, rename, sharing, and settings"></a></td>
  </tr>
</table>

## More than a Markdown reader

### Native controls, considered appearance

- **Expressive Material styling:** rounded controls, coordinated semantic colors, clear selected states, purposeful motion, and a motion-off setting.
- **Your theme, your paper:** system colors or chosen accents; tinted light, dark, and pure-black themes; separate fullscreen appearance.
- **Images that fit the theme:** optional accent-aware recolouring for photos and SVGs, dark-theme inversion, or readable backing/edges that preserve original colours. Viewing adjustments never rewrite assets or change PDF output.
- **Typography you can choose:** searchable font selection, private TTF/OTF imports, and bundled Manrope, Roboto, Noto Sans, Noto Serif, and JetBrains Mono. Imported fonts can also be used for PDF export.
- **A layout that fits:** percentage-based reading width, adjustable text size and vertical spacing, and settings that persist across sessions.

Desktop uses native Qt Quick/QML controls; Android uses native Kotlin/Jetpack Compose Material 3 Expressive. Both share the document engine. The desktop document pane uses Qt WebEngine and Android uses the system WebView; the app is not an Electron or Tauri desktop host.

### Reading without the surrounding noise

- **Distraction-free fullscreen** with a compact overlay bar and controls that hide while reading. Desktop supports F11 and Escape.
- **Page-style zoom:** magnify the document without scaling the toolbar or repeatedly rewrapping paragraphs. A remembered centre lock prevents horizontal drift during scrolling and zooming; unlock it for free two-finger panning. Image and graph cameras remain independent.
- **Independent image viewing:** open an image, zoom toward a point, and pan it without changing the note's text size.
- **An automatic contents outline:** headings become a collapsible, scrollable navigation tree—even when the note has no handwritten contents links. Fullscreen can show the outline as an overlay.
- **Find in the rendered note:** highlighted matches, directional navigation, case matching, and Source-mode replacement. Internal heading links and existing wiki-style heading links are understood.
- **Source-aware copying:** copy Markdown and LaTeX from reading content; code blocks have their own Copy control.

### Writing, editing, and recovery

- **Live, Source, Read, and Split:** read comfortably, edit Markdown directly, or compare source and output. Split is available on desktop and sufficiently large Android windows.
- **Block editing in Live mode:** double-click a block to edit, scroll within the editor, and leave with an outside click or Escape.
- **Everyday file tools:** open and close folders, rename notes, hover file-path hints on desktop, recent notes, and system file/folder pickers.
- **Undo and redo:** UI controls and keyboard shortcuts. Existing notes autosave by default, drafts recover across restarts, and empty untitled notes are discarded.
- **Images without ceremony:** paste, pick, or drag and drop; replace or remove an image; insert links with readable titles and optional video thumbnails.
- **Writing assistance:** optional offline English spelling and basic grammar suggestions, excluding code, links, and math. Suggestions do not upload or automatically rewrite note text.

### Repair copied LaTeX—with a review, not a blind rewrite

**Fix LaTeX** finds repairable issues such as missing math delimiters, alternate enclosing forms, unfinished fences, and selected brace or environment mistakes. Review the proposed source changes, select what to apply, and undo afterward if needed.

The same repair logic runs on desktop and Android. Code, URLs, currency, and already-valid math are protected. Ambiguous prose, unsupported commands, and arbitrary TeX macros are not guessed. See the [math repair and gesture guide](docs/GESTURES-AND-MATH-REPAIR.md).

### Study tools inside the document

- **Math and technical notes:** inline and display LaTeX, syntax-highlighted code, GFM tables, task checkboxes, links, and Unicode text.
- **Callouts with clear visual identity:** notes, tips, questions, warnings, examples, and solutions, with themed surfaces and matching icons.
- **Answer reveal and code folding:** hide a worked answer until you are ready; collapse long code without removing it from the note or PDF.
- **Diagrams and figures:** Mermaid, inline SVG, relative images, and figures produced by explicitly run Python cells.
- **Interactive 2D graphs:** multiple colored curves, parameter sliders, focal zoom and pan, an optional grid, and coordinate probing within the graph canvas. Graph interaction stays separate from document zoom.
- **Local Python:** choose an interpreter or virtual environment on desktop; Android includes Python, NumPy, and Matplotlib in an app-owned worker. Static Matplotlib 3D figures remain supported; interactive 3D charts are not included.

### PDFs built for the page, not the browser DOM

PDF export uses an embedded **Rust / Typst / MiTeX typesetting engine**, not a browser print dialog or a screenshot of the document DOM. It lays out text, math, and tables for the chosen paper size independently of the reading pane.

- Paper sizes, margins, document font, type size, line and paragraph spacing, and optional page numbers.
- Optional light Material-themed paper; off by default. Colored callouts remain meaningful in the standard export too.
- Wrapping, paginated tables with repeated headers; equations fitted to the available width.
- Clickable internal heading destinations and PDF outline navigation.
- Prepared Mermaid/SVG diagrams, embedded or local images, current chart values, and figures from Python cells you have run.
- The same remembered PDF options for **Export** and **Share**, rather than separate settings to keep in sync.

Typesetting works offline without an external Typst installation or browser print layout. Math support is not a full TeX distribution: unsupported constructs produce a visible error rather than a silently incomplete PDF. Graphs are exported as static figures; code is never run implicitly.

### Portable files, not a locked-in library

| Format | Use it for |
|---|---|
| `.md` | Ordinary UTF-8 Markdown, with companion assets where needed |
| `.smd` | One editable, shareable file containing Markdown and image assets |
| `.pdf` | A typeset document with static figures and navigable headings |

Legacy portable `.fmd` and older text `.smd` notes remain readable. Portable assets never become a wall of binary data in the Source editor. Export and platform sharing handlers make it easy to move notes without signing into a service.

The binary-safe **CLI** exposes bounded Markdown reads, metadata, and individual assets separately—useful for scripts and AI agents. It never downloads images or executes note code implicitly.

```sh
smd-engine inspect lesson.smd
smd-engine read lesson.smd --offset 0 --limit 16000
smd-engine assets lesson.smd
smd-engine extract lesson.smd assets/figure.svg figure.svg
smd-engine pack lesson.md lesson.smd
smd-engine export lesson.smd lesson.pdf
```

See the [authoring guide](docs/AUTHORING.md) for supported syntax, runnable examples, portable-file limits, and GUI versus headless export capabilities.

### Work with an agent in the same note

Connect a local or remote MCP client to open tabs, including unsaved edits, on
Android and desktop. Choose a connected device, read the current visible
Markdown and diagram source, inspect a viewport snapshot, search a section, or
apply a targeted edit with a revision check. Large SVG bodies and image bytes
stay out of ordinary text responses.

The desktop CLI creates and edits MD/SMD files, replaces individual assets, and
exports documents without a custom Python script. Live access also offers the
app's PDF controls and LaTeX repair. Settings provides connection and pairing
instructions; see the [CLI and MCP guide](docs/AGENT-INTERFACE.md).
Downloadable setup instructions also include an [agent skill](docs/skills/super-md/SKILL.md)
with recipes for viewport screenshots, exact Markdown, original SVGs, diagram
images and safe edits. Agents can attach new images to portable notes, while
the live CLI can extract originals or save individual diagram images.

Access is off by default. Local connections stay on loopback; cloud devices
connect outward to an authenticated relay. Pairing files and connector URLs
are private credentials. The relay keeps no document database.

### Built around local work

Notes stay local. Folder access uses operating-system permissions, remote-image loading requires consent, and update checks can be disabled. Viewport-aware document rendering, bounded caches, and background workers are designed to keep large notes responsive without making a second note database. See [large-note performance](docs/LARGE-NOTE-PERFORMANCE.md) for implementation details and limits.

Pin important recent notes, continue from saved reading positions, and restore the last workspace or start blank. Native file/provider notifications keep open tabs, recents and folder listings in sync with external renames and deletions, without a polling loop; unsaved deleted content stays recoverable.

Pinned notes show a small indicator, not a permanent action button on every row. Right-click a recent note on desktop or long-press it on Android to pin or unpin.

Android supports independent app windows and drag-reordering tabs where the device permits it; wider windows can use Split mode and foldable-aware layouts. Desktop adds drag transfer between windows. See [platform behavior](docs/PLATFORM-PARITY.md) for the differences rather than assuming identical operating-system capabilities.

Custom theme files style native controls and the reader: light/dark palettes, code/callout colors, typography, corners, adjustable paw/grid patterns and faded vector or image artwork across the reader, sidebar and top bars. SVG, PNG, JPEG and WebP assets travel inside one portable theme file, with placement and visibility controls. Import, export and share themes between desktop and Android. Export a template and edit it yourself or with an AI. Static artwork is validated, not executable CSS or remote content. See the [theme authoring guide](docs/THEMING.md) and [example themes](public/themes).

## Make it your own

Themes can change the whole workspace—not just an accent colour. Combine
separate reader, sidebar and toolbar artwork with coordinated light/dark
palettes. Style Python source, output, Run buttons, table headers, row stripes,
callouts and code syntax independently, while keeping readable text and familiar
controls. Theme files import and share between desktop and Android.

<table>
  <tr>
    <td width="33%"><strong>Thor · Comic doodles</strong><br>Slate reading paper, burgundy chrome and warm brass.</td>
    <td width="33%"><strong>Spider-Man · Web of ink</strong><br>Painted artwork, navy surfaces and dusty rose controls.</td>
    <td width="33%"><strong>Doom · Illustrated</strong><br>Silver-sage paper, emerald actions and antique gold.</td>
  </tr>
  <tr>
    <td><a href="docs/media/themes/thor-comic-dark.png"><img src="docs/media/themes/thor-comic-dark.png" width="100%" alt="Thor comic doodles custom theme with dark slate reading area and burgundy sidebar"></a></td>
    <td><a href="docs/media/themes/spider-man-ink-dark.png"><img src="docs/media/themes/spider-man-ink-dark.png" width="100%" alt="Spider-Man custom theme with painted reader artwork, navy paper and rose controls"></a></td>
    <td><a href="docs/media/themes/doom-illustrated-light.png"><img src="docs/media/themes/doom-illustrated-light.png" width="100%" alt="Doctor Doom custom theme with faded illustrations, light sage paper and emerald buttons"></a></td>
  </tr>
</table>

These are real desktop captures of user-configured themes, not UI mockups.
Artwork visibility is adjustable independently from text and controls. Character
examples are unofficial visual demonstrations, not bundled licensed artwork.
See [artwork credits](docs/media/themes/ARTWORK.md).

### A lighter kind of study desk

Lazy Sunday cats combines clearly visible illustrated poses with lavender paper,
lilac chrome, violet actions, aubergine Python source and apricot output. The example
below shows an actual Python run—not a mocked result. Background visibility is
adjustable, and the complete [cat theme](public/themes/lazy-sunday-cats.supermd-theme.json)
can be imported and shared on desktop or Android.

![Lazy Sunday cats light theme showing readable tables, Python source, a peach Run button and its real output](docs/media/themes/lazy-sunday-light.png)

Start with [Study desk](public/themes/study-desk.supermd-theme.json), or export
your current theme and give the [theme authoring guide](docs/THEMING.md) to an AI.
The supported format is bounded JSON—not arbitrary executable CSS—so fonts,
gestures, notes and PDF layout stay under your control. The independent component
controls require 0.6.3 or newer.

## Download

Get the verified installers for your platform from the **[latest GitHub Release](https://github.com/YashMahawa/super-md/releases/latest)**.

| Platform | Packages |
|---|---|
| Linux x86-64 | [AppImage](https://github.com/YashMahawa/super-md/releases/latest) (`Super-MD_*_amd64.AppImage`) · [DEB](https://github.com/YashMahawa/super-md/releases/latest) (`Super-MD_*_amd64.deb`) · [RPM](https://github.com/YashMahawa/super-md/releases/latest) (`Super-MD-*-1.x86_64.rpm`) |
| Windows x64 | [Installer](https://github.com/YashMahawa/super-md/releases/latest) (`Super-MD_*_x64-setup.exe`) |
| macOS Apple silicon | [DMG](https://github.com/YashMahawa/super-md/releases/latest) (`Super-MD_*_aarch64.dmg`) |
| macOS Intel | [DMG](https://github.com/YashMahawa/super-md/releases/latest) (`Super-MD_*_x64.dmg`) |
| Android 8+ / ARM64 | [Signed release APK](https://github.com/YashMahawa/super-md/releases/latest) (`Super-MD-*-arm64-release.apk`) |

Release checksums ([`SHA256SUMS`](https://github.com/YashMahawa/super-md/releases/latest/download/SHA256SUMS)) are included. macOS packages are ad-hoc signed, not notarized; Windows installers are not code-signed. Android installation requires the normal system approval. For Linux graphics or AppImage mounting issues, read [graphics diagnostics](docs/GRAPHICS-DIAGNOSTICS.md).

On Fedora, including niri sessions, Super MD puts the window controls in its toolbar. Drag the empty space in the toolbar to move the window.

Settings includes the installed version, update checks, and optional automatic downloads. Updates are verified before becoming installable; installation remains your choice. See [update behavior](docs/UPDATES.md).

## Build and contribute

The project combines a shared React / TypeScript document renderer with native Qt Quick and Android Compose shells, plus the Rust PDF and portable-file engine. The desktop shell does not depend on the legacy Electron or Tauri hosts retained in the repository.

Start with the [development guide](docs/DEVELOPMENT.md), [note format](FORMAT.md), and [authoring reference](docs/AUTHORING.md). Changes to shared rendering should be checked on desktop and Android; changes to PDF preparation should also cover the native engine.

<details>
<summary>Desktop quick start</summary>

Node 20+, Rust stable, and Python 3.13 are required. Install the pinned desktop dependencies into a virtual environment.

```sh
npm ci
python -m venv desktop/.venv
desktop/.venv/bin/python -m pip install -r desktop/requirements-build.txt
npm run build
cargo build --locked --release --manifest-path smd-core/Cargo.toml --bin smd-engine
desktop/.venv/bin/python desktop/main.py
```

</details>

<details>
<summary>Useful desktop shortcuts</summary>

Use Ctrl on Linux/Windows and Command on macOS where supported.
View and change desktop bindings in Settings → Keyboard shortcuts.

| Shortcut | Action |
|---|---|
| Ctrl/Command+T | New tab |
| Ctrl/Command+W | Close tab |
| Ctrl/Command+Shift+T | Reopen closed tab |
| Ctrl/Command+Tab | Next tab |
| Ctrl/Command+O / S | Open / Save |
| Ctrl/Command+F | Find; Source also supports replace |
| Ctrl/Command+Z / Y (Shift+Z on macOS) | Undo / Redo |
| Ctrl/Command++ / − / 0 | Content zoom / reset |
| Ctrl/Command+N or Shift+N | New window |
| F11 / Escape | Enter / leave fullscreen |

</details>

## License

Super MD's original code is available under the [MIT License](LICENSE). Bundled libraries, fonts, and icons retain their own licenses and notices. See [desktop distribution notices](desktop/NOTICE.md) and [third-party UI licenses](public/third-party-ui-licenses.txt).

## AI agents: CLI, MCP and authoring skill

The desktop installation includes the CLI and MCP server; a separate Python install is unnecessary. Linux uses `super-md` (or `./Super-MD_VERSION_amd64.AppImage`), Windows uses `super-md-cli.exe` in the installation directory, and macOS uses `/Applications/Super MD.app/Contents/MacOS/super-md`.

Install or update the Linux x86-64 executable in `~/.local/bin` with checksum verification and a backup of the previous binary:

```sh
curl -fsSL https://raw.githubusercontent.com/YashMahawa/super-md/main/scripts/install-cli.py | python3
```

Ensure `~/.local/bin` is on PATH. The installer supports `--dry-run` and `--prefix` when downloaded and run as a script. For Windows and macOS, use the [published platform installer](https://github.com/YashMahawa/super-md/releases/latest); the CLI and MCP runtime are included.

Install the complete bundled study-note skill:

```sh
super-md agent install-skill
super-md agent install-skill --agent claude
super-md agent install-skill --agent cursor
```

The default destination is `~/.codex/skills/super-md` (or `$CODEX_HOME/skills/super-md`). Pass `--agent` (`codex`, `claude`, `cursor`, `gemini`, or `agents`) or `--destination PATH` for another agent's skill directory. `--replace` backs up an existing skill and preserves its local preferences. The package includes its reference guides and SVG example, and can also be exported as `super-md-skill.zip` from Settings → AI agent access.

Create and inspect notes without opening the application:

```sh
mkdir -p ./course
super-md agent --root ./course create notes.smd --content-file ./course/draft.md
super-md agent --root ./course preview notes.smd preview.png --width 1200 --height 900
```

`preview` uses the real offline Super MD reader, supports `--heading "Section title"` and `--dark`, and creates a new PNG. It never changes the note, executes Python, or fetches remote images.

Start the background service and use the same tools as MCP (on an unconfigured profile without Settings opt-in, approve headless startup once first):

```sh
super-md agent service approve
super-md agent service start
super-md agent service status
super-md agent --root ./course call document_read --arguments-json '{"path":"notes.smd","limit":3000}'
super-md agent --root ./course call document_view --arguments-json '{"path":"notes.smd","width":1200}' --output ./course/preview.png
super-md agent service stop
```

`call TOOL` invokes the identical named MCP tool with its JSON arguments. Add `--live-sessions-dir PRIVATE_DIR` before `call` for live/background tabs. Image results go to `--output`, not base64 in the terminal. Existing bounded read/search/patch/assets/export and `agent live` commands remain available. Background mode retains live work after windows close; its tray menu offers Open, Recent notes and Quit. Quit waits for note flushes. On systems without a tray, use `service stop`.

For Codex, register the bundled stdio server (use an absolute executable path if it is not on PATH):

```sh
codex mcp add super-md -- super-md agent mcp --root /absolute/path/to/course --transport stdio
```

For clients using JSON MCP configuration, use the installed executable and explicit note roots:

```json
{"mcpServers":{"super-md":{"command":"super-md","args":["agent","mcp","--root","/absolute/path/to/course","--transport","stdio"]}}}
```

For live/background sessions, `service start` reports the private sessions directory. Add `"--live-sessions-dir", "/returned/private/directory"` to the argument list. The local service is not a public network endpoint. See [the full agent interface](docs/AGENT-INTERFACE.md) and [skill installation guide](docs/skills/INSTALL.md).
