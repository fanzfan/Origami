# unrar 0.5.8（带补丁）

原样取自 crates.io 的 [`unrar` 0.5.8](https://crates.io/crates/unrar/0.5.8)（MIT OR Apache-2.0，
不含示例、测试与样本），改动都在 `src/open_archive.rs`，以“Origami 补丁”注释标出：

**越界读修复。** 换卷回调原来从 libunrar 给的文件名指针固定读 2048 个 `wchar_t`。
`DllVolNotify` 传来的是刚好放下文件名的 `std::wstring`，于是每次续卷都会堆越界读
（macOS / Linux 上约 8KB）：debug 构建多半直接中止，release 有段错误的可能。改为读到 NUL 为止。

**逐块回调。** 新增 `extract_to_with` / `test_with`，用 libunrar 的 `UCM_PROCESSDATA` 按块通知调用方，
回调返回 false 即中止。上游只能整个条目一次处理完，大文件期间没有进度，也无法取消。

**`FileHeader::unpack_version`。** 上游没有暴露这个字段。RAR5 之前的格式不带密码校验值，
密码不对时报的是数据损坏，引擎靠它区分。

`crates/gpui-app/Cargo.toml` 用 `[patch.crates-io]` 指向这里。
上游修复并提供等价的回调和字段后，删掉本目录和那处 `[patch]` 即可。
