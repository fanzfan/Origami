# Origami

Origami is a cross-platform (macOS / Windows) archive manager written in Rust, aiming for a lightweight daily-use experience close to Bandizip / 7-Zip.

The UI is native, built with GPUI ([`crates/gpui-app`](crates/gpui-app/README.md)), on top of a UI-independent archive engine ([`crates/core`](crates/core)). Versions up to 0.2.0 used a Tauri front end; it has been removed, and newer versions install as an upgrade of it and keep the saved passwords.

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
| UI | GPUI 0.3 (via gpui-kit / gpui-component) |
| Archive engine | Rust (`zip`, `sevenz-rust2`, `unrar`, `tar`, `flate2`, `bzip2`, `liblzma`, `zstd`) |
| System authentication | macOS LocalAuthentication / Windows Hello |

## Development

Requires stable Rust 1.100 or later (Xcode Command Line Tools on macOS, the MSVC toolchain on Windows). The Cargo workspace root is `crates/gpui-app`, and `cargo test` there also covers the engine:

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

The current platform can't cover the `#[cfg(...)]` branches of the other platform; for changes touching system integration, you also need to do runtime verification on the target system. Windows requires the MSVC Rust toolchain and Visual Studio Build Tools with the C++ workload.

### Releasing

1. Set `version` in `crates/gpui-app/Cargo.toml` and run `cargo check` there to update `Cargo.lock`. All installers read the version from it.
2. Push a matching `v*` tag. [`release.yml`](.github/workflows/release.yml) builds and checks the macOS `.dmg` and the Windows installer, then creates a **draft** Release with both.
3. Review the draft and publish it.

Running the workflow by hand only builds the installers and uploads them as artifacts.

## Project structure

```text
crates/core/              Archive engine (no UI): detection, listing, extraction, creation, editing, preview
crates/gpui-app/          The app; root of the Cargo workspace
  src/platform/           Password store, system authentication, file associations, right-click menus, window materials
  src/views/              Welcome page, file system browsing, archive browsing, preview
  src/dialogs/            Settings, compress, extract, password, and other dialogs
  locales/                Translations
  icons/                  App and file-type icons, and the scripts that draw them
  macos/, windows/        Packaging scripts
crates/unrar-patched/     `unrar` with an out-of-bounds read fix

windows-extension/        Win11 new top-level menu (IExplorerCommand + sparse package)
finder-extension/         macOS Finder extension code
```

## Internationalization development

- Translations live in `crates/gpui-app/locales/`, under stable semantic keys — don't use the Chinese source text as the key.
- When adding new user-facing text, update both `zh-CN.json` and `en-US.json`; brand names, file paths, format names, and raw engine error text don't need translation.
- Text with counts or variables should use interpolation (`tr_with`, `tr_count`), not concatenated sentences.
- Check layout, button widths, and empty states in both languages.

## Platform integration

- **macOS**: the Finder Quick Action can be installed/removed to add compress and extract actions. Since LaunchServices may bring an already-installed version with the same bundle id to the foreground, local UI verification should always be done against the most recently built and installed `.app`.
- **Windows**: the app can install/remove an HKCU-based classic right-click menu; the Win11 new top-level menu requires signing and sparse package registration — see [`windows-extension/README.md`](windows-extension/README.md).
- **Password storage**: legacy plaintext indexes are migrated to the system credential store on read or write; after a successful migration, the local file no longer retains plaintext.
