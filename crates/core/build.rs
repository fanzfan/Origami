// unrar_sys 的 C++ 代码用到注册表、CryptGenRandom 等 advapi32 函数，自己却不声明链接。
// 应用里靠 Tauri 的依赖间接带进来；引擎单独链接（单元测试、集成测试）时要显式声明。
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // build.rs 跑在宿主机上，目标平台要读 CARGO_CFG_*。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-lib=advapi32");
    }
}
