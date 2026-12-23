//! Finder Quick Action 的安装测试。`services` 模块只在 macOS 编译，其它平台整个文件跳过。
#![cfg(target_os = "macos")]

use std::path::PathBuf;

#[test]
fn finder_workflows_are_valid_plists() {
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("HOME", tmp.path());
    std::env::set_var("ORIGAMI_NO_FINDER_RESTART", "1");

    origami_lib::services::install().unwrap();
    assert!(origami_lib::services::installed());

    let dir = tmp.path().join("Library/Services");
    let workflows: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    let expected = origami_lib::services::SERVICES.len();
    assert_eq!(workflows.len(), expected, "expected {expected} workflows: {workflows:?}");

    for wf in &workflows {
        for name in ["Info.plist", "document.wflow"] {
            let p = wf.join("Contents").join(name);
            let st = std::process::Command::new("/usr/bin/plutil")
                .arg("-lint")
                .arg(&p)
                .status()
                .unwrap();
            assert!(st.success(), "invalid plist: {p:?}");
        }
        let wflow = std::fs::read_to_string(wf.join("Contents/document.wflow")).unwrap();
        assert!(wflow.contains("origami://create?format=") || wflow.contains("origami://extract?mode="));
        assert!(wflow.contains("runWorkflowAsService") || wf.join("Contents/Info.plist").exists());
    }

    origami_lib::services::uninstall().unwrap();
    assert!(!origami_lib::services::installed());
}
