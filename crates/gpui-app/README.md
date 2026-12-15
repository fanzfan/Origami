# origami-gpui：GPUI 原生界面（初版）

用 [GPUI](https://github.com/zed-industries/gpui)（经由 gpui-kit 1.0 / gpui-component）重写 Origami 界面的第一个版本，
直接调用 `crates/core`（origami-core）引擎，不依赖 Tauri 和 WebView。

这是独立的 Cargo 工作区（自带 `Cargo.lock` 和 `target/`），与 `src-tauri/` 的 Tauri 应用互不影响。

## 构建与运行

需要较新的稳定版 Rust（GPUI 0.3 用到 1.97 之后才稳定的 API）。

```sh
cd crates/gpui-app
cargo run -- path/to/archive.zip           # 主窗口
cargo run -- --extract=smart a.zip          # 快捷解压小窗（smart / here / folder）
cargo run -- --compress=zip dir             # 快捷压缩小窗（zip / 7z / tar / tar.gz / tar.bz2 / tar.xz / tar.zst）
cargo test
```

Linux 上还需要 `libxkbcommon-dev`、`libxkbcommon-x11-dev`。Windows 的 release 构建由
`.github/workflows/gpui-windows.yml` 产出（含冒烟测试和主窗口截图），在 Actions 的构建产物里下载。

界面语言跟随系统，`ORIGAMI_LANG=zh-CN|en-US` 可覆盖。

## 已实现

- 主窗口：打开归档（按钮或拖入窗口）、平铺列出条目（按路径排序，单击 / Ctrl+单击多选）、
  智能解压到同目录、全部解压到…、解压所选到…、测试完整性、双击条目用默认程序打开、
  压缩文件 / 文件夹为 ZIP、进度条与取消、加密归档的密码输入。
- 快捷任务小窗：命令行参数与 Tauri 版 `cli.rs` 一致；成功后自动退出，需要密码的归档转交主窗口。

## 尚未实现（对照 Tauri 版）

目录树浏览、归档内增删条目、预览、压缩选项（格式 / 等级 / 密码 / 分卷）、`ask` 设置窗、
系统凭据库里的已存密码、文件名编码选择、设置页、拖出到资源管理器、文件关联与右键菜单注册、安装包。
