# unrar 0.5.8（带补丁）

原样取自 crates.io 的 [`unrar` 0.5.8](https://crates.io/crates/unrar/0.5.8)（MIT OR Apache-2.0，
不含示例、测试与样本），只改了一处：

`src/open_archive.rs` 的换卷回调原来从 libunrar 给的文件名指针固定读 2048 个 `wchar_t`。
`DllVolNotify` 传来的是刚好放下文件名的 `std::wstring`，于是每次续卷都会堆越界读
（macOS / Linux 上约 8KB）：debug 构建多半直接中止，release 有段错误的可能。改为读到 NUL 为止。

`src-tauri/Cargo.toml` 和 `crates/gpui-app/Cargo.toml` 用 `[patch.crates-io]` 指向这里。
上游修复并发布后，删掉本目录和两处 `[patch]` 即可。
