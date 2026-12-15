// Windows 下给 exe 嵌入应用图标（复用 Tauri 版的 icon.ico）。其他平台什么都不做。
fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=origami.rc");
        embed_resource::compile("origami.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("嵌入 Windows 资源失败");
    }
}
