# Native Windows architecture

## Decision

Use Rust and Win32 with the Windows Rust bindings. Keep the system caption buttons,
Snap, keyboard navigation, native controls, file dialogs and Rich Edit for text
entry, IME, selection and clipboard support. Use DWM's main-window backdrop
(Mica), with a solid system-colour fallback. Use Material 3 Expressive for the
app's accent, grouping and shape, and preserve Windows contrast settings.

The reader, Split preview and presenter use a shared Win32 child window.
DirectWrite shapes visible blocks and reserves inline space at the formula
baseline. Direct2D paints the text, selection and premultiplied bitmaps.
Off-screen blocks keep estimated or previously measured heights for scrolling.
The worker and renderer share the parsed blocks. The worker requests graphics
near the viewport and the renderer evicts decoded bitmaps outside it.

Rich Edit handles source entry, IME and the editor clipboard. The reader
handles its own keyboard scrolling and text selection. UI Automation text
ranges, named links and Narrator verification remain part of the Windows
accessibility work. Keep interactive controls as native windows where practical.

## Alternatives

| Stack | Windows experience | Cost and maintainability |
| --- | --- | --- |
| WinUI 3 with C# or C++/WinRT | Windows 11 controls, built-in accessibility peers and Mica. A custom rich reader would still need accessibility work and a DirectWrite integration. | Uses Windows App SDK tooling and deployment. C# adds the managed runtime. Both languages need a stable C ABI, bindings, and ownership and error rules for core objects. Hosted Windows is the practical build and test environment. |
| Rust, Win32, DirectWrite and Direct2D | Native editor and dialogs, OS composition and typography, direct control over reader rendering. A custom reader owns UIA, DPI, layout and interaction. | Can link the lightweight shared Rust crates directly and keep Typst in the existing worker. Windows system DLLs supply the UI stack. Clang/LLVM cross-builds and Wine are useful for development. Native Windows remains necessary to verify shell integration and Narrator. |
| egui, Iced or Slint | Custom chrome and rendering. Windows controls, text interaction and assistive-technology coverage need toolkit-specific integration and verification. | Rust-native and easy core integration, with an additional UI renderer and different text and layout abstractions from GTK. |

Win32 gives this worktree a route to a locally testable vertical slice and
preserves the existing Rust interface. A smaller shell dependency set is a design
choice. Compare private working set, idle CPU, first show, first fully rendered
note and installed size before drawing performance conclusions.

## Shared and platform code

- Reuse `smd-portable` for note decoding, encoding and embedded assets, including
  existing plain Markdown and FMD variants.
- Reuse `smd-document` for presentation runs, source offsets, edit plans,
  Mermaid, steps and LaTeX repair. GTK widget placement, Pango/Cairo drawing and
  event dispatch stay platform-specific. Extract new platform-independent
  logic only where both consumers agree on the behaviour.
- Invoke the packaged `smd-engine.exe` as a sibling executable. GTK sends math
  batches to `formula-images-partial-json` and uses `smd-engine` for Typst PDF.
  Use the same protocol on Windows. Run typesetting on demand, use a bounded
  queue, and discard stale results after an edit or tab switch. The engine
  also renders chart, tree and diagram blocks through the shared visual
  parsers. Windows loads its native editor on demand in editing modes.
- Reuse the desktop agent CLI and MCP implementation. Build Windows-specific
  setup and process hosting around the existing command and auth contracts.
  Package the shared agent CLI and its Python support files beside the shell.
  The cloud command reserves an authenticated loopback listener before
  starting the tunnel. The app attaches the CLI to a Windows Job Object
  before sending its startup signal so closing the app stops the tunnel.

## Build and verification

Use MSVC on `windows-latest`, with path filters for the Windows app and its
shared dependencies. On Arch, prefer an installed LLVM-MinGW sysroot with the
Rust GNU/LLVM target or user-level cargo-xwin with Clang and LLD. Check linker
availability independently of the Rust target. A system package requiring sudo
needs operator approval. Wine on the private desktop can exercise note IO and
painting. Verify DWM, Windows UIA, reduced motion, high contrast and DPI changes
on Windows 11.

Benchmark the same copied notes in the legacy build and native build. Separate
cold launch, first rendered note and settled idle. Report Wine and Windows
results separately, including Wine service processes and peak worker memory.

## Packaging direction

Use the repository's existing NSIS delivery route for a signed per-user
installer. A Windows App SDK runtime and MSIX package identity are unnecessary
for this Win32 shell. MSIX remains an option for managed deployments. The
installer stages the native executable, matching engine, bundled fonts and the
shared agent runtime as one version. Register supported extensions with
Windows Default Apps and preserve the current association choices. Leave the
legacy executable available during the pilot.

Store installed versions under `%LOCALAPPDATA%\Programs\Super MD` and
recovery, preferences and agent state separately. Keep the existing paths
readable during migration and make recovery data interoperable before the
first upgrade. Sign the installer and executable with the release publisher
identity. Verify the publisher and signed release checksums before launching
an installer selected by the updater. Move shortcuts and registration to the
new version only after staging succeeds and existing windows exit. Keep one
verified previous installation for rollback, and change neither user notes nor
their open-with defaults during rollback.

CI should verify folder and shortcut registrations, launch and rollback inside
a disposable Windows user profile, exercise the matching engine and local
agent CLI, then verify unsigned-development and signed-release upgrade paths
separately. The workflow for this worktree is build-and-test only.

## References

- [DWM system backdrops](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwm_systembackdrop_type)
- [Windows App SDK deployment](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/deploy-overview)
- [Windows Job Objects](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects)
- [Cloudflare Tunnel downloads](https://developers.cloudflare.com/tunnel/downloads/)
- [cargo-xwin usage](https://github.com/rust-cross/cargo-xwin)
