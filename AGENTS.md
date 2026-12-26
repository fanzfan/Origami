# Repository Guidelines

本指南适用于仓库内所有编码代理。Origami 是用 Rust 编写的跨平台压缩文件管理器：界面用 GPUI（`crates/gpui-app/`），归档引擎独立成 crate（`crates/core/`）。0.2.0 及更早版本的 Tauri 界面已删除，源码注释里的“Tauri 版”指的就是它。共享规则维护在本文件；`CLAUDE.md` 通过引用本文件补充架构说明。

## 目录与职责

- `crates/core/`（`origami-core`）：归档引擎，格式检测、列表、解压、创建、编辑、预览及分卷处理；不依赖任何 UI 框架。`crates/core/tests/` 存放引擎集成测试。
- `crates/gpui-app/`（`origami-gpui`）：应用本体，也是 Cargo 工作区的根（引擎是其成员，共用 `Cargo.lock` 和 `target/`）。说明见其 `README.md`，PR 的 Windows 检查在 `.github/workflows/gpui-windows.yml`。
  - `src/main.rs`：命令行解析与启动；`src/main_window.rs`：主窗口；`src/mini.rs`：快捷任务进度窗；`src/ask.rs`：需要配置的任务窗口；`src/instance.rs`：单实例转发；`src/open_urls.rs`：macOS 打开请求与深链。
  - `src/opened.rs`：外部程序打开的包内文件的临时副本。
  - `src/jobs.rs`：引擎调用的默认参数、进度和错误适配；`src/settings.rs`：设置持久化；`src/i18n.rs` 与 `locales/`：文案。
  - `src/views/`、`src/dialogs/`、`src/shell/`：各视图、对话框和主窗口外壳部件。
  - `src/platform/`：文件关联、右键菜单、认证、凭据及窗口效果；`mod.rs` 对外只暴露统一门面。
  - `icons/`：应用与文件类型图标及其生成脚本；`macos/`、`windows/`：打包脚本。
- `crates/unrar-patched/`：`unrar` 0.5.8 加越界读修复和逐块回调，用 `[patch.crates-io]` 引用；原因和移除条件见其 `README.md`。
- `finder-extension/`：macOS FinderSync 扩展；`windows-extension/`：Windows 11 顶层右键菜单及稀疏包，操作前阅读其 `README.md`。

## 开发与验证

需要 1.100 以上的稳定版 Rust。以下命令均在 `crates/gpui-app` 目录执行（`.cargo/config.toml` 按工作目录查找），兼容 PowerShell：

```sh
cargo run -- path/to/archive.zip
cargo test --locked                      # 应用和引擎的全部测试
cargo test --locked -p origami-core      # 只测引擎，不编译 GPUI
```

**每次修改后都必须执行 `cargo check --locked`；修改 Rust 行为时执行 `cargo test --locked`。**

- `engine` 覆盖创建、列表、解压、编辑及加密等归档往返行为。修改 `CreateOptions`、`ExtractOptions`、`ListOptions` 或归档函数签名时，同步更新测试辅助函数；`cargo check` 不编译测试。
- `platform/services.rs` 的测试仅在 macOS 编译，依赖 `plutil`；其他平台的结果不代表验证通过。
- 没有界面自动化测试。界面变更需在桌面端手动检查；报告实际执行的检查及未覆盖的平台。

## 架构与数据契约

- 平台能力保持统一接口，由 `#[cfg]` 分派到平台模块；不支持的平台返回安全默认值。平台依赖放在 `[target.'cfg(...)'.dependencies]` 下。
- 无交互快捷任务由 `mini` 窗口执行，需要配置的任务由 `ask` 窗口执行，都不打开主窗口。
- 解压、压缩等阻塞操作放到后台线程，不要阻塞界面线程。引擎只通过 `ProgressSink` 和 `CancelToken` 与应用交互，不要在 `crates/core` 中引入 UI 依赖。
- 引擎错误使用 `origami_core::Error` 枚举，各变体的显示文本即 `PASSWORD_REQUIRED`、`CANCELLED` 等错误标记，界面依赖它们选择交互流程；新增需要界面分流的情况时，加变体而不是拼字符串。
- 格式识别遵循内容优先于扩展名的逻辑，保留分卷检测和文件名编码处理。解压路径必须经过 `sanitize_rel_path`；写入归档条目名使用 `/` 分隔符，避免 Windows 路径产生反斜杠条目。
- ZIP / RAR 的 DOS 时间是本地时间，换算统一走 `crates/core/src/dostime.rs`：ZIP 读取优先用 UT（0x5455）扩展字段，写入时 DOS 本地时间与 UT 都写。引擎内不要用 `time` 读本地时区，它在多线程进程里会失败。`zip` 的 `raw_copy_file` 会重建条目头，丢弃未识别的扩展字段。
- 写 7z 条目统一用 `sevenz::new_entry`：同一归档的条目，时间、属性等每种可选字段要么都带，要么都不带；混用会让 libarchive（macOS 归档实用工具、Windows 资源管理器）报归档损坏。
- 解压写文件统一走 `crates/core/src/output.rs`：先写临时文件再改名，按 `ExtractOptions::on_conflict` 处理重名，拒绝经链接写到目标目录之外（跳过的链接以 `Error::UnsafeLinks` 报告），并传递“来自网络”标记。创建和编辑归档同样先写临时文件再替换；不要在失败时删除目标文件。
- 解压到用户文件夹时用 `jobs::spawn_asking` 给的策略询问重名，轮询处必须取 `Job::take_question` 并回答；直接覆盖只用于自己的临时目录。
- 单文件“用默认程序打开”由 `src/opened.rs` 管理：解压到 `paths::cache_dir()` 下的 `open/`，再交给系统默认程序；发现修改后询问是否写回，主窗口关闭或下次启动时清理。
- 覆盖、删除、放弃修改等不可撤销的操作先用 `dialogs/confirm.rs` 确认；窗口关闭经 `should_close`，任务取消并清理完才关。

## 密码与系统认证

- 明文密码只写入系统凭据库，服务名为 `dev.vela.origami.passwords`。`passwords.json` 只存储 id、备注和时间戳等索引元数据；读取或写入时自动迁移旧明文，删除索引项时同步删除凭据。
- 全部明文存在同一个凭据项里。读取失败（如 macOS 上用户拒绝钥匙串授权）必须报错并中止写入，只有“条目不存在”才算空，否则会抹掉整个密码库。服务名、凭据项和索引格式沿用 0.2.x，改动会让用户升级后丢失已存密码。
- 展示明文前调用 `platform::auth`：认证不可用时允许继续；失败或用户取消时不展示；认证机制异常时保留合理回退，避免把用户锁在功能之外。
- 保留 `LazyPasswords` 的延迟读取行为：先尝试显式密码，失败后才读取凭据库，避免打开普通归档时触发钥匙串提示。
- 文件头能打开不代表密码正确：7z 可以只加密内容，ZipCrypto 的校验只有 1 字节，RAR4 没有校验值。读取 7z 统一走 `crates/core/src/sevenz.rs`，ZIP 与 RAR 的判断用 `passwords.rs` 的 `find_zip_key`、`RarPasswordCheck`；内容解不开时报 `Error::PasswordRequired`。

## 跨平台交付

`cargo check` 仅覆盖当前目标；修改平台分支后，须在对应平台完成编译与运行验证。缺少目标 C 工具链导致的交叉编译失败不能直接判为应用缺陷。

- **Windows**：需要 Rust MSVC 工具链和包含 C++ 工作负载的 Visual Studio Build Tools。
  - `winassoc.rs`：验证切换文件关联及恢复 Explorer 默认打开程序。
  - `winmenu.rs`：验证经典右键菜单安装后能启动 Origami，移除后注册表项清理完成。
  - `sysauth.rs` / `passwords.rs`：覆盖 Windows Hello 成功、取消、不可用路径，以及凭据写入、迁移、删除和索引无明文。
  - `shell/actions.rs`：验证 `Ctrl + ,` 与 `Ctrl + +/-/0`。
  - `windows-extension/`：按其 README 构建、签名和注册后，验证 Windows 11 顶层菜单；经典菜单验证不能替代此项。
- **macOS**：打包版与开发版共用 bundle id；若 LaunchServices 唤起 `/Applications/Origami.app`，先安装最新构建产物再验证。
  - `macassoc.rs`：验证文件关联写入、取消和回退处理程序。
  - `services.rs`：验证 Finder Quick Action 安装、移除，以及压缩、解压深链接的目标路径。
  - `sysauth.rs` / `passwords.rs`：验证系统认证、Keychain 读写、旧数据迁移和删除。
  - 验证 `Cmd + ,` 与 `Cmd + +/-/0`。
  - 包含 FinderSync 扩展的构建使用 `crates/gpui-app/macos/bundle.sh --finder`；先按 `scripts/setup_local_signing.sh` 配置本地签名，发布的 DMG 不包含该扩展。

## 发布

- 版本号只维护 `crates/gpui-app/Cargo.toml` 的 `version`（改后同步 `Cargo.lock`），所有安装包都从这里读取。推送同版本的 `v*` 标签后，`.github/workflows/release.yml` 构建 macOS 通用 dmg 和 Windows NSIS 安装包，生成草稿 Release。
- 修改 `crates/gpui-app/` 的 `macos/`、`windows/`、`icons/`、`Cargo.toml` 或该工作流时，PR 会自动完整构建并验证安装包。
- Windows 安装包沿用 0.2.x 的安装目录、卸载项和 `Origami.exe` 文件名；改动 `winassoc.rs` 的 ProgID 或 `winmenu.rs` 的键名时，同步 `crates/gpui-app/windows/installer.nsi` 的登记和清理。

## 国际化与代码约定

- 注释和开发文档使用中文。新增界面文案从 `crates/gpui-app/locales/` 的资源键读取，同步维护 `zh-CN.json` 与 `en-US.json`，使用稳定语义键及 `tr_with` 插值、`tr_count` 复数；不要使用中文原文作键或在代码中拼接可翻译句子。
- 语言偏好支持 `system`、`zh-CN`、`en-US`；新增语言时同步扩展资源、`i18n.rs` 的语言类型及设置选项。检查两种语言的布局、按钮宽度和空状态。
- 快捷键修饰键按平台选择：macOS 使用 Cmd，Windows/Linux 使用 Ctrl。
- 遵循现有代码风格并优先修改已有文件；仅为资源、平台模块或职责清晰分离的内容新增文件。
- 修改前检查工作区状态，保留已有改动；不覆盖任务范围外内容，不手工修改 `target/` 下的生成产物。
