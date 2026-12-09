**Beta, not a stable release.** This is the first beta of 0.8, the first Reze release with all three native apps: Linux, Android and Windows. v0.6.34 stays the latest stable release, and nothing on the stable channel updates to this beta by itself. Keep a backup of notes you care about, and please report problems in [Issues](https://github.com/YashMahawa/reze/issues).

Coming from Super MD? Reze is the same app under a new name: notes and settings carry over on Linux and Windows. On Android Reze installs as a new app (`dev.agichaos.reze`); open it and choose your notes folder again.

## What's new since 0.7.0 beta 4

### Windows (new in the release)
The native Windows app (a ZIP: unpack it anywhere and run Reze from the folder) now matches Linux:
- **Reading:** lists hang their bullets and numbers in their own column; wide equations scroll sideways (breaking them onto lines is optional); code blocks with a header, syntax colours and Copy; pictures, formulas, tables and code copy from the right-click menu.
- **Links** in Read draw in the accent, open on click (a note link in Reze, a web link in the browser) and preview on hover.
- **Search across notes** (Ctrl+Shift+F), **New window** (Ctrl+Shift+N), **Export Reze (.smd)** and **PDF options** (paper, margins, text size, spacing, page numbers).
- **Crisper text:** ClearType interface text at your display's scaling everywhere, including pickers and prompts that used to look small and blurry; smoother mode switches and sidebar.
- **Live and Source:** Source highlights Markdown as on Linux (headings, bold, italic, maths and links in the accent, marks shown faint); both get Read's overlay scrollbar.
- **Settings, as on Linux:**
  - Appearance: theme colours and palettes, Import theme…, Export theme template…, Theme authoring guide…
  - Reading: text size, width and spacing; Images and Diagrams appearance (Auto adapt to theme by default); touchpad scroll speed; Import font… and Use default font.
  - Writing: autosave existing notes, LaTeX autofix on paste, spell check, grammar check (repeated words, a/an), typewriter scrolling, continue from the last reading position, re-fit the page when zoomed out, new notes folder.
  - Accessibility: reduce motion, expressive motion, strong focus rings, interface text size and interface language (19 languages, following Windows by default).
  - AI agents, Python, Keyboard shortcuts and About (with Check for updates…).

### Android
- **Lists** hang their markers like Linux, with larger bullets and no wasted indent.
- **Formulas:** long inline formulas wrap after `=` at full size; wide display equations scroll sideways with arrows at their edges.
- **Formulas stay sharp when zoomed:** after a pinch, formulas are typeset again at the new zoom.
- **Images and diagrams:** Auto adapts them to the theme in Read, Live and the picture viewer; the viewer can Copy and Share a picture.
- **Source** highlights Markdown like Linux; Live and Source get Read's draggable scrollbar.
- **Speed:** switching to Live or Source on long notes no longer stalls.
- **Find** in Read with a match count; folder search groups results per note with clean snippets; a code header with Run, Copy and collapse.

### Linux
- Optional Python: Settings › Python lists system, venv, conda, pyenv and uv Pythons, or installs one on request.
- Reading text size is a percent that adapts to the screen and follows the window to another monitor.
- Zooming out shows more of a wide equation instead of shrinking it; Reze uses about 90 MB less memory at idle.
- Dragging a tab out of the strip opens it in a new window.

### Everywhere
- Exports and the engine say Reze; Reze's own code fences are named `reze-*` (the `smd-*` names keep working).
