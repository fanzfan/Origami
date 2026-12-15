/// 归档引擎（独立 crate，不依赖 Tauri）。沿用原模块名，调用处无需改动。
pub use origami_core as archive;
#[cfg(not(target_os = "macos"))]
pub mod cli;
pub use origami_core::encoding;
#[cfg(target_os = "macos")]
pub mod macassoc;
pub mod passwords;
#[cfg(target_os = "macos")]
pub mod services;
#[cfg(target_os = "macos")]
pub mod sysicon;
pub mod sysauth;
#[cfg(target_os = "windows")]
pub mod winassoc;
#[cfg(target_os = "windows")]
pub mod winmat;
#[cfg(target_os = "windows")]
pub mod winmenu;

use archive::create::CreateOptions;
use archive::extract::ExtractOptions;
use archive::list::ListOptions;
use archive::{CancelToken, Ctx};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct Jobs(Mutex<HashMap<String, CancelToken>>);

impl Jobs {
    fn register(&self, id: &str) -> CancelToken {
        let token = CancelToken::new();
        self.0.lock().unwrap().insert(id.to_string(), token.clone());
        token
    }
    fn finish(&self, id: &str) {
        self.0.lock().unwrap().remove(id);
    }
    fn cancel(&self, id: &str) {
        if let Some(token) = self.0.lock().unwrap().get(id) {
            token.cancel();
        }
    }
}

/// 引擎进度 → 全局 `job-progress` 事件（负载 `{jobId, current, total, file, done}`，
/// 前端按 jobId 过滤）。这是引擎与 Tauri 之间唯一的进度适配。
struct EmitProgress<R: tauri::Runtime>(tauri::AppHandle<R>);

impl<R: tauri::Runtime> archive::ProgressSink for EmitProgress<R> {
    fn report(&self, progress: &archive::Progress) {
        use tauri::Emitter;
        let _ = self.0.emit("job-progress", progress);
    }
}

/// 一个长任务的引擎上下文：进度发到前端，取消令牌来自 [`Jobs`]。
fn job_ctx<R: tauri::Runtime>(app: &tauri::AppHandle<R>, cancel: CancelToken) -> Ctx {
    Ctx::new(Arc::new(EmitProgress(app.clone())), cancel)
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase", tag = "kind", rename_all_fields = "camelCase")]
pub enum PendingAction {
    Open { paths: Vec<String> },
    Create { format: String, paths: Vec<String> },
    /// 右键快捷解压。mode: "smart"（智能解压到当前文件夹）/"here"（原地解压）/
    /// "folder"（解压到同名子文件夹）/"ask"（弹小窗自选位置）。
    Extract { mode: String, paths: Vec<String> },
}

#[derive(Default)]
pub struct Pending(Mutex<Vec<PendingAction>>);

/// 需要交互的「ask」动作（压缩详细设置 / 解压到…）单独入队，由 ask 小窗驱动，
/// 与主窗 / 迷你窗的 Pending 队列分开，避免抢同一批动作。
#[derive(Default)]
pub struct PendingAsk(Mutex<Vec<PendingAction>>);

/// 通过 Finder 右键快捷压缩启动时置位：此时不显示主窗口，只弹迷你进度窗。
#[derive(Default)]
pub struct QuickLaunch(AtomicBool);

/// 解析深链：
///   origami://create?format=zip&p=<base64url(path)>&p=…   → 快捷压缩
///   origami://extract?mode=here&p=<base64url(path)>&p=…    → 快捷解压
fn parse_deep_link(url: &tauri::Url) -> Option<PendingAction> {
    use base64::Engine;
    if url.scheme() != "origami" {
        return None;
    }
    let host = url.host_str()?;
    if host != "create" && host != "extract" {
        return None;
    }
    let mut format = String::from("ask");
    let mut mode = String::from("ask");
    let mut paths = Vec::new();
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "format" => format = v.to_string(),
            "mode" => mode = v.to_string(),
            "p" => {
                if let Ok(bytes) =
                    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(v.as_bytes())
                {
                    if let Ok(s) = String::from_utf8(bytes) {
                        paths.push(s);
                    }
                }
            }
            _ => {}
        }
    }
    if paths.is_empty() {
        None
    } else if host == "extract" {
        Some(PendingAction::Extract { mode, paths })
    } else {
        Some(PendingAction::Create { format, paths })
    }
}

/// 把一批动作投递给前端：决定是否静默快捷压缩、必要时显示主窗，入队并通知。
/// 判断动作是否需要交互（压缩「详细设置…」/ 解压「到…」）——这类交给 ask 小窗。
fn is_ask(a: &PendingAction) -> bool {
    matches!(a, PendingAction::Create { format, .. } if format == "ask")
        || matches!(a, PendingAction::Extract { mode, .. } if mode == "ask")
}

/// macOS 由 RunEvent::Opened 调用；Windows/Linux 由启动参数与单实例转发调用。
fn dispatch_actions(app: &tauri::AppHandle, actions: Vec<PendingAction>) {
    use tauri::{Emitter, Manager};
    if actions.is_empty() {
        return;
    }
    // 需要交互的动作走独立的 ask 小窗，其余走原有主窗 / 迷你窗路径。
    let (ask, rest): (Vec<PendingAction>, Vec<PendingAction>) =
        actions.into_iter().partition(is_ask);

    let main = app.get_webview_window("main");
    let main_visible = main
        .as_ref()
        .map(|w| w.is_visible().unwrap_or(false))
        .unwrap_or(false);

    // 「详细设置 / 解压到…」→ 只弹小窗渲染对应对话框，不惊动主窗。
    if !ask.is_empty() {
        app.state::<Arc<PendingAsk>>().0.lock().unwrap().extend(ask);
        if !main_visible {
            // 冷启动：置位以让 frontend_ready 不显示主窗，改由 ask 小窗驱动。
            app.state::<Arc<QuickLaunch>>()
                .0
                .store(true, Ordering::Relaxed);
        }
        let _ = spawn_ask_window(app);
    }

    // 无需交互的快捷动作（压缩非 ask、解压非 ask）+ 打开。
    if !rest.is_empty() {
        let all_quick = rest.iter().all(|a| match a {
            PendingAction::Create { format, .. } => format != "ask",
            PendingAction::Extract { mode, .. } => mode != "ask",
            PendingAction::Open { .. } => false,
        });
        // 先入队，确保驱动方（迷你窗或主窗）取走时动作已就绪。
        app.state::<Arc<Pending>>().0.lock().unwrap().extend(rest);
        if all_quick && !main_visible {
            app.state::<Arc<QuickLaunch>>()
                .0
                .store(true, Ordering::Relaxed);
            // 由「可见」的迷你窗驱动整条快捷压缩流程：迷你窗的 WebView2 必然初始化并跑 JS，
            // 而隐藏的主窗在部分平台（Windows WebView2）可能延迟创建 webview、不跑 JS，
            // 因此不能依赖隐藏主窗发起任务。见 MiniProgress.tsx。
            let _ = spawn_mini_window(app);
        } else if let Some(w) = &main {
            let _ = w.show();
            let _ = w.set_focus();
        }
    }
    let _ = app.emit("deep-link-available", ());
}

/// 创建快捷压缩用的迷你进度窗口（可见，其 WebView2 会正常初始化并跑 JS）。
/// 已存在则不重复创建。
fn spawn_mini_window(app: &tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;
    if app.get_webview_window("mini").is_some() {
        return Ok(());
    }
    let mut b = tauri::WebviewWindowBuilder::new(
        app,
        "mini",
        tauri::WebviewUrl::App("index.html?mini=1".into()),
    )
    .title("Origami")
    .inner_size(480.0, 190.0)
    .resizable(false)
    .decorations(false)
    .transparent(cfg!(target_os = "macos"))
    .always_on_top(true)
    .center();
    // Windows：WebView2 首帧前默认底色是纯白，弹窗时会白闪一下；
    // 改成贴近前端主题的背景色（深浅随系统）。窗口不能隐藏创建——
    // visible:false 的新建小窗 WebView2 不跑 JS，无法由前端延迟显示。
    #[cfg(target_os = "windows")]
    {
        b = b.background_color(theme_background(app));
    }
    b.build().map(|_| ()).map_err(|e| e.to_string())
}

/// 小窗首帧前的窗口/WebView2 底色：贴近前端默认主题的 --bg，深浅随系统。
/// （用户若强制与系统相反的深浅模式，首帧会有一瞬色差，但远好于纯白闪烁。）
#[cfg(target_os = "windows")]
fn theme_background(app: &tauri::AppHandle) -> tauri::window::Color {
    use tauri::Manager;
    let dark = app
        .get_webview_window("main")
        .and_then(|w| w.theme().ok())
        .map(|t| t == tauri::Theme::Dark)
        .unwrap_or(false);
    if dark {
        tauri::window::Color(17, 21, 34, 255)
    } else {
        tauri::window::Color(244, 247, 252, 255)
    }
}

/// 创建「ask」小窗：处理需要交互的「压缩（详细设置…）」与「解压到…（选择位置）」。
/// 只渲染对应对话框（就是应用内那个子窗口卡片），完成即关闭，不打开完整主窗。
/// 不透明、无毛玻璃；各平台统一使用前端可拖动标题区，避免 macOS 交通灯挤占卡片。
///
/// 初始尺寸按队首交互动作的类型预设，力求与前端 scale=1 时的最终尺寸完全一致：
/// 这样默认缩放下前端无需再 setSize/center，避免「弹出后再缩放+重居中」的一次闪烁
/// （非默认缩放或队列切换到另一类对话框时，前端仍会精调，见 AskDialog）。
fn spawn_ask_window(app: &tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;
    if app.get_webview_window("ask").is_some() {
        return Ok(());
    }
    // 队首是「解压到…」→ 较矮；否则「压缩详细设置」→ 较高。须与 AskDialog 的尺寸表对齐。
    let (w, h) = {
        let q = app.state::<Arc<PendingAsk>>();
        let first_is_extract = matches!(
            q.0.lock().unwrap().first(),
            Some(PendingAction::Extract { .. })
        );
        if first_is_extract {
            (520.0, 430.0)
        } else {
            (520.0, 720.0)
        }
    };
    // Windows 上卡片铺满整窗、圆角与描边都交给 DWM（前端启动时调 set_window_border_color
    // 把描边染成卡片底色，见 winmat::apply_rounded_frame），故窗口保持不透明。
    let mut b = tauri::WebviewWindowBuilder::new(
        app,
        "ask",
        tauri::WebviewUrl::App("index.html?ask=1".into()),
    )
    .title("Origami")
    .inner_size(w, h)
    .min_inner_size(320.0, 150.0)
    .resizable(true)
    .decorations(false)
    .transparent(cfg!(target_os = "macos"))
    .center();
    // 与迷你窗同理：用主题底色替代 WebView2 首帧前的默认白底，消除白闪。
    #[cfg(target_os = "windows")]
    {
        b = b.background_color(theme_background(app));
    }
    b.build().map(|_| ()).map_err(|e| e.to_string())
}

type CmdResult<T> = Result<T, String>;

/// 引擎错误 → 前端字符串。各变体的文本就是前端比对的标记
/// （`PASSWORD_REQUIRED`、`CANCELLED`、`MISSING_VOLUMES: …` 等）。
fn engine_err(e: archive::Error) -> String {
    match e {
        archive::Error::Other(e) => err_str(e),
        typed => typed.to_string(),
    }
}

fn err_str(e: anyhow::Error) -> String {
    let s = format!("{e:#}");
    if s.contains("PASSWORD_REQUIRED") {
        "PASSWORD_REQUIRED".to_string()
    } else if s.contains("CANCELLED") {
        "CANCELLED".to_string()
    } else {
        s
    }
}

/// 按内容确认一个文件是不是归档：读文件头/特征字段，认出来就返回格式标签。
/// 前端先按扩展名判断（零 IO），名字看不出来时再问这里，避免把没后缀或后缀
/// 写错的压缩包当成普通文件。不是归档返回 None，不算错误。
#[tauri::command]
async fn probe_archive(path: String) -> CmdResult<Option<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        archive::detect_format(&PathBuf::from(path))
            .ok()
            .map(|f| f.label().to_string())
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_archive(
    app: tauri::AppHandle,
    path: String,
    password: Option<String>,
    encoding: Option<String>,
) -> CmdResult<archive::ArchiveInfo> {
    // 惰性：只有归档确实加密、主密码失败需要回退时才会读凭据库（不会每次打开都弹钥匙串）。
    let fallbacks = passwords::LazyPasswords::new(move || passwords::candidates(&app));
    tauri::async_runtime::spawn_blocking(move || {
        let opts = ListOptions {
            password,
            encoding: encoding.unwrap_or_else(|| "auto".into()),
            fallback_passwords: fallbacks,
        };
        archive::list::list(&PathBuf::from(path), &opts).map_err(engine_err)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn extract_archive(
    app: tauri::AppHandle,
    jobs: tauri::State<'_, Arc<Jobs>>,
    job_id: String,
    path: String,
    dest: String,
    password: Option<String>,
    encoding: Option<String>,
    entries: Option<Vec<String>>,
    smart: Option<bool>,
) -> CmdResult<String> {
    let cancel = jobs.register(&job_id);
    let fb_app = app.clone();
    let fallbacks = passwords::LazyPasswords::new(move || passwords::candidates(&fb_app));
    let jobs2 = jobs.inner().clone();
    let jid = job_id.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        let ctx = job_ctx(&app, cancel);
        let opts = ExtractOptions {
            job_id: jid,
            password: password.clone(),
            fallback_passwords: fallbacks,
            encoding: encoding.unwrap_or_else(|| "auto".into()),
            entries: entries.unwrap_or_default(),
            smart: smart.unwrap_or(true),
        };
        let r = archive::extract::extract(&ctx, &PathBuf::from(path), &PathBuf::from(dest), &opts);
        if r.is_ok() {
            if let Some(pw) = &password {
                let _ = passwords::add(&app, pw.clone(), None);
                passwords::mark_used(&app, pw);
            }
        }
        r.map_err(engine_err)
    })
    .await
    .map_err(|e| e.to_string())?;
    jobs2.finish(&job_id);
    res
}

#[tauri::command]
async fn create_archive(
    app: tauri::AppHandle,
    jobs: tauri::State<'_, Arc<Jobs>>,
    job_id: String,
    dest: String,
    sources: Vec<String>,
    format: String,
    level: u32,
    method: Option<String>,
    password: Option<String>,
    volume_size: Option<u64>,
    exclude_junk: Option<bool>,
    threads: Option<usize>,
) -> CmdResult<String> {
    let cancel = jobs.register(&job_id);
    let jobs2 = jobs.inner().clone();
    let jid = job_id.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        let ctx = job_ctx(&app, cancel);
        let opts = CreateOptions {
            job_id: jid,
            format,
            level,
            threads: threads.unwrap_or(0),
            method: method.unwrap_or_default(),
            password,
            volume_size: volume_size.unwrap_or(0),
            exclude_junk: exclude_junk.unwrap_or(false),
        };
        let dest_path = PathBuf::from(&dest);
        let r = archive::create::create(&ctx, &dest_path, &sources, &opts);
        if r.is_err() {
            let _ = std::fs::remove_file(&dest_path);
        }
        r.map_err(engine_err)
    })
    .await
    .map_err(|e| e.to_string())?;
    jobs2.finish(&job_id);
    res
}

#[tauri::command]
async fn archive_add(
    app: tauri::AppHandle,
    jobs: tauri::State<'_, Arc<Jobs>>,
    job_id: String,
    path: String,
    sources: Vec<String>,
    dir: Option<String>,
    password: Option<String>,
    encoding: Option<String>,
) -> CmdResult<()> {
    let cancel = jobs.register(&job_id);
    let jobs2 = jobs.inner().clone();
    let jid = job_id.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        let ctx = job_ctx(&app, cancel);
        let opts = archive::edit::EditOptions {
            job_id: jid,
            password,
            encoding: encoding.unwrap_or_else(|| "auto".into()),
        };
        archive::edit::add_files(
            &ctx,
            &PathBuf::from(path),
            &sources,
            dir.as_deref().unwrap_or(""),
            &opts,
        )
        .map_err(engine_err)
    })
    .await
    .map_err(|e| e.to_string())?;
    jobs2.finish(&job_id);
    res
}

#[tauri::command]
async fn archive_remove(
    app: tauri::AppHandle,
    jobs: tauri::State<'_, Arc<Jobs>>,
    job_id: String,
    path: String,
    entries: Vec<String>,
    password: Option<String>,
    encoding: Option<String>,
) -> CmdResult<()> {
    let cancel = jobs.register(&job_id);
    let jobs2 = jobs.inner().clone();
    let jid = job_id.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        let ctx = job_ctx(&app, cancel);
        let opts = archive::edit::EditOptions {
            job_id: jid,
            password,
            encoding: encoding.unwrap_or_else(|| "auto".into()),
        };
        archive::edit::remove_entries(&ctx, &PathBuf::from(path), &entries, &opts).map_err(engine_err)
    })
    .await
    .map_err(|e| e.to_string())?;
    jobs2.finish(&job_id);
    res
}

#[tauri::command]
async fn test_archive(
    app: tauri::AppHandle,
    jobs: tauri::State<'_, Arc<Jobs>>,
    job_id: String,
    path: String,
    password: Option<String>,
) -> CmdResult<()> {
    let cancel = jobs.register(&job_id);
    let fb_app = app.clone();
    let fallbacks = passwords::LazyPasswords::new(move || passwords::candidates(&fb_app));
    let jobs2 = jobs.inner().clone();
    let jid = job_id.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        let ctx = job_ctx(&app, cancel);
        archive::extract::test_archive(&ctx, &PathBuf::from(path), &jid, password, fallbacks)
            .map_err(engine_err)
    })
    .await
    .map_err(|e| e.to_string())?;
    jobs2.finish(&job_id);
    res
}

#[tauri::command]
async fn preview_entry(
    app: tauri::AppHandle,
    path: String,
    entry: String,
    password: Option<String>,
    encoding: Option<String>,
) -> CmdResult<archive::preview::Preview> {
    let fallbacks = passwords::LazyPasswords::new(move || passwords::candidates(&app));
    tauri::async_runtime::spawn_blocking(move || {
        archive::preview::preview_entry(
            &PathBuf::from(path),
            &entry,
            password,
            fallbacks,
            &encoding.unwrap_or_else(|| "auto".into()),
        )
        .map_err(engine_err)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn cancel_job(jobs: tauri::State<'_, Arc<Jobs>>, job_id: String) {
    jobs.cancel(&job_id);
}

/// 返回某文件类型/目录的系统图标（base64 PNG）。仅 macOS。
#[cfg(target_os = "macos")]
#[tauri::command]
async fn system_icon(app: tauri::AppHandle, ext: String, is_dir: bool) -> Option<String> {
    use base64::Engine;
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(sysicon::icon_png(&ext, is_dir));
    })
    .ok()?;
    let png = rx.recv().ok()??;
    Some(base64::engine::general_purpose::STANDARD.encode(png))
}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
async fn system_icon(_ext: String, _is_dir: bool) -> Option<String> {
    None
}

// 凭据库读写可能阻塞（macOS 钥匙串会弹系统框），全部放到 spawn_blocking，避免卡住 UI 线程。
async fn pw_blocking<T, F>(app: tauri::AppHandle, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&tauri::AppHandle) -> CmdResult<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || f(&app))
        .await
        .map_err(|e| e.to_string())?
}

/// 列表（仅元数据，不读凭据库——打开密码管理器不会弹钥匙串）。
#[tauri::command]
async fn pw_list(app: tauri::AppHandle) -> CmdResult<Vec<passwords::PwMeta>> {
    pw_blocking(app, |a| Ok(passwords::list_meta(a))).await
}

/// 显示明文（用户主动「显示密码」时才读凭据库）。
#[tauri::command]
async fn pw_reveal(app: tauri::AppHandle) -> CmdResult<Vec<passwords::RevealedPassword>> {
    pw_blocking(app, |a| Ok(passwords::reveal_all(a))).await
}

#[tauri::command]
async fn pw_add(app: tauri::AppHandle, password: String, label: Option<String>) -> CmdResult<()> {
    pw_blocking(app, move |a| passwords::add(a, password, label).map_err(err_str)).await
}

#[tauri::command]
async fn pw_remove(app: tauri::AppHandle, id: String) -> CmdResult<()> {
    pw_blocking(app, move |a| passwords::remove(a, &id).map_err(err_str)).await
}

#[tauri::command]
async fn pw_reorder(app: tauri::AppHandle, ids: Vec<String>) -> CmdResult<()> {
    pw_blocking(app, move |a| passwords::reorder(a, &ids).map_err(err_str)).await
}

/// 导出全部密码到文本文件（明文，仅在用户主动导出且已过系统验证后调用）。
/// `separator` 为空时按默认换行分隔。
#[tauri::command]
async fn pw_export(
    app: tauri::AppHandle,
    path: String,
    separator: Option<String>,
) -> CmdResult<passwords::ExportReport> {
    pw_blocking(app, move |a| {
        passwords::export_to_file(a, std::path::Path::new(&path), separator.as_deref()).map_err(err_str)
    })
    .await
}

/// 从文本文件导入密码；`separator` 为空时按默认换行分隔。
#[tauri::command]
async fn pw_import(
    app: tauri::AppHandle,
    path: String,
    separator: Option<String>,
) -> CmdResult<passwords::ImportReport> {
    pw_blocking(app, move |a| {
        passwords::import_from_file(a, std::path::Path::new(&path), separator.as_deref()).map_err(err_str)
    })
    .await
}

/// 当前平台是否提供可用的系统级身份验证（Touch ID / Windows Hello / 登录密码）。
#[tauri::command]
fn system_auth_available() -> bool {
    sysauth::available()
}

/// 触发系统认证（用于在展示已保存密码前校验本人）。返回是否通过。
#[tauri::command]
async fn system_auth(app: tauri::AppHandle, reason: String) -> CmdResult<bool> {
    // Windows：取主窗口 HWND，把 Hello 对话框关联到主窗口以确保前置；其它平台无需。
    #[cfg(target_os = "windows")]
    let hwnd: Option<isize> = {
        use tauri::Manager;
        app.get_webview_window("main")
            .and_then(|w| w.hwnd().ok())
            .map(|h| h.0 as isize)
    };
    #[cfg(not(target_os = "windows"))]
    let hwnd: Option<isize> = {
        let _ = &app;
        None
    };
    tauri::async_runtime::spawn_blocking(move || sysauth::authenticate(&reason, hwnd).map_err(err_str))
        .await
        .map_err(|e| e.to_string())?
}

/// 把单个条目解压到缓存临时目录并返回其完整路径，供前端用系统默认程序打开。
#[tauri::command]
async fn extract_entry_to_temp(
    app: tauri::AppHandle,
    jobs: tauri::State<'_, Arc<Jobs>>,
    path: String,
    entry: String,
    password: Option<String>,
    encoding: Option<String>,
) -> CmdResult<String> {
    use tauri::Manager;
    let job_id = format!("open-{}", std::process::id());
    let cancel = jobs.register(&job_id);
    let fb_app = app.clone();
    let fallbacks = passwords::LazyPasswords::new(move || passwords::candidates(&fb_app));
    let jobs2 = jobs.inner().clone();
    let jid = job_id.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        let base = app
            .path()
            .app_cache_dir()
            .map_err(|e| e.to_string())?
            .join("open");
        // 用条目相对路径的哈希做子目录，避免多次打开互相覆盖。
        let sub = format!("{:x}", seahash_like(&entry));
        let dest = base.join(sub);
        std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
        let ctx = job_ctx(&app, cancel);
        let opts = ExtractOptions {
            job_id: jid,
            password: password.clone(),
            fallback_passwords: fallbacks,
            encoding: encoding.unwrap_or_else(|| "auto".into()),
            entries: vec![entry.clone()],
            smart: false,
        };
        archive::extract::extract(&ctx, &PathBuf::from(&path), &dest, &opts).map_err(engine_err)?;
        let rel =
            archive::sanitize_rel_path(&entry).ok_or_else(|| "条目路径非法".to_string())?;
        let out = dest.join(rel);
        if !out.exists() {
            return Err("解压后未找到目标文件".to_string());
        }
        Ok(out.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| e.to_string())?;
    jobs2.finish(&job_id);
    res
}

/// 把选中条目解压到缓存暂存区，返回可交给系统原生拖放的顶层绝对路径。
///
/// 暂存目录按「包路径 + 大小 + 修改时间」取哈希，同一个包重复拖出会复用已解压的
/// 文件（近乎瞬时）；包一旦被改动，哈希变化，自然拿到新的暂存目录。
#[tauri::command]
async fn stage_entries_for_drag(
    app: tauri::AppHandle,
    jobs: tauri::State<'_, Arc<Jobs>>,
    job_id: String,
    path: String,
    entries: Vec<String>,
    password: Option<String>,
    encoding: Option<String>,
) -> CmdResult<Vec<String>> {
    use tauri::Manager;
    if entries.is_empty() {
        return Err("没有要拖出的条目".into());
    }
    let cancel = jobs.register(&job_id);
    let fb_app = app.clone();
    let fallbacks = passwords::LazyPasswords::new(move || passwords::candidates(&fb_app));
    let jobs2 = jobs.inner().clone();
    let jid = job_id.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        let src = PathBuf::from(&path);
        // 包指纹：路径 + 大小 + mtime。任一变化都会换用新的暂存目录，避免拖出旧内容。
        let meta = std::fs::metadata(&src).map_err(|e| e.to_string())?;
        let stamp = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let key = format!("{}|{}|{}", path, meta.len(), stamp);
        let dest = app
            .path()
            .app_cache_dir()
            .map_err(|e| e.to_string())?
            .join("drag")
            .join(format!("{:x}", seahash_like(&key)));

        // 条目 → 暂存区里对应的绝对路径。非法（含 ..）的条目直接拒绝。
        let mut outs = Vec::with_capacity(entries.len());
        for e in &entries {
            let rel = archive::sanitize_rel_path(e.trim_end_matches('/'))
                .ok_or_else(|| "条目路径非法".to_string())?;
            outs.push(dest.join(rel));
        }
        // 全部已在暂存区 → 跳过解压，直接复用。
        if !outs.iter().all(|p| p.exists()) {
            std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
            let ctx = job_ctx(&app, cancel);
            let opts = ExtractOptions {
                job_id: jid,
                password,
                fallback_passwords: fallbacks,
                encoding: encoding.unwrap_or_else(|| "auto".into()),
                entries: entries.clone(),
                smart: false,
            };
            archive::extract::extract(&ctx, &src, &dest, &opts).map_err(engine_err)?;
        }
        let missing = outs.iter().any(|p| !p.exists());
        if missing {
            return Err("解压后未找到目标文件".to_string());
        }
        Ok(outs
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect::<Vec<_>>())
    })
    .await
    .map_err(|e| e.to_string())?;
    jobs2.finish(&job_id);
    res
}

/// 轻量非加密哈希，仅用于生成临时目录名。
fn seahash_like(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[tauri::command]
fn take_pending_actions(pending: tauri::State<'_, Arc<Pending>>) -> Vec<PendingAction> {
    std::mem::take(&mut *pending.0.lock().unwrap())
}

#[tauri::command]
fn install_shell_menu() -> CmdResult<()> {
    #[cfg(target_os = "macos")]
    {
        return services::install().map_err(err_str);
    }
    #[cfg(target_os = "windows")]
    {
        return winmenu::install().map_err(err_str);
    }
    #[allow(unreachable_code)]
    Err("当前平台不支持右键菜单集成".into())
}

#[tauri::command]
fn uninstall_shell_menu() -> CmdResult<()> {
    #[cfg(target_os = "macos")]
    {
        return services::uninstall().map_err(err_str);
    }
    #[cfg(target_os = "windows")]
    {
        return winmenu::uninstall().map_err(err_str);
    }
    #[allow(unreachable_code)]
    Err("当前平台不支持右键菜单集成".into())
}

#[tauri::command]
fn shell_menu_installed() -> bool {
    #[cfg(target_os = "macos")]
    {
        return services::installed();
    }
    #[cfg(target_os = "windows")]
    {
        return winmenu::installed();
    }
    #[allow(unreachable_code)]
    false
}

#[tauri::command]
fn app_platform() -> &'static str {
    std::env::consts::OS
}

/// 亚克力材质透明度调节（仅 Windows 有效）。
///
/// `enabled=true` 时用 `(r,g,b)` 作色调基色、`alpha`(0..=255) 作不透明度施加可调透明度的
/// 亚克力；`enabled=false` 时清除本 accent 亚克力（切到云母/无材质前调用，避免残留）。
/// 非 Windows 平台为安全空操作。
#[tauri::command]
fn set_acrylic(
    #[allow(unused_variables)] app: tauri::AppHandle,
    #[allow(unused_variables)] enabled: bool,
    #[allow(unused_variables)] r: u8,
    #[allow(unused_variables)] g: u8,
    #[allow(unused_variables)] b: u8,
    #[allow(unused_variables)] alpha: u8,
) -> CmdResult<()> {
    #[cfg(target_os = "windows")]
    {
        use tauri::Manager;
        let hwnd = app
            .get_webview_window("main")
            .and_then(|w| w.hwnd().ok())
            .map(|h| h.0 as isize)
            .ok_or_else(|| "找不到主窗口".to_string())?;
        if enabled {
            winmat::apply_acrylic(hwnd, r, g, b, alpha)?;
        } else {
            winmat::clear_acrylic(hwnd)?;
        }
    }
    Ok(())
}

/// 把**调用方窗口**的 Win11 系统描边染成 `(r,g,b)`，同时确保圆角（见
/// `winmat::apply_rounded_frame`）。由铺满整窗的 ask 小窗在启动时按卡片底色调用，
/// 使那圈描边与卡片同色、看不出来。非 Windows 平台为安全空操作。
#[tauri::command]
fn set_window_border_color(
    #[allow(unused_variables)] window: tauri::Window,
    #[allow(unused_variables)] r: u8,
    #[allow(unused_variables)] g: u8,
    #[allow(unused_variables)] b: u8,
) -> CmdResult<()> {
    #[cfg(target_os = "windows")]
    {
        let hwnd = window.hwnd().map_err(|e| e.to_string())?;
        winmat::apply_rounded_frame(hwnd.0 as isize, r, g, b);
    }
    Ok(())
}

// ---------------- 文件关联管理 ----------------

/// 可由本应用接管的压缩包扩展名（与 tauri.conf.json 的 fileAssociations 对齐）。
const ASSOC_EXTS: &[&str] = &["zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "zst"];

/// 分卷首卷的扩展名。与上面分开列：`.001` 之类并非压缩格式专属，别的切分工具也在用，
/// 所以界面上单独成组并加提示，让用户自己决定要不要接管，而不是跟着「全选」一起被勾上。
const ASSOC_VOLUME_EXTS: &[&str] = &["001", "r00", "z01"];

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AssocEntry {
    ext: String,
    /// 当前是否由 Origami 关联为默认。
    associated: bool,
    /// 当前默认打开程序的标识（win: ProgID；mac: bundle id），仅供展示。
    current_app: Option<String>,
    /// "archive" = 压缩格式；"volume" = 分卷首卷。前端据此分组展示。
    kind: &'static str,
}

/// 当前平台是否支持运行时文件关联管理。
#[tauri::command]
fn file_assoc_supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows"))
}

#[tauri::command]
fn file_assoc_list() -> Vec<AssocEntry> {
    let all = ASSOC_EXTS
        .iter()
        .map(|&e| (e, "archive"))
        .chain(ASSOC_VOLUME_EXTS.iter().map(|&e| (e, "volume")));
    all.map(|(ext, kind)| {
        #[cfg(target_os = "macos")]
        {
            AssocEntry {
                ext: ext.to_string(),
                associated: macassoc::is_associated(ext),
                current_app: macassoc::current(ext),
                kind,
            }
        }
        #[cfg(target_os = "windows")]
        {
            AssocEntry {
                ext: ext.to_string(),
                associated: winassoc::is_associated(ext),
                current_app: winassoc::current(ext),
                kind,
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = kind;
            AssocEntry {
                ext: ext.to_string(),
                associated: false,
                current_app: None,
                kind,
            }
        }
    })
    .collect()
}

#[tauri::command]
fn file_assoc_set(
    #[allow(unused_variables)] app: tauri::AppHandle,
    exts: Vec<String>,
    associate: bool,
) -> CmdResult<()> {
    for ext in &exts {
        let ext = ext.trim_start_matches('.');
        #[cfg(target_os = "macos")]
        {
            if associate {
                macassoc::associate(ext).map_err(err_str)?;
            } else {
                macassoc::remove(ext).map_err(err_str)?;
            }
        }
        #[cfg(target_os = "windows")]
        {
            use tauri::Manager;
            if associate {
                // 解析随包分发的该格式专属 .ico（resource 目录），传给注册逻辑。
                let icon = app
                    .path()
                    .resolve(
                        format!("icons/filetypes/{ext}.ico"),
                        tauri::path::BaseDirectory::Resource,
                    )
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned());
                winassoc::associate(ext, icon.as_deref()).map_err(err_str)?;
            } else {
                winassoc::remove(ext).map_err(err_str)?;
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = (ext, associate);
            return Err("当前平台不支持文件关联管理".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod assoc_tests {
    use super::*;

    /// 关联列表里的每个分卷扩展名都必须是 `archive::volume` 真认得的，否则关联上去
    /// 只会得到一个打不开的文件。往 ASSOC_VOLUME_EXTS 里加新扩展名时，这里会强制
    /// 你同时补上对应的识别逻辑与样例。
    #[test]
    fn volume_assoc_exts_are_all_recognized() {
        for &ext in ASSOC_VOLUME_EXTS {
            let dir = tempfile::tempdir().unwrap();
            // 按该扩展名造一套最小分卷，返回用户会双击的那个文件。
            let picked = match ext {
                "001" => {
                    for n in ["a.7z.001", "a.7z.002"] {
                        std::fs::write(dir.path().join(n), b"x").unwrap();
                    }
                    dir.path().join("a.7z.001")
                }
                "r00" => {
                    for n in ["b.rar", "b.r00"] {
                        std::fs::write(dir.path().join(n), b"x").unwrap();
                    }
                    dir.path().join("b.r00")
                }
                "z01" => {
                    for n in ["c.zip", "c.z01"] {
                        std::fs::write(dir.path().join(n), b"x").unwrap();
                    }
                    dir.path().join("c.z01")
                }
                other => panic!("ASSOC_VOLUME_EXTS 新增了 .{other}，请补上样例与 volume::detect 支持"),
            };
            let set = archive::volume::detect(&picked)
                .unwrap_or_else(|| panic!(".{ext} 未被识别为分卷"));
            assert!(set.is_split(), ".{ext} 应被认作分卷集合");
            assert!(set.first.exists(), ".{ext} 的首卷路径应存在");
        }
    }
}

/// 为快速压缩计算默认输出路径：与源同目录、按选中内容命名、避免覆盖已有文件。
#[tauri::command]
fn default_create_dest(sources: Vec<String>, ext: String) -> CmdResult<String> {
    let first = sources.first().ok_or("没有输入文件")?;
    let first = PathBuf::from(first);
    let dir = first.parent().unwrap_or(&first).to_path_buf();
    let name = if sources.len() == 1 {
        let stem = if first.is_dir() {
            first.file_name().map(|s| s.to_string_lossy().to_string())
        } else {
            first.file_stem().map(|s| s.to_string_lossy().to_string())
        };
        stem.unwrap_or_else(|| "归档".into())
    } else {
        dir.file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "归档".into())
    };
    let mut dest = dir.join(format!("{name}.{ext}"));
    let mut i = 1;
    while dest.exists() {
        dest = dir.join(format!("{name} ({i}).{ext}"));
        i += 1;
    }
    Ok(dest.to_string_lossy().to_string())
}

/// 前端就绪后调用：除非是快捷压缩启动，否则显示主窗口。
#[tauri::command]
fn frontend_ready(app: tauri::AppHandle, quick: tauri::State<'_, Arc<QuickLaunch>>) {
    use tauri::Manager;
    if !quick.0.load(Ordering::Relaxed) {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.show();
            let _ = w.set_focus();
        }
    }
}

/// 快捷压缩开始：主窗口可见则返回 false（用应用内进度弹窗）；
/// 否则创建迷你进度窗口并返回 true。
#[tauri::command]
fn begin_quick_job(app: tauri::AppHandle) -> CmdResult<bool> {
    use tauri::Manager;
    let main_visible = app
        .get_webview_window("main")
        .map(|w| w.is_visible().unwrap_or(false))
        .unwrap_or(false);
    if main_visible {
        return Ok(false);
    }
    spawn_mini_window(&app)?;
    Ok(true)
}

/// 快捷压缩结束：关闭迷你窗口。主窗口未显示时，成功则退出应用，
/// 失败则改为显示主窗口（让用户看到错误提示）。
#[tauri::command]
fn end_quick_job(
    app: tauri::AppHandle,
    pending: tauri::State<'_, Arc<Pending>>,
    quick: tauri::State<'_, Arc<QuickLaunch>>,
    ok: bool,
) {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window("mini") {
        let _ = w.close();
    }
    let main_visible = app
        .get_webview_window("main")
        .map(|w| w.is_visible().unwrap_or(false))
        .unwrap_or(false);
    if main_visible {
        return;
    }
    let has_pending = !pending.0.lock().unwrap().is_empty();
    if ok && !has_pending {
        app.exit(0);
    } else if !ok {
        quick.0.store(false, Ordering::Relaxed);
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.show();
            let _ = w.set_focus();
        }
    }
}

/// ask 小窗取走待处理的交互动作（压缩详细设置 / 解压到…）。
#[tauri::command]
fn take_ask_actions(ask: tauri::State<'_, Arc<PendingAsk>>) -> Vec<PendingAction> {
    std::mem::take(&mut *ask.0.lock().unwrap())
}

/// ask 小窗处理完毕：关闭小窗。主窗未显示且两个队列都空时退出应用
/// （与快捷压缩一致：右键单动作用完即退）。
#[tauri::command]
fn finish_ask_window(
    app: tauri::AppHandle,
    pending: tauri::State<'_, Arc<Pending>>,
    ask: tauri::State<'_, Arc<PendingAsk>>,
) {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window("ask") {
        let _ = w.close();
    }
    let main_visible = app
        .get_webview_window("main")
        .map(|w| w.is_visible().unwrap_or(false))
        .unwrap_or(false);
    if main_visible {
        return;
    }
    let has_pending =
        !pending.0.lock().unwrap().is_empty() || !ask.0.lock().unwrap().is_empty();
    if !has_pending {
        app.exit(0);
    }
}

#[tauri::command]
fn default_extract_dir(path: String) -> String {
    PathBuf::from(&path)
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or(path)
}

/// 快捷解压的目标目录：
/// - "folder"：源同目录下、以归档去扩展名后的名字建子文件夹（解压到「同名文件夹」）。
/// - 其它（"smart" / "here"）：源所在目录。"smart" 再配合 smart=true 由前端决定
///   是否自动套一层文件夹（避免散落）；"here" 则原地解压。
#[tauri::command]
fn quick_extract_dest(path: String, mode: String) -> String {
    let p = PathBuf::from(&path);
    let parent = p
        .parent()
        .map(|x| x.to_path_buf())
        .unwrap_or_else(|| p.clone());
    let dest = if mode == "folder" {
        parent.join(archive::extract::archive_stem(&p))
    } else {
        parent
    };
    dest.to_string_lossy().to_string()
}

/// 从迷你窗把归档转交主窗打开（用于快捷解压遇到需要密码等需交互的场景）。
/// 显示主窗并入队一个 Open 动作，主窗的 drain 逻辑会据此打开归档。
#[tauri::command]
fn request_open_in_main(app: tauri::AppHandle, paths: Vec<String>) {
    dispatch_actions(&app, vec![PendingAction::Open { paths }]);
}

// ---------------- 文件系统浏览（应用内文件管理器） ----------------

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct FsEntry {
    name: String,
    path: String,
    is_dir: bool,
    size: u64,
    mtime: Option<i64>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DirListing {
    /// 当前目录绝对路径；"" 表示「此电脑」（驱动器列表 / 根）。
    path: String,
    /// 上级目录路径；None 表示已在最顶层；"" 表示上级是「此电脑」。
    parent: Option<String>,
    entries: Vec<FsEntry>,
}

fn home_path() -> String {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default()
}

fn mtime_secs(meta: &std::fs::Metadata) -> Option<i64> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
}

/// 列出文件系统目录，供应用内文件浏览器使用。
/// - `path` 为 None：列出用户主目录。
/// - `path` 为 ""：列出「此电脑」（Windows 各驱动器；其它平台为根 `/`）。
/// - 其它：列出该目录。无权限等无法读取的条目跳过。
#[tauri::command]
fn list_dir(path: Option<String>) -> CmdResult<DirListing> {
    let p = path.unwrap_or_else(home_path);

    if p.is_empty() {
        #[cfg(target_os = "windows")]
        {
            let mut entries = Vec::new();
            for c in b'A'..=b'Z' {
                let root = format!("{}:\\", c as char);
                if std::fs::metadata(&root).is_ok() {
                    entries.push(FsEntry {
                        name: format!("{}:", c as char),
                        path: root,
                        is_dir: true,
                        size: 0,
                        mtime: None,
                    });
                }
            }
            return Ok(DirListing { path: String::new(), parent: None, entries });
        }
        #[cfg(not(target_os = "windows"))]
        {
            return list_dir(Some("/".to_string()));
        }
    }

    let dir = PathBuf::from(&p);
    let rd = std::fs::read_dir(&dir).map_err(|e| format!("无法打开目录：{e}"))?;
    let mut entries = Vec::new();
    for ent in rd.flatten() {
        let Ok(meta) = ent.metadata() else { continue };
        let is_dir = meta.is_dir();
        entries.push(FsEntry {
            name: ent.file_name().to_string_lossy().into_owned(),
            path: ent.path().to_string_lossy().into_owned(),
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
            mtime: mtime_secs(&meta),
        });
    }

    // 驱动器根（如 C:\）的上级是「此电脑」("")；其它取 parent。
    let parent = match dir.parent() {
        Some(par) if !par.as_os_str().is_empty() => Some(par.to_string_lossy().into_owned()),
        _ => Some(String::new()),
    };

    Ok(DirListing { path: p, parent, entries })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default();

    // 单实例：第二次启动（关联文件/右键菜单）把参数转发给已运行的主实例。
    // macOS 走 RunEvent::Opened，无需此插件。需在其它插件之前注册。
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            let actions = cli::parse_args(argv.get(1..).unwrap_or(&[]));
            dispatch_actions(app, actions);
        }));
    }

    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        // 拖出：从窗口内向系统发起原生文件拖放（前端直接调 plugin:drag|start_drag）。
        .plugin(tauri_plugin_drag::init())
        .setup(|app| {
            // 首次启动若带参数（Windows/Linux 关联打开或右键压缩），在此投递。
            #[cfg(not(target_os = "macos"))]
            {
                let args: Vec<String> = std::env::args().skip(1).collect();
                let actions = cli::parse_args(&args);
                dispatch_actions(app.handle(), actions);
            }
            // Windows 去掉原生标题栏，改用前端自绘标题栏（窗口创建时 visible:false，无闪烁）。
            #[cfg(target_os = "windows")]
            {
                use tauri::Manager;
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.set_decorations(false);
                }
            }
            let _ = app;
            Ok(())
        })
        .manage(Arc::new(Jobs::default()))
        .manage(Arc::new(Pending::default()))
        .manage(Arc::new(PendingAsk::default()))
        .manage(Arc::new(QuickLaunch::default()))
        .invoke_handler(tauri::generate_handler![
            list_archive,
            probe_archive,
            extract_archive,
            create_archive,
            archive_add,
            archive_remove,
            test_archive,
            preview_entry,
            cancel_job,
            system_icon,
            pw_list,
            pw_reveal,
            pw_add,
            pw_remove,
            pw_reorder,
            pw_export,
            pw_import,
            system_auth_available,
            system_auth,
            extract_entry_to_temp,
            stage_entries_for_drag,
            default_extract_dir,
            quick_extract_dest,
            request_open_in_main,
            default_create_dest,
            list_dir,
            take_pending_actions,
            take_ask_actions,
            finish_ask_window,
            frontend_ready,
            begin_quick_job,
            end_quick_job,
            install_shell_menu,
            uninstall_shell_menu,
            shell_menu_installed,
            app_platform,
            set_acrylic,
            set_window_border_color,
            file_assoc_supported,
            file_assoc_list,
            file_assoc_set,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = event {
                let mut actions = Vec::new();
                let mut file_paths = Vec::new();
                for u in &urls {
                    if let Some(a) = parse_deep_link(u) {
                        actions.push(a);
                    } else if let Ok(p) = u.to_file_path() {
                        file_paths.push(p.to_string_lossy().to_string());
                    }
                }
                if !file_paths.is_empty() {
                    actions.push(PendingAction::Open { paths: file_paths });
                }
                dispatch_actions(app, actions);
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}
