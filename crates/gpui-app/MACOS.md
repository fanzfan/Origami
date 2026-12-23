# GPUI 版 macOS 接力清单

macOS 部分是在 Windows 上写的：对 `aarch64-apple-darwin` 做过类型检查（C 依赖和着色器用占位文件
跳过），**没有链接过，也没有在 Mac 上运行过**。下面按顺序验证，跑通一项勾一项；全部完成后删掉
本文件，把结论并入 `README.md`。

## 1. 先跑起来

需要 1.97 以上的稳定版 Rust 和 Xcode Command Line Tools（着色器在运行时编译，不需要完整 Xcode）。

```sh
cd crates/gpui-app
cargo test --locked
cargo run --locked -- some.zip        # 不打包，先看界面
macos/bundle.sh                       # 生成 target/release/bundle/Origami.app
```

访达相关的功能（打开方式、深链、右键菜单）只对 `.app` 有效。包的标识符与 Tauri 版相同，验证前：

- 退出正在运行的 Tauri 版和 `cargo run` 出来的进程。单实例锁按缓存目录判断，有开发进程在跑时，
  双击文件启动的 `.app` 会直接退出，这次打开请求也会丢；
- 把 `/Applications/Origami.app` 换成新产物（原来的 Tauri 版先改名备份），启动一次让系统登记。
  打开的仍是旧版时，用 `lsregister -f /Applications/Origami.app` 刷新
  （在 `/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/` 下）。

## 2. 这次新写、需要验证的

### 打开文件与深链（`src/open_urls.rs`、`src/main.rs`）

- [ ] 应用没运行时双击 `.zip`：直接显示归档，不闪出欢迎页
- [ ] 应用没运行时直接启动：约 0.2 秒后出现欢迎页
- [ ] 应用已运行时双击另一个归档：复用主窗口
- [ ] 把多个文件拖到 Dock 图标：弹出新建压缩包
- [ ] 文件名含空格、中文、`%`、`+` 时路径正确
- [ ] 只弹快捷小窗、不出现主窗口：
      `open "origami://create?format=zip&p=$(printf %s "$HOME/Desktop/a.txt" | base64 | tr '+/' '-_' | tr -d '=\n')"`
- [ ] `format=ask` / `extract?mode=ask` 弹出独立设置窗口

冷启动时若先闪出欢迎页，说明系统的打开请求来得比预计晚，调大 `open_main_unless_urls_arrive` 的 `GRACE`。

### 右键菜单

- [ ] 应用内「右键菜单集成」安装、移除快速操作（会重启访达）
- [ ] `scripts/setup_local_signing.sh` 之后 `macos/bundle.sh --finder`，启用 FinderSync 扩展，四个动作可用
      （扩展只编译 arm64）

### 菜单栏（`src/shell/menu.rs`）

- [ ] ⌘Q、⌘W、⌘M、⌘H、⌥⌘H、⌃⌘F、⌘, 有效；切换界面语言后菜单文字跟着变
- [ ] 输入框里 ⌘C / ⌘V / ⌘X / ⌘A / ⌘Z 有效，编辑菜单在没有输入框时置灰
- [ ] 「关于」面板的名称、版本、图标正确
- [ ] 任务进行中按 ⌘Q 能退出

### 小窗（`src/ask.rs`、`src/mini.rs`、`src/style.rs` 的 `DragsWindow`）

- [ ] 压缩 / 解压设置窗口和进度小窗没有红绿灯，四角是圆角，没有露出边缘
- [ ] 按住标题带能拖动窗口，关闭按钮能点；设置窗口能拖边缘缩放

### 系统文件图标（`src/platform/file_icon.rs`，取图标用 Tauri 版的 `sysicon.rs`）

- [ ] 归档列表和文件列表显示访达图标，清晰、大小合适
- [ ] 进入类型很多的文件夹时不明显卡顿（每种类型首次在主线程取一次）

### 拖出到访达（`src/views/browser/drag_out.rs`、`src/views/explorer.rs`）

- [ ] 从归档拖出单个文件、文件夹、多选，落到访达里内容正确
- [ ] 大文件第一次来不及时提示“请再拖一次”，再拖成功
- [ ] 加密归档会询问密码，之后再拖成功
- [ ] 文件浏览里拖出真实文件
- [ ] 拖到窗口外又拖回来松手，不会把文件重复加进归档
- [ ] 单击、双击、⌘ 多选、右键仍正常

### 毛玻璃（`src/platform/material.rs`）

- [ ] 能看到窗口后面的模糊，浅色、深色下文字都清楚
- [ ] 与“无”切换正常

底色不透明度是估的 75%，在 `root_background_alpha` 里调。

### 系统认证（`build.rs`）

- [ ] 打开密码管理器弹出 Touch ID / 登录密码；取消后不显示明文

认证用到的 `LAContext` 需要 LocalAuthentication 框架，之前没有链接，会直接崩溃；现在在 `build.rs` 里显式链接。

## 3. 原有功能在 macOS 上的核对

- [ ] 主窗口红绿灯垂直居中，标题不与之重叠；全屏后布局正常；双击标题栏缩放
- [ ] 文件关联的设置和取消（`macassoc.rs`）
- [ ] 密码写入钥匙串，能读到 Tauri 版存的密码（首次会询问授权）
- [ ] 压缩、解压、取消；快捷任务结束后进程退出
- [ ] 中英文字体、行高、Retina 清晰度

## 4. 还没做

- 正式发布用的签名、公证、dmg、通用二进制，以及 macOS 的 CI。
- 拖出和“用默认程序打开”解压的缓存（`~/Library/Caches/dev.vela.origami/{drag,open}`）不会自动清理，
  Tauri 版也是如此。
- `.lproj` 资源：访达和“关于”面板里的应用名固定为 Origami。
