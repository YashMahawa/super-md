# Development

Reze is native on every platform. There is no web engine and no Qt app any more.

| Part | Language | Folder |
| --- | --- | --- |
| Shared engine: Markdown model, maths, PDF export, portable notes | Rust | `smd-core/` |
| Linux app (GTK 4) | Rust | `desktop/linux-gtk/` |
| Windows app (Win32, Direct2D/DirectWrite) | Rust | `desktop/windows-native/` |
| Android app (Jetpack Compose) | Kotlin + Rust (JNI) | `android/` |
| Agent CLI and MCP server (`reze agent …`) | Python | `desktop/agent_*.py`, `desktop/mcp_server.py`, `desktop/core/` |
| Agent relay server | TypeScript | `agent-relay/` |
| Packaging and release scripts | Python, Node, shell | `packaging/`, `scripts/` |

## Desktop

Use Rust stable. Linux needs the GTK 4 and libadwaita development packages. PDF typesetting is embedded; no external Pandoc or Typst executable is required.

```sh
cargo test --release --manifest-path smd-core/Cargo.toml
cargo build --release --manifest-path smd-core/Cargo.toml --bin smd-engine
cargo run --release --manifest-path desktop/linux-gtk/Cargo.toml
```

The Windows app cross-builds from Linux with `cargo build --release --target x86_64-pc-windows-gnullvm` in `desktop/windows-native/`.

The agent CLI uses only the standard library; the MCP server needs `desktop/requirements-agent.txt`:

```sh
python -m venv .venv && .venv/bin/pip install -r desktop/requirements-agent.txt
cd desktop && ../.venv/bin/python -m unittest $(grep -v '^#' ../.github/agent-test-modules.txt)
```

Python cells in notes use the interpreter chosen in Settings. NumPy and Matplotlib are needed for plotting cells. Python execution is explicit and local, but is not a security sandbox.

## Android

Install JDK 17, SDK platform 37, build tools 36, NDK 27.1.12297006, host Python 3.13, and the Rust target `aarch64-linux-android`.

```sh
rustup target add aarch64-linux-android
export ANDROID_HOME=/path/to/android-sdk
export SUPERMD_BUILD_PYTHON=/path/to/python3.13
npm run android:release
```

The build script locks concurrent builds, limits Cargo jobs to four and Gradle workers to two, and caps the Gradle heap at 1536 MB. Set `SUPERMD_BUILD_CPUS` to restrict CPU affinity when desired.

Output: `android/app/build/outputs/apk/release/`. Distribution signing uses `SUPERMD_KEYSTORE`, `SUPERMD_STORE_PASSWORD`, `SUPERMD_KEY_ALIAS`, and `SUPERMD_KEY_PASSWORD`. Do not commit keystores or credentials. Without signing variables, the artifact is unsigned and must not be distributed.

CI publication requires distribution signing secrets or a locally signed release APK attached to the release draft. It verifies the upgrade certificate, non-debuggable variant, 16-KB alignment, and clean tagged source before publication. Never replace the signing identity to work around an installation failure.

## Shared components and boundaries

- GTK 4 (Linux), Win32 with Direct2D/DirectWrite (Windows) and Compose Material 3 Expressive (Android) draw their own interfaces; all three read notes through the Rust engine.
- Rust / Typst / MiTeX handles typeset PDF export and portable-note operations.
- Headless CLI export never runs code implicitly.
- Android has bundled Python 3.13, NumPy, and Matplotlib in a separate app-owned worker. Desktop uses the selected interpreter.

Review [platform parity](PLATFORM-PARITY.md), [gestures and math repair](GESTURES-AND-MATH-REPAIR.md), [large-note performance](LARGE-NOTE-PERFORMANCE.md), and [verification](VERIFICATION.md) when changing shared behavior.

Keep third-party notices intact. See [desktop notices](../desktop/NOTICE.md), [UI licenses](../public/third-party-ui-licenses.txt), and the MIT copyright in [LICENSE](../LICENSE).
