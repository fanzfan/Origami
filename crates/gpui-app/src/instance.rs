//! 单实例（对应 Tauri 版的 `tauri-plugin-single-instance`）。
//!
//! 资源管理器多选后用右键菜单（`%1`）或双击关联文件时，每个文件各起一个进程。
//! 第一个进程拿到 `instance.lock` 的文件锁成为主实例，在本机回环地址上监听，
//! 把端口和随机令牌写进 `instance.port`；之后的进程拿不到锁，就读这个文件，把
//! 命令行参数（相对路径先转成绝对路径）连同令牌发给主实例后直接退出。
//!
//! 主实例在后台线程里收参数，经 channel 交给界面线程（见 `main.rs` 的 `Dispatcher`）。
//!
//! 退出时有一段空档：监听线程已经应答（次实例随即退出），界面线程却还没取走参数。
//! 所以主实例准备退出时先调 [`Inbox::begin_shutdown`]：之后监听线程不再应答，次实例
//! 会继续重试，等本进程退出、文件锁释放后自己成为主实例；在这之前已经应答过的参数
//! 由 `begin_shutdown` 交回，界面线程处理完才退出。

use std::collections::hash_map::RandomState;
use std::fs::{self, File, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 次实例等主实例写出端口文件、接受连接的最长时间。
const FORWARD_TIMEOUT: Duration = Duration::from_secs(3);
/// 单条消息上限，防止本机其他进程塞大数据。
const MAX_MESSAGE: u64 = 1 << 20;
const ACK: &[u8; 2] = b"ok";

#[derive(serde::Serialize, serde::Deserialize)]
struct Message {
    token: String,
    args: Vec<String>,
}

pub enum Role {
    /// 本进程是主实例；收到的转发参数从这里取。
    Primary(Inbox),
    /// 参数已转交给正在运行的主实例，本进程应直接退出。
    Forwarded,
}

/// 主实例收转发参数的入口。
pub struct Inbox {
    rx: Receiver<Vec<String>>,
    /// 为 true 时监听线程不再接收、不再应答。监听线程在“发进 channel”的整个过程中持有这把锁，
    /// 所以 `begin_shutdown` 拿到锁后，已经应答过的参数一定都在 channel 里。
    closing: Arc<Mutex<bool>>,
}

impl Inbox {
    /// 取走目前收到的全部参数。
    pub fn take(&self) -> Vec<Vec<String>> {
        self.rx.try_iter().collect()
    }

    /// 准备退出：从此不再应答新的转发，并交回已应答但还没取走的参数。返回非空时撤销
    /// 退出状态（调用方要先处理这些参数，不能退出）。
    pub fn begin_shutdown(&self) -> Vec<Vec<String>> {
        let mut closing = self.closing.lock().unwrap_or_else(|e| e.into_inner());
        *closing = true;
        let pending = self.take();
        if !pending.is_empty() {
            *closing = false;
        }
        pending
    }
}

fn lock_path() -> PathBuf {
    crate::paths::cache_dir().join("instance.lock")
}

fn port_path() -> PathBuf {
    crate::paths::cache_dir().join("instance.port")
}

fn random_token() -> String {
    // 不引入随机数库：两次独立种子的 SipHash 加上 pid 和时间，足以防止猜测。
    let mut out = String::new();
    for salt in 0..2u64 {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(salt);
        h.write_u32(std::process::id());
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

/// 参数里的相对路径按本进程的工作目录转成绝对路径；主实例的工作目录可能不同。
fn absolutize(args: &[String]) -> Vec<String> {
    args.iter()
        .map(|a| {
            if a.starts_with("--") || a.starts_with("origami://") {
                return a.clone();
            }
            std::path::absolute(a).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| a.clone())
        })
        .collect()
}

/// 决定本进程的角色。出任何意外（目录不可写、端口文件坏掉、主实例不应答）都退回
/// 独立运行，宁可多开一个窗口，也不能把用户的操作丢掉。
pub fn acquire(args: &[String]) -> Role {
    let _ = fs::create_dir_all(crate::paths::cache_dir());
    let lock = match OpenOptions::new().create(true).truncate(false).write(true).open(lock_path()) {
        Ok(f) => f,
        Err(_) => return standalone(),
    };
    let args = absolutize(args);
    allow_foreground();
    // 主实例可能刚拿到锁还没写端口文件、端口文件是上次遗留的，或者主实例正在退出
    // （不再应答，退出后锁释放）。所以在超时内交替尝试“转发”和“自己拿锁”。
    let deadline = Instant::now() + FORWARD_TIMEOUT;
    loop {
        match lock.try_lock() {
            Ok(()) => return serve(lock),
            Err(fs::TryLockError::WouldBlock) => {}
            Err(fs::TryLockError::Error(_)) => return standalone(),
        }
        if try_forward(&args).is_some() {
            return Role::Forwarded;
        }
        if Instant::now() >= deadline {
            return standalone();
        }
        std::thread::sleep(Duration::from_millis(60));
    }
}

/// 不做单实例：返回一个永远收不到消息的 channel。
fn standalone() -> Role {
    let (_tx, rx) = mpsc::channel();
    Role::Primary(Inbox { rx, closing: Arc::new(Mutex::new(false)) })
}

fn serve(lock: File) -> Role {
    let listener = match TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))) {
        Ok(l) => l,
        Err(_) => return standalone(),
    };
    let port = match listener.local_addr() {
        Ok(a) => a.port(),
        Err(_) => return standalone(),
    };
    let token = random_token();
    // 先写临时文件再改名，次实例不会读到半截内容。
    let tmp = port_path().with_extension("tmp");
    if fs::write(&tmp, format!("{port} {token}")).and_then(|_| fs::rename(&tmp, port_path())).is_err() {
        return standalone();
    }
    // 锁随进程存活；进程退出时系统释放。
    std::mem::forget(lock);
    let (tx, rx) = mpsc::channel();
    let closing = Arc::new(Mutex::new(false));
    let gate = closing.clone();
    std::thread::Builder::new()
        .name("single-instance".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = String::new();
                if (&mut stream).take(MAX_MESSAGE).read_to_string(&mut buf).is_err() {
                    continue;
                }
                let Ok(msg) = serde_json::from_str::<Message>(&buf) else { continue };
                if msg.token != token {
                    continue;
                }
                {
                    let closing = gate.lock().unwrap_or_else(|e| e.into_inner());
                    // 正在退出：不应答，次实例会重试并在本进程退出后接管。
                    if *closing {
                        continue;
                    }
                    if tx.send(msg.args).is_err() {
                        break;
                    }
                }
                // 应答：次实例据此确认参数确实交到了 Origami 主实例手里。
                let _ = stream.write_all(ACK);
            }
        })
        .ok();
    Role::Primary(Inbox { rx, closing })
}

/// 本进程是用户刚触发的前台进程；把前台权限让出去，主实例才能把窗口提到最前。
fn allow_foreground() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

/// 把参数交给主实例，收到应答才算成功。
fn try_forward(args: &[String]) -> Option<()> {
    let text = fs::read_to_string(port_path()).ok()?;
    let (port, token) = text.trim().split_once(' ')?;
    let port: u16 = port.parse().ok()?;
    let mut stream =
        TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(500)).ok()?;
    let body = serde_json::to_vec(&Message { token: token.to_string(), args: args.to_vec() }).ok()?;
    stream.write_all(&body).ok()?;
    stream.shutdown(std::net::Shutdown::Write).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut ack = [0u8; 2];
    stream.read_exact(&mut ack).ok()?;
    (&ack == ACK).then_some(())
}

#[cfg(test)]
mod tests {
    use super::{absolutize, random_token, Inbox};
    use std::sync::{mpsc, Arc, Mutex};

    #[test]
    fn shutdown_returns_acked_args_and_reopens() {
        let (tx, rx) = mpsc::channel();
        let inbox = Inbox { rx, closing: Arc::new(Mutex::new(false)) };
        tx.send(vec!["--compress=zip".into(), "b.txt".into()]).unwrap();
        // 已应答、还没取走的参数要交回，并撤销退出状态。
        assert_eq!(inbox.begin_shutdown().len(), 1);
        assert!(!*inbox.closing.lock().unwrap());
        // 没有待处理的参数：进入退出状态，监听线程从此不再应答。
        assert!(inbox.begin_shutdown().is_empty());
        assert!(*inbox.closing.lock().unwrap());
    }

    #[test]
    fn tokens_differ_and_paths_become_absolute() {
        assert_ne!(random_token(), random_token());
        assert_eq!(random_token().len(), 32);
        let out = absolutize(&["--compress=zip".into(), "a.txt".into(), "origami://x".into()]);
        assert_eq!(out[0], "--compress=zip");
        assert!(std::path::Path::new(&out[1]).is_absolute());
        assert_eq!(out[2], "origami://x");
    }
}
