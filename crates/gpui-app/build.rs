// Windows 下给 exe 嵌入应用图标（复用 Tauri 版的 icon.ico），并补上 unrar 需要的系统库。
// macOS 补上系统认证用的框架。
fn main() {
    // unrar_sys 的 C++ 代码用到 CryptGenRandom 等 advapi32 函数，自己却不声明链接；
    // Tauri 版靠别的依赖间接带进来，这里要显式链接。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-lib=advapi32");
    }
    // sysauth.rs 按名字取 LAContext 类，框架没加载时会直接 panic。Tauri 版由 WebKit 间接加载，
    // 这里没有 WebKit，要显式链接。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-lib=framework=LocalAuthentication");
    }
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=origami.rc");
        embed_resource::compile("origami.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("嵌入 Windows 资源失败");
    }
}
