# origami-gpui：GPUI 原生界面

用 [GPUI](https://github.com/zed-industries/gpui)（GPUI 0.3，经由 gpui-kit 1.1 / gpui-component）重写的 Origami 界面，
直接调用 `crates/core`（origami-core）引擎，不依赖 Tauri 和 WebView。从 0.3.0 起，Release 发布的就是这个版本。

这是独立的 Cargo 工作区（自带 `Cargo.lock` 和 `target/`），与 `src-tauri/` 的 Tauri 应用互不影响。

## 构建与运行

需要较新的稳定版 Rust（GPUI 0.3 用到 1.97 之后才稳定的 API；1.96 编译不过，1.100.1 可以）。

```sh
cd crates/gpui-app
cargo run -- path/to/archive.zip           # 主窗口
cargo run -- --extract=smart a.zip          # 快捷解压小窗（smart / here / folder）
cargo run -- --compress=zip dir             # 快捷压缩小窗（zip / 7z / tar / tar.gz / tar.bz2 / tar.xz / tar.zst）
cargo run -- --compress=ask dir             # 带设置的独立压缩窗口（解压用 --extract=ask）
cargo test
```

Linux 上还需要 `libxkbcommon-dev`、`libxkbcommon-x11-dev`。改到 `crates/` 的 PR 会由
`.github/workflows/gpui-windows.yml` 在 Windows 上编译、测试并截图，exe 可在 Actions 的构建产物里下载。

macOS 用 `macos/bundle.sh` 打包成 `Origami.app`（`--finder` 连同访达扩展，需先运行
`scripts/setup_local_signing.sh`）。已在 Apple Silicon 真机上验证：冷启动与复用窗口、深链与快捷小窗、`ask` 窗口、
菜单与快捷键、全屏、系统文件图标、毛玻璃、从归档和文件浏览拖出到访达、RAR 分卷解压。
没验证的（钥匙串、Touch ID、文件关联、右键菜单安装等）见 [`MACOS.md`](MACOS.md)。

界面语言跟随系统，`ORIGAMI_LANG=zh-CN|en-US` 可覆盖。

## 打包与发布

| 平台 | 命令 | 产物（`target/release/bundle/`） |
| --- | --- | --- |
| macOS | `macos/bundle.sh --universal --dmg` | `Origami_<版本>_universal.dmg` |
| Windows | `pwsh -File windows/installer.ps1`（需要 NSIS 3） | `Origami_<版本>_x64-setup.exe` |

- 版本号取自 `src-tauri/tauri.conf.json`，`Cargo.toml` 里的不用。
- 推送与版本号一致的 `v*` 标签后，`.github/workflows/release.yml` 构建并验证两个安装包，生成草稿 Release；
  手动触发或 PR 改到打包文件时只构建和验证。
- 没有商业代码签名：macOS 是 ad-hoc 签名、未公证，首次打开要在“隐私与安全性”里放行；Windows 会有 SmartScreen 提示。
- macOS 安装包不含 FinderSync 扩展（系统不加载 ad-hoc 签名的扩展），访达菜单用应用内的「右键菜单集成」。
- Windows 安装包按用户安装，目录和卸载项与 Tauri 版相同，可以直接覆盖升级，旧的 Tauri 版会先被静默卸载。
  它只把 Origami 登记到“打开方式”，不改默认程序；卸载时清理文件关联和经典右键菜单，保留设置和密码。

## 功能

功能范围与 Tauri 版一致：文件系统浏览、归档内目录浏览（搜索、排序、右键菜单）、增删条目、
预览、属性、校验、完整的压缩 / 解压选项、`ask` 独立窗口、快捷任务小窗、文件名编码选择、
系统凭据库里的已存密码、文件关联与右键菜单注册、设置页、中英文界面。

## 外观

以 Tauri 版 `src/styles.css` 为准，尺寸、颜色、图标都从那里移植：

- `src/theme.rs`：调色板，以及到组件库主题的映射；`src/style.rs`：按钮、卡片、对话框外框等共用外形；
- `src/icons.rs`：图标（取自 Tauri 版 `src/icons.tsx`）；
- `src/dialogs/modal.rs`：对话框外壳（标题带、可滚动正文、页脚），主窗口对话框与 `ask` 窗口共用；
- `src/dialogs/extract/ui.rs`：输入框、下拉框、滑块、勾选行等表单控件。

GPUI 没有径向渐变和元素级的背景模糊，对话框标题带的光晕用线性渐变近似。

### 窗口材质

由 `src/platform/material.rs` 处理，在设置里切换：

| 平台 | 选项 | 实现 |
| --- | --- | --- |
| Windows | 亚克力 | 透明窗口 + `src-tauri/src/winmat.rs` 的 accent 亚克力，不透明度可调 |
| Windows 11 22H2+ | 云母 | GPUI 的 `MicaBackdrop`，明暗跟随应用的外观模式 |
| macOS | 毛玻璃 | GPUI 的 `Blurred` + 75% 底色，全屏时不透明 |

根视图的底色比 Tauri 版透（那边再铺了一层 88% 的底色，材质几乎看不出来），原因见
`root_background_alpha` 的注释。组件库的窗口根节点会先铺一层不透明底色，`theme::apply_theme`
把对应的 token 设成了透明；升级组件库后如果材质失效，先查这里。

## 与 Tauri 版的差异

- Windows 上不能把条目拖出到资源管理器：GPUI 0.3 的 Windows 后端没有实现文件拖出（macOS 已接入）。
- 打开归档的系统对话框不能按扩展名过滤（GPUI 的 `PathPromptOptions` 没有这个选项）。
- 名称按字符排序，中文不按拼音。
- Linux 未经真机验证；macOS 还有一部分没验证，见 `MACOS.md`。
- macOS 上拖动窗口由应用自己实现（系统接口在 macOS 27.3 上不起作用，见 `src/platform/window_drag.rs`），
  把窗口拖到屏幕边缘不会触发系统平铺。
- 安装 Windows 版时不会自动成为压缩文件的默认程序，在应用内的「文件关联」里设置。
