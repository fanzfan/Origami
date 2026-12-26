# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

Origami is a cross-platform (macOS / Windows) archive manager. The app is native GPUI (`crates/gpui-app/`, also the root of the Cargo workspace; see its `README.md`). The archive engine is a separate, UI-free crate in `crates/core/` (`origami-core`) and a member of that workspace. A Tauri front end shipped up to 0.2.0 and has been removed; "Tauri 版" in source comments refers to it.

The rules shared by every coding agent (verification, cross-platform checklists, i18n, code conventions) live in `AGENTS.md` and are imported below. Add rules that apply to all agents there, not here; this file only adds commands and the architecture that takes several files to piece together.

@AGENTS.md

## Commands

Run cargo from `crates/gpui-app`: `.cargo/config.toml` (static CRT on Windows) is looked up from the working directory. No linter/formatter is configured.

```bash
cd crates/gpui-app
cargo run -- path/to/archive.zip
cargo check --locked
cargo test --locked                                     # app + engine (both are default-members)
cargo test --locked -p origami-core                     # engine only; doesn't build GPUI
cargo test --locked -p origami-core --test engine       # create/list/extract/edit round-trips per format
cargo test --locked content_wins_over_wrong_extension   # one test, by name filter
```

- `crates/core/tests/engine.rs` calls the engine functions directly with `Ctx::silent()`. When you change `CreateOptions` / `ExtractOptions` / `ListOptions` or a function signature in `crates/core/`, update the helpers at the top of that file too; `cargo check` doesn't build tests and won't catch the drift. The RAR tests (`rar_volumes`, `rar_preview_limit`) are next to it.
- The Finder Quick Action test in `src/platform/services.rs` shells out to `plutil` and only exists on macOS.

Packaging:

- `crates/gpui-app/macos/bundle.sh [--universal] [--dmg] [--finder]` and `pwsh -File crates/gpui-app/windows/installer.ps1` (needs NSIS 3); both write to `crates/gpui-app/target/release/bundle/`. `--finder` embeds the FinderSync extension (`finder-extension/build.sh`) and needs `scripts/setup_local_signing.sh` run once first; macOS won't load an ad-hoc-signed Finder extension.
- `pwsh -File build_windows_msix.ps1 [-SkipAppBuild] [-Register]`: the installer above + the Win11 context-menu DLL + a self-signed sparse MSIX. `-Register` needs Developer Mode and admin.
- The Windows installer is per-user and installs to `%LOCALAPPDATA%\Programs\Origami`; the Win11 context-menu package can't load from other folders under `%LOCALAPPDATA%`.
- Release: pushing a `v*` tag runs `.github/workflows/release.yml`, which builds and checks the macOS universal dmg and Windows NSIS installer, then creates a draft Release. The tag must match `version` in `crates/gpui-app/Cargo.toml`. A manual `workflow_dispatch`, or a PR that touches the packaging files, only builds and uploads the installers as artifacts.

## Architecture

### Launch → window

`main.rs` parses argv (`parse_args`) into `Launch`:

- `Main`: bare paths. A single archive opens; anything else goes to the create dialog.
- `Quick`: `--compress=<zip|7z|…>`, `--extract=<smart|here|folder>`. Runs in the `mini.rs` progress window without opening the main window; archives that no saved password opens are set aside and prompted for one by one in the same window at the end.
- `Ask`: `--compress=ask`, `--extract=ask`. Runs in the standalone `ask.rs` window.

`origami://create|extract?format=…&mode=…&p=<base64url path>` deep links map to the same flags. On macOS, file opens and deep links (Finder Quick Actions from `platform/services.rs`, the FinderSync extension) arrive as URLs through `open_urls.rs`, which converts them to equivalent arguments. On Windows, the classic menu (`platform/winmenu.rs`) and the Win11 `IExplorerCommand` DLL (`windows-extension/`) only launch `Origami.exe` with these flags. `instance.rs` forwards a second process's arguments to the running one.

### Main window and jobs

- Views (`src/views/`) only display and select; they emit `AppAction` (`model.rs`), and `main_window.rs` calls the engine and handles progress and password retries.
- `jobs::spawn` runs long engine operations on their own thread. The progress sink writes a shared `Snapshot` that the UI polls; `Job::cancel` trips the `CancelToken`.
- Engine entry points return `origami_core::Error` (`PasswordRequired`, `Cancelled`, `MissingVolumes`, `SpannedZipUnsupported`, `SplitArchiveReadonly`, `UnsafeLinks`, `Other(anyhow::Error)`), which `JobError::from_engine` turns into a cloneable form. Each variant's `Display` is a token (`PASSWORD_REQUIRED`, `CANCELLED`, `MISSING_VOLUMES: …`, …) that `i18n::explain_error` translates. Inside the engine, code stays on `anyhow` and raises the typed variant (`return Err(Error::Cancelled.into())`, or `Error::Cancelled.into_io()` inside `Read`/`Write`); `Error::classify` at the public boundary recognizes `PasswordRequired` and `Cancelled` anywhere in the chain. The other typed variants come back as themselves only when they are the outermost error, so don't add context to an error a caller needs to match on.
- Passwords: list/extract take an explicit `password` plus `LazyPasswords`, which reads the credential store only after the explicit password fails, so opening an archive doesn't trigger a Keychain prompt.

### Archive engine (`crates/core/`)

- `detect_format` (`lib.rs`) trusts content over the extension. It sniffs magic bytes. For single-stream `.gz/.bz2/.xz/.zst` it decompresses the first 512 bytes to decide between tar and a single file. It also scans for 7z/RAR signatures behind SFX stubs, and treats a file as zip only if its central directory actually opens. The app checks the extension first (no IO) and probes the content only when the name is inconclusive.
- Split volumes (`volume.rs`): the format comes from the logical name (`foo.7z.001` → `foo.7z`). `VolumeKind` is `numeric` (`.001`), `rarPart`, `rarOld`, or `zipSpanned`, and `ArchiveInfo.volumes` lists any missing parts.
- Every extracted path goes through `sanitize_rel_path`, which strips absolute prefixes and `..`. When writing entry names, join path `.components()` with `/`; `to_string_lossy()` on a `PathBuf` produces backslash entry names on Windows.
- No UI dependency: keep it that way. Long operations take `&Ctx` (`Arc<dyn ProgressSink>` + `CancelToken`); fallback passwords come in as `LazyPasswords`, whose provider closure the app supplies (`platform::passwords::lazy`).
- Non-UTF-8 entry names are decoded by `encoding.rs`: `chardetng` when `encoding == "auto"`, otherwise the explicit GBK / Big5 / Shift-JIS choice.

### Platform modules

`src/platform/mod.rs` exposes one facade per capability (`auth`, `shell_menu`, `file_icon`, `assoc`, `material`, `passwords`, `window_drag`); the implementations are `#[cfg]`-gated there: `services`, `macassoc`, `sysicon` are macOS-only; `winassoc`, `winmat`, `winmenu` are Windows-only. On the other OS they are not compiled or type-checked at all. Adjustable acrylic opacity uses the undocumented `SetWindowCompositionAttribute` (`winmat.rs`) because the Win11 system backdrop has no opacity setting. Settings persist in `gpui-settings.json` (`settings.rs`).
