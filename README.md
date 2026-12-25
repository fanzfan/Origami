# Origami

Origami is a cross-platform (macOS / Windows) archive manager written in Rust, aiming for a lightweight daily-use experience close to Bandizip / 7-Zip.

There are two front ends on top of one archive engine:

- **GPUI** ([`crates/gpui-app`](crates/gpui-app/README.md)): native UI without a WebView. This is the version published in Releases, starting with 0.3.0.
- **Tauri 2 + React/TypeScript** (`src/`, `src-tauri/`): the original version, up to 0.2.0. It still builds from source but is no longer published.

Both use the same bundle id, install location, and password store, so the GPUI version installs as an upgrade of the Tauri one.

## Install

Download the installer from [Releases](https://github.com/fanzfan/Origami/releases). The builds aren't signed with a commercial certificate, so the system blocks the first launch:

- **macOS** (12 or later, Apple Silicon and Intel): open the `.dmg` and drag Origami to Applications. After the first launch is blocked, go to System Settings › Privacy & Security and click **Open Anyway**.
- **Windows** (x64): run the `-setup.exe`. If SmartScreen appears, choose **More info › Run anyway**. It installs for the current user, without admin rights, to `%LOCALAPPDATA%\Programs\Origami`.

## Features

- **Browse & extract**: browse the file system and archive directory trees within the app, with support for extract-all/extract-selected, preview, opening with the default program, and integrity verification.
- **Create & edit**: compress files or folders, add or remove entries from existing archives, with configurable compression level, password, split volumes, and system junk-file filtering.
- **Archive formats**:
  - Read/write: `zip` (with AES), `7z` (with AES-256), `tar`, `gz`/`tgz`, `bz2`/`tbz2`, `xz`/`txz`, `zst`/`tzst`, `jar`, `apk`
  - Read-only: `rar`
- **Encoding handling**: automatically detects non-UTF-8 filename encodings, or you can manually choose GBK, Big5, Shift-JIS, and others.
- **Password protection**: plaintext passwords are saved to the macOS Keychain or Windows Credential Manager; the local `passwords.json` only stores an index. Viewing plaintext requires system authentication such as Touch ID or Windows Hello.
- **System integration**: manage file associations; compress or extract directly from the Finder / Explorer right-click menu; quick tasks use a dedicated progress window.
- **UI settings**: supports light/dark mode, themes, fonts, zoom, and window materials.
- **Languages**: Simplified Chinese and English, following the system or set manually.

## Tech stack

| Layer | Technology |
| --- | --- |
| Released UI | GPUI 0.3 (via gpui-kit / gpui-component) |
| Archive engine | Rust (`zip`, `sevenz-rust2`, `unrar`, `tar`, `flate2`, `bzip2`, `liblzma`, `zstd`) |
| Tauri version | Tauri 2, React 18 + TypeScript + Vite 6, i18next |
| System authentication | macOS LocalAuthentication / Windows Hello |

## Development

### GPUI version

Requires stable Rust 1.97 or later (Xcode Command Line Tools on macOS, the MSVC toolchain on Windows). It is a separate Cargo workspace:

```bash
cd crates/gpui-app
cargo run -- path/to/archive.zip
cargo test
```

Build the installers with:

```bash
crates/gpui-app/macos/bundle.sh --universal --dmg          # macOS: .app and universal .dmg
pwsh -File crates/gpui-app/windows/installer.ps1           # Windows: NSIS installer
```

### Tauri version

Requires Node.js, the Rust toolchain, and the Tauri 2 system dependencies for your current platform.

```bash
npm install
npm run tauri dev
npm run tauri build
```

### Checks

Before committing changes, run at least:

```bash
npx tsc --noEmit
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path crates/gpui-app/Cargo.toml     # when the GPUI version or the engine changes
```

The current platform can't cover the `#[cfg(...)]` branches of the other platform; for changes touching system integration, you also need to do runtime verification on the target system. Windows requires the MSVC Rust toolchain, the WebView2 Runtime, and Visual Studio Build Tools with the C++ workload.

### Releasing

1. Set `version` in `src-tauri/tauri.conf.json`. Both versions and all installers read it from there.
2. Push a matching `v*` tag. [`release.yml`](.github/workflows/release.yml) builds and checks the macOS `.dmg` and the Windows installer, then creates a **draft** Release with both.
3. Review the draft and publish it.

Running the workflow by hand only builds the installers and uploads them as artifacts.

## Project structure

```text
crates/core/              Archive engine (no UI): detection, listing, extraction, creation, editing, preview
crates/gpui-app/          GPUI version (released); macos/ and windows/ hold the packaging scripts
crates/unrar-patched/     `unrar` with an out-of-bounds read fix

src/                      Tauri version, front end
  App.tsx                 Main window, archive tasks, and global interactions
  main.tsx                Entry points for main window / quick progress window / interactive task window
  i18n/                   Language resolution and translation resources
  components/
    Welcome.tsx           Welcome page and recently opened
    FileExplorer.tsx      File system browsing
    Browser.tsx           Archive content browsing and editing
    dialogs.tsx           Settings, compress, extract, password, and other dialogs
    MiniProgress.tsx      Quick task progress window
    AskDialog.tsx         Quick task window requiring user configuration
  api.ts                  Tauri command wrappers
  settings.ts             Persisted settings

src-tauri/src/            Tauri version, back end; the GPUI version reuses the platform modules below
  cli.rs                  Command-line and deep-link action parsing
  services.rs             macOS Finder Quick Action
  winmenu.rs              Windows classic right-click menu
  macassoc.rs/winassoc.rs File associations
  sysauth.rs              Touch ID / Windows Hello
  passwords.rs            System credential store and local index
  sysicon.rs              System file icons

windows-extension/        Win11 new top-level menu (IExplorerCommand + sparse package)
finder-extension/         macOS Finder extension code
```

## Internationalization development

The GPUI version keeps its strings in `crates/gpui-app/locales/`. The rules below are for the Tauri version.

- Translation resources live in `src/i18n/locales/`, grouped by feature with stable semantic keys — don't use the Chinese source text as the key.
- When adding new user-facing text, update both `zh-CN.ts` and `en-US.ts` together; brand names, file paths, format names, and raw backend error text don't need translation.
- Use `useTranslation()` inside components; non-React code can import the `i18n` instance directly. Text with counts or variables should be generated via interpolation, not by concatenating sentences in JSX.
- `settings.language` stores `system`, `zh-CN`, or `en-US`. `system` resolves the browser's preferred language, and currently unsupported languages fall back to English.
- After completing a batch of migration, check layout, button widths, empty states, and task dialogs in both Chinese and English.

## Platform integration

- **macOS**: the Finder Quick Action can be installed/removed to add compress and extract actions. Since LaunchServices may bring an already-installed version with the same bundle id to the foreground, local UI verification should always be done against the most recently built and installed `.app`.
- **Windows**: the app can install/remove an HKCU-based classic right-click menu; the Win11 new top-level menu requires signing and sparse package registration — see [`windows-extension/README.md`](windows-extension/README.md).
- **Password storage**: legacy plaintext indexes are migrated to the system credential store on read or write; after a successful migration, the local file no longer retains plaintext.
