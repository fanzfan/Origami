use origami_core::create::{create, CreateOptions};
use origami_core::extract::{extract, test_archive, ConflictAction, ConflictReply, ExtractOptions, OnConflict};
use origami_core::list::{list, ListOptions};
use origami_core::{CancelToken, Ctx, LazyPasswords, NoProgress, Progress};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

fn ctx() -> Ctx {
    Ctx::silent()
}

fn make_sources(dir: &Path) -> Vec<String> {
    let root = dir.join("数据目录");
    fs::create_dir_all(root.join("子目录")).unwrap();
    fs::write(root.join("说明文件.txt"), "你好，世界！hello world\n".repeat(100)).unwrap();
    fs::write(root.join("子目录/data.bin"), vec![0u8, 1, 2, 3, 255, 128]).unwrap();
    fs::write(dir.join("单独文件.md"), "# 标题\n内容").unwrap();
    vec![
        root.to_string_lossy().to_string(),
        dir.join("单独文件.md").to_string_lossy().to_string(),
    ]
}

fn make_many_small_sources(dir: &Path) -> Vec<String> {
    let root = dir.join("many-small-files");
    fs::create_dir_all(&root).unwrap();
    for i in 0..8 {
        fs::write(
            root.join(format!("file-{i}.txt")),
            format!("small file {i}\n").repeat(8),
        )
        .unwrap();
    }
    vec![root.to_string_lossy().to_string()]
}

fn create_opts(format: &str, password: Option<&str>) -> CreateOptions {
    CreateOptions {
        job_id: "t".into(),
        format: format.into(),
        level: 6,
        threads: 0,
        method: String::new(),
        password: password.map(String::from),
        volume_size: 0,
        exclude_junk: false,
    }
}

fn extract_opts(password: Option<&str>, smart: bool) -> ExtractOptions {
    ExtractOptions {
        job_id: "t".into(),
        password: password.map(String::from),
        fallback_passwords: LazyPasswords::none(),
        encoding: "auto".into(),
        entries: vec![],
        smart,
        on_conflict: OnConflict::Always(ConflictAction::Overwrite),
    }
}

fn list_opts(password: Option<&str>) -> ListOptions {
    ListOptions {
        password: password.map(String::from),
        encoding: "auto".into(),
        fallback_passwords: LazyPasswords::none(),
    }
}

fn roundtrip(format: &str, ext: &str, password: Option<&str>) {
    roundtrip_m(format, ext, password, "");
}

fn roundtrip_m(format: &str, ext: &str, password: Option<&str>, method: &str) {
    roundtrip_mt(format, ext, password, method, 0);
}

fn roundtrip_mt(
    format: &str,
    ext: &str,
    password: Option<&str>,
    method: &str,
    threads: usize,
) {
    let tmp = tempfile::tempdir().unwrap();
    let sources = make_sources(tmp.path());
    let dest = tmp.path().join(format!("out.{ext}"));

    let mut copts = create_opts(format, password);
    copts.method = method.into();
    copts.threads = threads;
    create(&ctx(), &dest, &sources, &copts).unwrap();
    assert!(dest.exists(), "{format}: archive not created");

    let info = list(&dest, &list_opts(password)).unwrap();
    let paths: Vec<&str> = info.entries.iter().map(|e| e.path.as_str()).collect();
    assert!(
        paths.iter().any(|p| p.contains("说明文件.txt")),
        "{format}: missing utf8 名称, got {paths:?}"
    );
    assert!(paths.iter().any(|p| p.contains("data.bin")), "{format}: missing data.bin");

    let out = tmp.path().join("extracted");
    fs::create_dir_all(&out).unwrap();
    let final_dest = extract(&ctx(), &dest, &out, &extract_opts(password, true)).unwrap();
    let base = PathBuf::from(&final_dest);
    // smart mode with two top-level roots -> wraps in "out" folder
    assert!(base.ends_with("out"), "{format}: smart dir expected, got {final_dest}");
    let content = fs::read_to_string(base.join("数据目录/说明文件.txt")).unwrap();
    assert!(content.contains("你好，世界"), "{format}: content mismatch");
    let bin = fs::read(base.join("数据目录/子目录/data.bin")).unwrap();
    assert_eq!(bin, vec![0u8, 1, 2, 3, 255, 128], "{format}: binary mismatch");
    assert!(base.join("单独文件.md").exists(), "{format}: second source missing");

    // integrity test
    test_archive(&ctx(), &dest, "t", password.map(String::from), LazyPasswords::none()).unwrap();
}

#[test]
fn zip_roundtrip() {
    roundtrip("zip", "zip", None);
}

#[test]
fn zip_encrypted_roundtrip() {
    roundtrip("zip", "zip", Some("s3cret!密码"));
}

#[test]
fn sevenz_roundtrip() {
    roundtrip("7z", "7z", None);
}

#[test]
fn sevenz_encrypted_roundtrip() {
    roundtrip("7z", "7z", Some("s3cret!密码"));
}

#[test]
fn tar_gz_roundtrip() {
    roundtrip("tar.gz", "tar.gz", None);
}

#[test]
fn tar_xz_roundtrip() {
    roundtrip("tar.xz", "tar.xz", None);
}

#[test]
fn tar_zst_roundtrip() {
    roundtrip("tar.zst", "tar.zst", None);
}

#[test]
fn tar_bz2_roundtrip() {
    roundtrip("tar.bz2", "tar.bz2", None);
}

#[test]
fn plain_tar_roundtrip() {
    roundtrip("tar", "tar", None);
}

/// 自写自读测不出“别的软件打不开”，这里用系统自带的 libarchive 读一遍。
#[cfg(target_os = "macos")]
#[test]
fn system_libarchive_reads_our_archives() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    fs::create_dir_all(src.join("sub/empty")).unwrap();
    fs::write(src.join("run.sh"), "#!/bin/sh\n").unwrap();
    fs::set_permissions(src.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(src.join("sub/a.txt"), "hello").unwrap();
    fs::write(src.join("zero"), "").unwrap();
    std::os::unix::fs::symlink("run.sh", src.join("link")).unwrap();
    let sources = vec![src.to_string_lossy().to_string()];

    for format in ["zip", "7z", "tar", "tar.gz", "tar.bz2", "tar.xz", "tar.zst"] {
        let dest = tmp.path().join(format!("out.{format}"));
        create(&ctx(), &dest, &sources, &create_opts(format, None)).unwrap();
        let out = tmp.path().join(format!("x-{format}"));
        fs::create_dir(&out).unwrap();
        let run = std::process::Command::new("/usr/bin/bsdtar")
            .args(["-xf".as_ref(), dest.as_os_str(), "-C".as_ref(), out.as_os_str()])
            .output()
            .unwrap();
        assert!(run.status.success(), "{format}: {}", String::from_utf8_lossy(&run.stderr));
        let root = out.join("src");
        assert_eq!(fs::read_to_string(root.join("sub/a.txt")).unwrap(), "hello", "{format}");
        assert!(root.join("sub/empty").is_dir(), "{format}");
        assert_eq!(fs::read(root.join("zero")).unwrap(), b"", "{format}");
        let mode = fs::metadata(root.join("run.sh")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755, "{format}");
    }
}

/// 链接和普通文件混在一起时，7z 条目的可选字段也要一致，否则资源管理器打不开。
#[cfg(windows)]
#[test]
fn system_libarchive_reads_7z_with_links() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    fs::create_dir_all(src.join("empty")).unwrap();
    fs::write(src.join("a.txt"), "hello").unwrap();
    fs::write(src.join("zero"), "").unwrap();
    // 没开开发者模式时不能创建链接。
    if std::os::windows::fs::symlink_file("a.txt", src.join("link")).is_err() {
        return;
    }
    let dest = tmp.path().join("out.7z");
    let mut opts = create_opts("7z", None);
    opts.method = "copy".into(); // 旧系统自带的 tar 可能不支持 LZMA
    create(&ctx(), &dest, &[src.to_string_lossy().to_string()], &opts).unwrap();
    let tar = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/tar.exe");
    let run = std::process::Command::new(tar).arg("-tf").arg(&dest).output().unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let names = String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n");
    for name in ["src/a.txt", "src/zero", "src/empty/", "src/link"] {
        assert!(names.lines().any(|l| l == name), "{names}");
    }
}

fn zip_thread_roundtrip(threads: usize) {
    let tmp = tempfile::tempdir().unwrap();
    let sources = make_many_small_sources(tmp.path());
    let dest = tmp.path().join(format!("threads-{threads}.zip"));
    let mut opts = create_opts("zip", None);
    opts.threads = threads;
    create(&ctx(), &dest, &sources, &opts).unwrap();

    let info = list(&dest, &list_opts(None)).unwrap();
    for i in 0..8 {
        let name = format!("many-small-files/file-{i}.txt");
        assert!(
            info.entries.iter().any(|entry| entry.path == name),
            "ZIP threads={threads}: missing {name}"
        );
    }

    let out = tmp.path().join("extracted");
    fs::create_dir_all(&out).unwrap();
    extract(&ctx(), &dest, &out, &extract_opts(None, false)).unwrap();
    for i in 0..8 {
        let path = out.join(format!("many-small-files/file-{i}.txt"));
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            format!("small file {i}\n").repeat(8),
            "ZIP threads={threads}: content mismatch for file {i}"
        );
    }
}

#[test]
fn zip_threads_one_and_two_roundtrip() {
    for threads in [1, 2] {
        zip_thread_roundtrip(threads);
    }
}

#[test]
fn zip_parallel_incompressible_entries_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("random-data");
    fs::create_dir_all(&root).unwrap();
    let mut expected = Vec::new();
    for file_index in 0..2u64 {
        let mut state = 0x1234_5678_9abc_def0u64 ^ file_index;
        let bytes: Vec<u8> = (0..512 * 1024)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state as u8
            })
            .collect();
        fs::write(root.join(format!("random-{file_index}.bin")), &bytes).unwrap();
        expected.push(bytes);
    }

    let sources = vec![root.to_string_lossy().to_string()];
    let dest = tmp.path().join("random.zip");
    let mut opts = create_opts("zip", None);
    opts.threads = 2;
    create(&ctx(), &dest, &sources, &opts).unwrap();

    let out = tmp.path().join("extracted");
    fs::create_dir_all(&out).unwrap();
    extract(&ctx(), &dest, &out, &extract_opts(None, false)).unwrap();
    for (file_index, bytes) in expected.iter().enumerate() {
        assert_eq!(
            fs::read(out.join(format!("random-data/random-{file_index}.bin"))).unwrap(),
            *bytes,
            "parallel ZIP changed incompressible entry {file_index}"
        );
    }
}

#[test]
fn zip_parallel_cancel_removes_partial_output() {
    let tmp = tempfile::tempdir().unwrap();
    let sources = make_many_small_sources(tmp.path());
    let dest = tmp.path().join("cancelled.zip");
    let mut opts = create_opts("zip", None);
    opts.threads = 2;
    let cancel = CancelToken::new();
    cancel.cancel();
    let ctx = Ctx::new(Arc::new(NoProgress), cancel);

    let error = create(&ctx, &dest, &sources, &opts).unwrap_err();
    assert!(error.is_cancelled(), "got {error:#}");
    assert_eq!(error.to_string(), "CANCELLED");
    assert!(!dest.exists(), "cancelled ZIP output should be removed");
}

#[test]
fn threaded_7z_and_tar_roundtrips() {
    for threads in [1, 2] {
        roundtrip_mt("7z", "7z", None, "", threads);
        roundtrip_mt("tar.xz", "tar.xz", None, "", threads);
        roundtrip_mt("tar.zst", "tar.zst", None, "", threads);
    }
}

#[test]
fn zip_wrong_password_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let sources = make_sources(tmp.path());
    let dest = tmp.path().join("out.zip");
    create(&ctx(), &dest, &sources, &create_opts("zip", Some("right"))).unwrap();

    let out = tmp.path().join("x");
    fs::create_dir_all(&out).unwrap();
    let err = extract(&ctx(), &dest, &out, &extract_opts(Some("wrong"), true)).unwrap_err();
    assert!(err.is_password_required(), "got: {err}");
    assert_eq!(err.to_string(), "PASSWORD_REQUIRED");
}

#[test]
fn fallback_password_is_tried() {
    let tmp = tempfile::tempdir().unwrap();
    let sources = make_sources(tmp.path());
    let dest = tmp.path().join("out.7z");
    create(&ctx(), &dest, &sources, &create_opts("7z", Some("hidden"))).unwrap();

    let out = tmp.path().join("x");
    fs::create_dir_all(&out).unwrap();
    let mut opts = extract_opts(None, true);
    opts.fallback_passwords = LazyPasswords::new(|| vec!["nope".into(), "hidden".into()]);
    extract(&ctx(), &dest, &out, &opts).unwrap();
    assert!(out.join("out/数据目录/说明文件.txt").exists());
}

#[test]
fn selective_extract() {
    let tmp = tempfile::tempdir().unwrap();
    let sources = make_sources(tmp.path());
    let dest = tmp.path().join("out.zip");
    create(&ctx(), &dest, &sources, &create_opts("zip", None)).unwrap();

    let out = tmp.path().join("x");
    fs::create_dir_all(&out).unwrap();
    let mut opts = extract_opts(None, false);
    opts.entries = vec!["数据目录/子目录".into()];
    extract(&ctx(), &dest, &out, &opts).unwrap();
    assert!(out.join("数据目录/子目录/data.bin").exists());
    assert!(!out.join("数据目录/说明文件.txt").exists());
    assert!(!out.join("单独文件.md").exists());
}

#[test]
fn exclude_junk_skips_system_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("项目");
    fs::create_dir_all(root.join("__MACOSX")).unwrap();
    fs::write(root.join("__MACOSX/._a.txt"), "x").unwrap();
    fs::write(root.join(".DS_Store"), "x").unwrap();
    fs::write(root.join("Thumbs.db"), "x").unwrap();
    fs::write(root.join("a.txt"), "keep").unwrap();
    // 顶层直接传入的垃圾文件也要被跳过。
    let stray = tmp.path().join(".DS_Store");
    fs::write(&stray, "x").unwrap();
    let sources = [
        root.to_string_lossy().to_string(),
        stray.to_string_lossy().to_string(),
    ];

    let names = |exclude_junk: bool, file: &str| -> Vec<String> {
        let dest = tmp.path().join(file);
        let mut opts = create_opts("zip", None);
        opts.exclude_junk = exclude_junk;
        create(&ctx(), &dest, &sources, &opts).unwrap();
        list(&dest, &list_opts(None))
            .unwrap()
            .entries
            .into_iter()
            .map(|e| e.path)
            .collect()
    };

    let kept = names(true, "clean.zip");
    assert!(kept.iter().any(|p| p == "项目/a.txt"), "got {kept:?}");
    assert!(
        !kept.iter().any(|p| p.contains("__MACOSX") || p.contains(".DS_Store") || p.contains("Thumbs.db")),
        "junk not excluded: {kept:?}"
    );

    // 关闭过滤时原样打包。
    let all = names(false, "all.zip");
    assert!(all.iter().any(|p| p.contains("__MACOSX")), "got {all:?}");
    assert!(all.iter().any(|p| p == "项目/Thumbs.db"), "got {all:?}");
    assert!(all.iter().any(|p| p == ".DS_Store"), "got {all:?}");
}

#[test]
fn smart_extract_single_root_no_wrap() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("only");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("a.txt"), "x").unwrap();
    let dest = tmp.path().join("single.zip");
    create(
        &ctx(),
        &dest,
        &[root.to_string_lossy().to_string()],
        &create_opts("zip", None),
    )
    .unwrap();

    let out = tmp.path().join("x");
    fs::create_dir_all(&out).unwrap();
    let final_dest = extract(&ctx(), &dest, &out, &extract_opts(None, true)).unwrap();
    // single root "only" -> no wrapper folder
    assert_eq!(PathBuf::from(final_dest), out);
    assert!(out.join("only/a.txt").exists());
}

#[test]
fn volume_split_and_preview() {
    let tmp = tempfile::tempdir().unwrap();
    let big = tmp.path().join("big.bin");
    fs::write(&big, vec![7u8; 300 * 1024]).unwrap();
    let dest = tmp.path().join("vol.zip");
    let mut opts = create_opts("zip", None);
    opts.volume_size = 100 * 1024;
    opts.level = 0; // store so it stays big
    let first = create(
        &ctx(),
        &dest,
        &[big.to_string_lossy().to_string()],
        &opts,
    )
    .unwrap();
    assert!(first.ends_with(".001"), "got {first}");
    assert!(tmp.path().join("vol.zip.002").exists());
    assert!(!dest.exists());

    // preview on a text file in a fresh zip
    let txtdir = tmp.path().join("t");
    fs::create_dir_all(&txtdir).unwrap();
    fs::write(txtdir.join("hello.txt"), "预览内容 OK").unwrap();
    let dest2 = tmp.path().join("p.zip");
    create(
        &ctx(),
        &dest2,
        &[txtdir.join("hello.txt").to_string_lossy().to_string()],
        &create_opts("zip", None),
    )
    .unwrap();
    let pv = origami_core::preview::preview_entry(
        &dest2,
        "hello.txt",
        None,
        LazyPasswords::none(),
        "auto",
    )
    .unwrap();
    assert_eq!(pv.kind, "text");
    assert!(pv.text.unwrap().contains("预览内容"));
}

#[test]
fn zip_method_roundtrips() {
    for m in ["bzip2", "zstd", "xz", "ppmd", "store"] {
        roundtrip_m("zip", "zip", None, m);
    }
}

#[test]
fn sevenz_method_roundtrips() {
    for m in ["bzip2", "zstd", "ppmd", "copy"] {
        roundtrip_m("7z", "7z", None, m);
    }
}

fn edit_roundtrip(format: &str, ext: &str, password: Option<&str>) {
    use origami_core::edit::{add_files, remove_entries, EditOptions};
    let tmp = tempfile::tempdir().unwrap();
    let sources = make_sources(tmp.path());
    let dest = tmp.path().join(format!("e.{ext}"));
    create(&ctx(), &dest, &sources, &create_opts(format, password)).unwrap();

    let eopts = EditOptions {
        job_id: "t".into(),
        password: password.map(String::from),
        encoding: "auto".into(),
    };
    // 添加一个新文件到 数据目录/ 下
    let newfile = tmp.path().join("新增.txt");
    fs::write(&newfile, "added content 新增").unwrap();
    add_files(
        &ctx(),
        &dest,
        &[newfile.to_string_lossy().to_string()],
        "数据目录",
        &eopts,
    )
    .unwrap();
    // 删除原有文件与一个目录
    remove_entries(
        &ctx(),
        &dest,
        &["数据目录/子目录".into(), "单独文件.md".into()],
        &eopts,
    )
    .unwrap();

    let info = list(&dest, &list_opts(password)).unwrap();
    let paths: Vec<&str> = info.entries.iter().map(|e| e.path.as_str()).collect();
    assert!(
        paths.iter().any(|p| p.trim_end_matches('/') == "数据目录/新增.txt"),
        "{format}: added file missing, got {paths:?}"
    );
    assert!(
        !paths.iter().any(|p| p.contains("data.bin") || p.contains("单独文件.md")),
        "{format}: removed entries still present, got {paths:?}"
    );
    assert!(
        paths.iter().any(|p| p.contains("说明文件.txt")),
        "{format}: untouched entry lost, got {paths:?}"
    );

    // 解压验证内容
    let out = tmp.path().join("edited-out");
    fs::create_dir_all(&out).unwrap();
    extract(&ctx(), &dest, &out, &extract_opts(password, false)).unwrap();
    let added = fs::read_to_string(out.join("数据目录/新增.txt")).unwrap();
    assert!(added.contains("新增"), "{format}: added content mismatch");
    assert!(out.join("数据目录/说明文件.txt").exists());
    assert!(!out.join("数据目录/子目录").exists());
}

#[test]
fn zip_edit() {
    edit_roundtrip("zip", "zip", None);
}

#[test]
fn zip_edit_encrypted() {
    edit_roundtrip("zip", "zip", Some("pw编辑"));
}

#[test]
fn sevenz_edit() {
    edit_roundtrip("7z", "7z", None);
}

#[test]
fn tar_gz_edit() {
    edit_roundtrip("tar.gz", "tar.gz", None);
}

#[test]
fn gbk_filename_detection() {
    // Build a zip with GBK-encoded filename bytes (no UTF-8 flag).
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("gbk.zip");
    {
        use std::io::Write;
        let f = fs::File::create(&dest).unwrap();
        let mut w = zip::ZipWriter::new(f);
        let (gbk_bytes, _, _) = encoding_rs::GBK.encode("中文文档.txt");
        let name = unsafe { String::from_utf8_unchecked(gbk_bytes.into_owned()) };
        let opts: zip::write::SimpleFileOptions = Default::default();
        w.start_file(name, opts).unwrap();
        w.write_all("gbk test".as_bytes()).unwrap();
        w.finish().unwrap();
    }
    let info = list(&dest, &list_opts(None)).unwrap();
    assert_eq!(info.entries.len(), 1);
    assert_eq!(info.entries[0].path, "中文文档.txt", "auto-detect GBK failed: {:?}", info.entries[0].path);
}

/// 进度经 `ProgressSink` 送达调用方：条目名、字节进度，最后一条 `done = true`。
#[test]
fn progress_is_reported_through_sink() {
    let tmp = tempfile::tempdir().unwrap();
    let sources = make_sources(tmp.path());
    let dest = tmp.path().join("progress.zip");
    let seen: Arc<Mutex<Vec<Progress>>> = Arc::default();
    let sink = {
        let seen = seen.clone();
        move |p: &Progress| seen.lock().unwrap().push(p.clone())
    };
    let ctx = Ctx::new(Arc::new(sink), CancelToken::new());

    create(&ctx, &dest, &sources, &create_opts("zip", None)).unwrap();
    let out = tmp.path().join("progress-out");
    extract(&ctx, &dest, &out, &extract_opts(None, false)).unwrap();

    let seen = seen.lock().unwrap();
    assert!(seen.iter().all(|p| p.job_id == "t"), "{seen:?}");
    let done: Vec<_> = seen.iter().filter(|p| p.done).collect();
    assert_eq!(done.len(), 2, "create 与 extract 各结束一次: {seen:?}");
    assert!(seen.last().unwrap().done);
}

// ---------------- 修改时间与时区 ----------------
//
// 期望值都不取决于运行机器的时区：带 UT 字段的断言在任何时区下结果相同；依赖本地时区的断言
// 放在指定了 `TZ` 的子进程里跑（见 `run_in_zones`）。

/// 2026-12-23 14:56:00 UTC（东八区 22:56）与 2026-07-01 04:00:00 UTC，分处冬、夏令时。
const WINTER: i64 = 1_798_037_760;
const SUMMER: i64 = 1_782_878_400;

type DosDigits = (u16, u8, u8, u8, u8, u8);

fn write_with_mtime(path: &Path, secs: i64) -> String {
    fs::write(path, format!("mtime {secs}")).unwrap();
    let modified = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs as u64);
    fs::set_times(path, fs::FileTimes::new().set_modified(modified)).unwrap();
    path.to_string_lossy().to_string()
}

fn file_mtime(path: &Path) -> i64 {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    modified.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

fn listed_mtime(archive: &Path, password: Option<&str>, name: &str) -> i64 {
    let info = list(archive, &list_opts(password)).unwrap();
    let entry = info.entries.iter().find(|e| e.path == name).expect(name);
    entry.mtime.expect("条目应有修改时间")
}

/// 直接用 zip 库读出条目头里的原始 DOS 时间与 UT 字段，不经过引擎换算。
fn raw_times(archive: &Path, name: &str) -> (DosDigits, Option<u32>) {
    let mut ar = zip::ZipArchive::new(fs::File::open(archive).unwrap()).unwrap();
    let index = ar.index_for_name(name).expect(name);
    let f = ar.by_index_raw(index).unwrap();
    let dt = f.last_modified().unwrap();
    let ut = f.extra_data_fields().find_map(|x| match x {
        zip::extra_fields::ExtraField::ExtendedTimestamp(ts) => ts.mod_time(),
        _ => None,
    });
    ((dt.year(), dt.month(), dt.day(), dt.hour(), dt.minute(), dt.second()), ut)
}

/// 模拟外部工具打的 ZIP：DOS 时间任意指定，UT 字段可有可无。
fn write_external_zip(dest: &Path, entries: &[(&str, DosDigits, Option<i32>)]) {
    use std::io::Write;
    let mut w = zip::ZipWriter::new(fs::File::create(dest).unwrap());
    for (name, (y, mo, d, h, mi, s), ut) in entries {
        let dt = zip::DateTime::from_date_and_time(*y, *mo, *d, *h, *mi, *s).unwrap();
        let mut opts = zip::write::FullFileOptions::default().last_modified_time(dt);
        if let Some(ut) = ut {
            let mut data = vec![1u8];
            data.extend(ut.to_le_bytes());
            opts.add_extra_field(0x5455, data, false).unwrap();
        }
        w.start_file(*name, opts).unwrap();
        w.write_all(name.as_bytes()).unwrap();
    }
    w.finish().unwrap();
}

/// 以给定的 POSIX `TZ` 在子进程里重跑名为 `test` 的测试；在子进程中则执行 `body(时区)`。
/// 当前进程的时区不能改：测试并行运行，`setenv` 会影响其他测试。POSIX 规则串不依赖 tzdata。
/// Windows 的本地时区不受 `TZ` 控制，因此只在 Unix 上使用。
#[cfg(unix)]
fn run_in_zones(test: &str, body: impl Fn(&Zone)) {
    const MARK: &str = "ORIGAMI_TEST_ZONE";
    if let Ok(tz) = std::env::var(MARK) {
        return body(ZONES.iter().find(|z| z.tz == tz).unwrap());
    }
    for zone in ZONES {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([test, "--exact", "--nocapture"])
            .env("TZ", zone.tz)
            .env(MARK, zone.tz)
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.status.success(), "TZ={}:\n{text}", zone.tz);
        assert!(text.contains("1 passed"), "子进程没有跑到 {test}:\n{text}");
    }
}

#[cfg(unix)]
struct Zone {
    tz: &'static str,
    /// 冬令时（标准时间）偏移，秒。
    winter_offset: i64,
    /// WINTER / SUMMER 两个时刻的本地墙上时间。
    winter_local: DosDigits,
    summer_local: DosDigits,
}

#[cfg(unix)]
const ZONES: &[Zone] = &[
    Zone {
        tz: "CST-8",
        winter_offset: 8 * 3600,
        winter_local: (2026, 12, 23, 22, 56, 0),
        summer_local: (2026, 7, 1, 12, 0, 0),
    },
    Zone {
        tz: "EST5EDT,M3.2.0,M11.1.0",
        winter_offset: -5 * 3600,
        winter_local: (2026, 12, 23, 9, 56, 0),
        summer_local: (2026, 7, 1, 0, 0, 0),
    },
    Zone {
        tz: "UTC0",
        winter_offset: 0,
        winter_local: (2026, 12, 23, 14, 56, 0),
        summer_local: (2026, 7, 1, 4, 0, 0),
    },
];

/// 新建 → 列表 → 解压，修改时间精确到秒不变（奇数秒只有 UT 能保住，DOS 精度是 2 秒）。
#[test]
fn zip_mtime_roundtrip() {
    // (密码, 线程数)：分别走串行、并行合并、AES 三条写入路径。
    for (password, threads) in [(None, 1), (None, 4), (Some("pw"), 0)] {
        let tmp = tempfile::tempdir().unwrap();
        let sources = vec![
            write_with_mtime(&tmp.path().join("w.txt"), WINTER + 1),
            write_with_mtime(&tmp.path().join("s.txt"), SUMMER + 1),
        ];
        let dest = tmp.path().join("t.zip");
        let mut opts = create_opts("zip", password);
        opts.threads = threads;
        create(&ctx(), &dest, &sources, &opts).unwrap();

        let out = tmp.path().join("out");
        extract(&ctx(), &dest, &out, &extract_opts(password, false)).unwrap();
        for (name, secs) in [("w.txt", WINTER + 1), ("s.txt", SUMMER + 1)] {
            assert_eq!(raw_times(&dest, name).1, Some(secs as u32), "{name} threads={threads}");
            assert_eq!(listed_mtime(&dest, password, name), secs, "{name} threads={threads}");
            assert_eq!(file_mtime(&out.join(name)), secs, "{name} threads={threads}");
        }
    }
}

/// 外部 ZIP 同时有 UT 与 DOS 时间时以 UT 为准；编辑后，新增与保留的条目时间都正确。
#[test]
fn zip_external_ut_wins_and_survives_edit() {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("ext.zip");
    // DOS 时间故意与 UT 相差数年，任何时区都不可能碰巧相等。
    write_external_zip(&dest, &[("old.txt", (2001, 2, 3, 4, 5, 6), Some(WINTER as i32))]);
    assert_eq!(listed_mtime(&dest, None, "old.txt"), WINTER);

    let added = write_with_mtime(&tmp.path().join("new.txt"), SUMMER + 1);
    let opts = origami_core::edit::EditOptions {
        job_id: "t".into(),
        password: None,
        encoding: "auto".into(),
    };
    origami_core::edit::add_files(&ctx(), &dest, &[added], "", &opts).unwrap();
    assert_eq!(listed_mtime(&dest, None, "old.txt"), WINTER);
    assert_eq!(listed_mtime(&dest, None, "new.txt"), SUMMER + 1);

    let out = tmp.path().join("out");
    extract(&ctx(), &dest, &out, &extract_opts(None, false)).unwrap();
    assert_eq!(file_mtime(&out.join("old.txt")), WINTER);
    assert_eq!(file_mtime(&out.join("new.txt")), SUMMER + 1);
}

/// 只有 DOS 时间的外部 ZIP 按该时刻的本地时区（含夏令时）解释。
#[cfg(unix)]
#[test]
fn zip_external_dos_time_is_local() {
    run_in_zones("zip_external_dos_time_is_local", |zone| {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("dos.zip");
        write_external_zip(
            &dest,
            &[
                ("w.txt", zone.winter_local, None),
                ("s.txt", zone.summer_local, None),
                // 美东 2026-03-08 02:30 被夏令时跳过：按跳变前的偏移解释，不能丢失时间。
                ("gap.txt", (2026, 3, 8, 2, 30, 0), None),
            ],
        );
        let out = tmp.path().join("out");
        extract(&ctx(), &dest, &out, &extract_opts(None, false)).unwrap();
        let gap = 1_772_937_000 - zone.winter_offset; // 2026-03-08 02:30:00 UTC 减偏移
        for (name, secs) in [("w.txt", WINTER), ("s.txt", SUMMER), ("gap.txt", gap)] {
            assert_eq!(listed_mtime(&dest, None, name), secs, "{name}");
            assert_eq!(file_mtime(&out.join(name)), secs, "{name}");
        }
    });
}

/// 新建与编辑写入的 DOS 时间是本地时间，供只认 DOS 时间的工具使用。
#[cfg(unix)]
#[test]
fn zip_writes_local_dos_time() {
    run_in_zones("zip_writes_local_dos_time", |zone| {
        for threads in [1, 4] {
            let tmp = tempfile::tempdir().unwrap();
            let sources = vec![
                write_with_mtime(&tmp.path().join("w.txt"), WINTER),
                write_with_mtime(&tmp.path().join("s.txt"), SUMMER),
            ];
            let dest = tmp.path().join("t.zip");
            let mut opts = create_opts("zip", None);
            opts.threads = threads;
            create(&ctx(), &dest, &sources, &opts).unwrap();
            assert_eq!(raw_times(&dest, "w.txt"), (zone.winter_local, Some(WINTER as u32)));
            assert_eq!(raw_times(&dest, "s.txt"), (zone.summer_local, Some(SUMMER as u32)));
        }

        // 编辑：保留条目的 DOS 时间与 UT 都原样不动（ZipCrypto 可能用 DOS 时间校验密码）。
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("ext.zip");
        let dos_only = (2020, 5, 6, 7, 8, 10);
        write_external_zip(
            &dest,
            &[
                ("ut.txt", (2001, 2, 3, 4, 5, 6), Some(SUMMER as i32)),
                ("dos.txt", dos_only, None),
            ],
        );
        let added = write_with_mtime(&tmp.path().join("new.txt"), WINTER);
        let opts = origami_core::edit::EditOptions {
            job_id: "t".into(),
            password: None,
            encoding: "auto".into(),
        };
        origami_core::edit::add_files(&ctx(), &dest, &[added], "", &opts).unwrap();
        assert_eq!(raw_times(&dest, "ut.txt"), ((2001, 2, 3, 4, 5, 6), Some(SUMMER as u32)));
        assert_eq!(raw_times(&dest, "dos.txt"), (dos_only, None));
        assert_eq!(raw_times(&dest, "new.txt"), (zone.winter_local, Some(WINTER as u32)));
    });
}

/// 手工拼一个最小的 RAR4（单文件、仅存储），可指定任意 DOS 时间。
fn write_rar4(dest: &Path, name: &str, (y, mo, d, h, mi, s): DosDigits, data: &[u8]) {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = flate2::Crc::new();
        crc.update(bytes);
        crc.sum()
    }
    // 块头：低 16 位 CRC32，后跟类型、标志、头长度与各类型自己的字段。
    fn block(kind: u8, flags: u16, fields: &[u8]) -> Vec<u8> {
        let mut head = vec![kind];
        head.extend(flags.to_le_bytes());
        head.extend((fields.len() as u16 + 7).to_le_bytes());
        head.extend(fields);
        let mut out = (crc32(&head) as u16).to_le_bytes().to_vec();
        out.extend(head);
        out
    }
    let date = (u32::from(y) - 1980) << 9 | u32::from(mo) << 5 | u32::from(d);
    let time = u32::from(h) << 11 | u32::from(mi) << 5 | u32::from(s) / 2;
    let size = (data.len() as u32).to_le_bytes();
    let mut file = Vec::new();
    file.extend(size); // 压缩后大小
    file.extend(size); // 原始大小
    file.push(3); // 宿主系统：Unix
    file.extend(crc32(data).to_le_bytes());
    file.extend((date << 16 | time).to_le_bytes());
    file.extend([20, 0x30]); // 解压所需版本 2.0；仅存储
    file.extend((name.len() as u16).to_le_bytes());
    file.extend(0o100644u32.to_le_bytes());
    file.extend(name.as_bytes());

    let mut out = b"Rar!\x1a\x07\x00".to_vec();
    out.extend(block(0x73, 0, &[0; 6]));
    out.extend(block(0x74, 0x8000, &file));
    out.extend(data);
    out.extend(block(0x7b, 0x4000, &[]));
    fs::write(dest, out).unwrap();
}

/// RAR 的 DOS 时间同样是本地时间，且列表结果与 libunrar 解压时自己写到文件上的时间一致。
#[cfg(unix)]
#[test]
fn rar_dos_time_is_local() {
    run_in_zones("rar_dos_time_is_local", |zone| {
        for (local, secs) in [(zone.winter_local, WINTER), (zone.summer_local, SUMMER)] {
            let tmp = tempfile::tempdir().unwrap();
            let rar = tmp.path().join("t.rar");
            write_rar4(&rar, "f.txt", local, b"rar time");
            assert_eq!(listed_mtime(&rar, None, "f.txt"), secs);

            let out = tmp.path().join("out");
            extract(&ctx(), &rar, &out, &extract_opts(None, false)).unwrap();
            assert_eq!(fs::read(out.join("f.txt")).unwrap(), b"rar time");
            assert_eq!(file_mtime(&out.join("f.txt")), secs);
        }
    });
}

/// 并行合并时同名条目必须报错，不能静默丢掉其中一个，也不能动已有的目标文件。
#[test]
fn zip_duplicate_names_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let mut sources = Vec::new();
    for dir in ["a", "b"] {
        fs::create_dir(tmp.path().join(dir)).unwrap();
        sources.push(write_with_mtime(&tmp.path().join(dir).join("same.txt"), WINTER));
    }
    let dest = tmp.path().join("dup.zip");
    fs::write(&dest, "existing").unwrap();
    let mut opts = create_opts("zip", None);
    opts.threads = 4;
    let err = create(&ctx(), &dest, &sources, &opts).unwrap_err();
    assert!(err.to_string().contains("same.txt"), "{err}");
    assert_eq!(fs::read(&dest).unwrap(), b"existing");
}

fn edit_opts() -> origami_core::edit::EditOptions {
    origami_core::edit::EditOptions {
        job_id: "t".into(),
        password: None,
        encoding: "auto".into(),
    }
}

/// 手工拼 ZIP 用的条目：仅存储，各字节原样写入，用来构造 zip 库写不出的形式。
#[derive(Default)]
struct RawEntry {
    name: Vec<u8>,
    data: Vec<u8>,
    flags: u16,
    local_extra: Vec<u8>,
    central_extra: Vec<u8>,
    /// 数据之后的字节（data descriptor）。
    tail: Vec<u8>,
    /// 中央目录里的大小写成全 1，实际值由 `central_extra` 的 ZIP64 字段给出。
    zip64: bool,
}

impl RawEntry {
    fn crc(&self) -> u32 {
        let mut crc = flate2::Crc::new();
        crc.update(&self.data);
        crc.sum()
    }

    /// 本地头与中央目录头共有的部分：从标志位到扩展字段长度。
    fn common(&self, extra: &[u8], in_central: bool) -> Vec<u8> {
        let mut b = self.flags.to_le_bytes().to_vec();
        b.extend(0u16.to_le_bytes()); // 仅存储
        b.extend([0x44, 0x33, 0x55, 0x52]); // DOS 时间与日期
        let deferred = !in_central && self.flags & 8 != 0;
        b.extend(if deferred { 0 } else { self.crc() }.to_le_bytes());
        let size = match (deferred, self.zip64) {
            (_, true) => u32::MAX,
            (true, _) => 0,
            _ => self.data.len() as u32,
        };
        b.extend(size.to_le_bytes());
        b.extend(size.to_le_bytes());
        b.extend((self.name.len() as u16).to_le_bytes());
        b.extend((extra.len() as u16).to_le_bytes());
        b
    }

    /// 本地头 + 数据 + data descriptor。
    fn local(&self) -> Vec<u8> {
        let mut b = b"PK\x03\x04\x2d\x00".to_vec();
        b.extend(self.common(&self.local_extra, false));
        for part in [&self.name, &self.local_extra, &self.data, &self.tail] {
            b.extend(part);
        }
        b
    }

    fn central(&self, offset: u32) -> Vec<u8> {
        let mut b = b"PK\x01\x02\x2d\x03\x2d\x00".to_vec();
        b.extend(self.common(&self.central_extra, true));
        b.extend(4u16.to_le_bytes()); // 注释长度
        b.extend([0, 0, 1, 0]); // 卷号、内部属性
        b.extend((0o100_640u32 << 16).to_le_bytes());
        b.extend(offset.to_le_bytes());
        for part in [&self.name[..], &self.central_extra, b"note"] {
            b.extend(part);
        }
        b
    }

    /// 带 `PK\x07\x08` 签名（可选）的 data descriptor。
    fn descriptor(&self, signed: bool, wide: bool) -> Vec<u8> {
        let mut b = if signed { b"PK\x07\x08".to_vec() } else { Vec::new() };
        b.extend(self.crc().to_le_bytes());
        for _ in 0..2 {
            let size = (self.data.len() as u64).to_le_bytes();
            b.extend(&size[..if wide { 8 } else { 4 }]);
        }
        b
    }
}

fn write_raw_zip(dest: &Path, prefix: &[u8], entries: &[RawEntry]) {
    let mut out = prefix.to_vec();
    let mut central = Vec::new();
    for e in entries {
        central.extend(e.central(out.len() as u32));
        out.extend(e.local());
    }
    let start = out.len() as u32;
    out.extend(&central);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend(7u16.to_le_bytes());
    out.extend(b"archive");
    fs::write(dest, out).unwrap();
}

/// 断言 `e` 在归档中逐字节未变：中央目录头只有偏移不同，且偏移处就是原来的本地数据。
fn assert_raw_kept(archive: &Path, e: &RawEntry) {
    let bytes = fs::read(archive).unwrap();
    let want = e.central(0);
    let what = String::from_utf8_lossy(&e.name).into_owned();
    let at = bytes
        .windows(want.len())
        .position(|w| w[..42] == want[..42] && w[46..] == want[46..])
        .unwrap_or_else(|| panic!("{what}: 中央目录头被改动"));
    let offset = u32::from_le_bytes(bytes[at + 42..at + 46].try_into().unwrap()) as usize;
    assert!(bytes[offset..].starts_with(&e.local()), "{what}: 本地条目被改动");
}

/// 编辑 ZipCrypto 加密的包后，保留条目仍带加密标记，用原密码能解开。
#[test]
fn zip_edit_keeps_zipcrypto() {
    use origami_core::edit::{add_files, remove_entries};
    use std::io::Write;
    use zip::unstable::write::FileOptionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("enc.zip");
    let mut w = zip::ZipWriter::new(fs::File::create(&dest).unwrap());
    for name in ["a.txt", "b.txt"] {
        let opts = zip::write::SimpleFileOptions::default()
            .with_deprecated_encryption(b"pw")
            .unwrap();
        w.start_file(name, opts).unwrap();
        w.write_all(name.repeat(50).as_bytes()).unwrap();
    }
    w.finish().unwrap();

    let added = write_with_mtime(&tmp.path().join("new.txt"), WINTER);
    // 加密包里添加文件必须给出正确的密码，否则新文件会以明文混进去。
    let before = fs::read(&dest).unwrap();
    for password in [None, Some("wrong".to_string())] {
        let opts = origami_core::edit::EditOptions { password, ..edit_opts() };
        let err = add_files(&ctx(), &dest, std::slice::from_ref(&added), "", &opts).unwrap_err();
        assert!(err.is_password_required(), "{err}");
        assert_eq!(fs::read(&dest).unwrap(), before);
    }
    let opts = origami_core::edit::EditOptions { password: Some("pw".into()), ..edit_opts() };
    add_files(&ctx(), &dest, &[added], "", &opts).unwrap();
    // 删除不涉及内容，不需要密码。
    remove_entries(&ctx(), &dest, &["b.txt".into()], &edit_opts()).unwrap();

    let info = list(&dest, &list_opts(None)).unwrap();
    let flags: Vec<_> = info.entries.iter().map(|e| (e.path.as_str(), e.encrypted)).collect();
    assert_eq!(flags, [("a.txt", true), ("new.txt", true)]);
    test_archive(&ctx(), &dest, "t", Some("pw".into()), LazyPasswords::none()).unwrap();
    let out = tmp.path().join("out");
    extract(&ctx(), &dest, &out, &extract_opts(Some("pw"), false)).unwrap();
    assert_eq!(fs::read_to_string(out.join("a.txt")).unwrap(), "a.txt".repeat(50));
}

/// 文件名字节、扩展字段、各种 data descriptor、ZIP64 条目、自解压前缀与注释在编辑后都不变。
#[test]
fn zip_edit_keeps_entries_byte_for_byte() {
    use origami_core::edit::{add_files, remove_entries};

    let ut = [b"UT\x05\x00\x01".as_slice(), &(WINTER as i32).to_le_bytes()].concat();
    let unknown = b"\xfe\xca\x03\x00abc".to_vec();
    let mut entries = vec![RawEntry {
        // "中文.txt" 的 GBK 字节，无 UTF-8 标记。
        name: b"\xd6\xd0\xce\xc4.txt".to_vec(),
        data: b"gbk".to_vec(),
        local_extra: [ut.clone(), unknown.clone()].concat(),
        central_extra: [ut, unknown].concat(),
        ..Default::default()
    }];
    for (signed, wide) in [(true, false), (false, false), (true, true), (false, true)] {
        // 空文件的 64 位描述符最容易误判成 32 位。
        for data in ["", "streamed"] {
            let mut e = RawEntry {
                name: format!("dd-{signed}-{wide}-{}", data.len()).into_bytes(),
                data: data.into(),
                flags: 8,
                ..Default::default()
            };
            e.tail = e.descriptor(signed, wide);
            entries.push(e);
        }
    }
    let sizes = [b"\x01\x00\x10\x00".as_slice(), &5u64.to_le_bytes(), &5u64.to_le_bytes()];
    entries.push(RawEntry {
        name: b"zip64.bin".to_vec(),
        data: b"wide!".to_vec(),
        local_extra: sizes.concat(),
        central_extra: sizes.concat(),
        zip64: true,
        ..Default::default()
    });
    // 被删的条目放在最前，使其余条目的偏移全部改变。
    entries.insert(0, RawEntry { name: b"gone".to_vec(), data: vec![7; 99], ..Default::default() });

    for prefix in [&b""[..], b"MZ self-extracting stub"] {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("raw.zip");
        write_raw_zip(&dest, prefix, &entries);
        let added = write_with_mtime(&tmp.path().join("new.txt"), WINTER);
        add_files(&ctx(), &dest, &[added], "", &edit_opts()).unwrap();
        remove_entries(&ctx(), &dest, &["gone".into()], &edit_opts()).unwrap();

        for e in &entries[1..] {
            assert_raw_kept(&dest, e);
        }
        assert!(fs::read(&dest).unwrap().starts_with(prefix));
        let info = list(&dest, &list_opts(None)).unwrap();
        assert_eq!(info.entries.len(), entries.len()); // 删一个、加一个
        assert_eq!(info.entries[0].path, "中文.txt");
        assert_eq!(info.comment.as_deref(), Some("archive"));
        test_archive(&ctx(), &dest, "t", None, LazyPasswords::none()).unwrap();
    }
}

/// 中央目录记录的大小与实际数据对不上时必须报错，且不动原文件。
#[test]
fn zip_edit_refuses_untrustworthy_sizes() {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("bad.zip");
    let entry = RawEntry {
        name: b"big".to_vec(),
        data: b"head".to_vec(),
        flags: 8,
        tail: vec![9; 1000], // 实际数据比记录的长（有的工具把超过 4 GiB 的大小截断）
        ..Default::default()
    };
    write_raw_zip(&dest, b"", &[entry]);
    let before = fs::read(&dest).unwrap();
    let added = write_with_mtime(&tmp.path().join("new.txt"), WINTER);
    let err = origami_core::edit::add_files(&ctx(), &dest, &[added], "", &edit_opts()).unwrap_err();
    assert!(err.to_string().contains("无法安全编辑"), "{err}");
    assert_eq!(fs::read(&dest).unwrap(), before);
    // 临时文件也应清理掉，目录里只剩归档与待添加的文件。
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 2);
}

// ---------------- 不丢数据、不越界 ----------------

/// 目录里的文件名（不含子目录内容），用来确认没有残留临时文件。
fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> =
        fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

/// 汇报到第一次进度就取消的上下文。
fn cancelling_ctx() -> Ctx {
    let token = CancelToken::new();
    let t = token.clone();
    Ctx::new(Arc::new(move |_: &Progress| t.cancel()), token)
}

const FORMATS: [&str; 6] = ["zip", "7z", "tar", "tar.gz", "tar.xz", "tar.zst"];

#[test]
fn failed_create_keeps_existing_archive() {
    for format in FORMATS {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("big.bin");
        fs::write(&src, vec![7u8; 3 << 20]).unwrap();
        let out = tmp.path().join("out");
        fs::create_dir(&out).unwrap();
        let dest = out.join("a.bin");
        fs::write(&dest, "old archive").unwrap();
        let sources = [src.to_string_lossy().to_string()];

        let err = create(&cancelling_ctx(), &dest, &sources, &create_opts(format, None)).unwrap_err();
        assert!(err.is_cancelled(), "{format}: {err}");
        assert_eq!(fs::read(&dest).unwrap(), b"old archive", "{format}");
        assert_eq!(names_in(&out), ["a.bin"], "{format}");

        create(&ctx(), &dest, &sources, &create_opts(format, None)).unwrap();
        assert_ne!(fs::read(&dest).unwrap(), b"old archive", "{format}");
        assert_eq!(names_in(&out), ["a.bin"], "{format}");
    }
}

#[test]
fn failed_split_keeps_existing_volumes() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("big.bin");
    fs::write(&src, vec![7u8; 300 * 1024]).unwrap();
    let out = tmp.path().join("out");
    fs::create_dir(&out).unwrap();
    for n in ["a.tar.001", "a.tar.002"] {
        fs::write(out.join(n), n).unwrap();
    }
    let mut opts = create_opts("tar", None);
    opts.volume_size = 64 * 1024;
    let sources = [src.to_string_lossy().to_string()];

    // 到切分阶段（进度里出现分卷名）才取消。
    let token = CancelToken::new();
    let t = token.clone();
    let sink = move |p: &Progress| {
        if p.file.contains(".tar.00") {
            t.cancel();
        }
    };
    let err = create(&Ctx::new(Arc::new(sink), token), &out.join("a.tar"), &sources, &opts).unwrap_err();
    assert!(err.is_cancelled(), "{err}");
    assert_eq!(names_in(&out), ["a.tar.001", "a.tar.002"]);
    assert_eq!(fs::read(out.join("a.tar.001")).unwrap(), b"a.tar.001");

    create(&ctx(), &out.join("a.tar"), &sources, &opts).unwrap();
    let names = names_in(&out);
    assert!(names.len() >= 5 && names.iter().all(|n| n.starts_with("a.tar.00")), "{names:?}");
    test_archive(&ctx(), &out.join("a.tar.001"), "t", None, LazyPasswords::none()).unwrap();
}

/// 每种格式都打一个 `f.txt`（内容 `new`），并放好同名的旧文件。
fn conflict_setup(dir: &Path, format: &str) -> (PathBuf, PathBuf) {
    let src = dir.join("f.txt");
    fs::write(&src, "new").unwrap();
    let archive = dir.join(format!("a.{format}"));
    create(&ctx(), &archive, &[src.to_string_lossy().to_string()], &create_opts(format, None)).unwrap();
    let out = dir.join("out");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("f.txt"), "precious").unwrap();
    (archive, out)
}

#[test]
fn extract_conflict_policies() {
    for format in FORMATS {
        for (action, expected) in [
            (ConflictAction::Skip, vec![("f.txt", "precious")]),
            (ConflictAction::Rename, vec![("f (1).txt", "new"), ("f.txt", "precious")]),
            (ConflictAction::Overwrite, vec![("f.txt", "new")]),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let (archive, out) = conflict_setup(tmp.path(), format);
            let mut opts = extract_opts(None, false);
            opts.on_conflict = OnConflict::Always(action);
            extract(&ctx(), &archive, &out, &opts).unwrap();
            let names: Vec<&str> = expected.iter().map(|e| e.0).collect();
            assert_eq!(names_in(&out), names, "{format} {action:?}");
            for (name, content) in expected {
                assert_eq!(fs::read_to_string(out.join(name)).unwrap(), content, "{format} {action:?}");
            }
        }
    }
}

#[test]
fn extract_conflict_asks() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("d");
    fs::create_dir(&root).unwrap();
    for i in 0..4 {
        fs::write(root.join(format!("{i}.txt")), "new").unwrap();
    }
    let archive = tmp.path().join("a.zip");
    create(&ctx(), &archive, &[root.to_string_lossy().to_string()], &create_opts("zip", None)).unwrap();
    let out = tmp.path().join("out");
    fs::create_dir_all(out.join("d")).unwrap();
    for i in 0..4 {
        fs::write(out.join(format!("d/{i}.txt")), "old!").unwrap();
    }

    // 第一个单独跳过，第二个起全部覆盖：只问两次。
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let mut opts = extract_opts(None, false);
    opts.on_conflict = OnConflict::Ask(Arc::new(move |c| {
        let mut log = log.lock().unwrap();
        log.push((c.path.clone(), c.existing_size, c.new_size));
        Some(match log.len() {
            1 => ConflictReply { action: ConflictAction::Skip, apply_to_all: false },
            _ => ConflictReply { action: ConflictAction::Overwrite, apply_to_all: true },
        })
    }));
    extract(&ctx(), &archive, &out, &opts).unwrap();
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 2);
    assert_eq!((asked[0].1, asked[0].2), (4, Some(3)));
    let kept = (0..4).filter(|i| fs::read_to_string(out.join(format!("d/{i}.txt"))).unwrap() == "old!").count();
    assert_eq!(kept, 1);
    assert_eq!(fs::read_to_string(&asked[0].0).unwrap(), "old!");

    // 不回答 = 取消，剩下的都不动。
    fs::write(out.join("d/0.txt"), "old!").unwrap();
    opts.on_conflict = OnConflict::Ask(Arc::new(|_| None));
    assert!(extract(&ctx(), &archive, &out, &opts).unwrap_err().is_cancelled());
    assert_eq!(fs::read_to_string(out.join("d/0.txt")).unwrap(), "old!");
}

#[test]
fn interrupted_extract_leaves_no_partial_file() {
    for format in FORMATS {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("big.bin");
        // 不可压缩的数据，压缩格式也要多次读取才能解完。
        let mut x = 1u32;
        let data: Vec<u8> = (0..4 << 20)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        fs::write(&src, data).unwrap();
        let archive = tmp.path().join(format!("a.{format}"));
        create(&ctx(), &archive, &[src.to_string_lossy().to_string()], &create_opts(format, None)).unwrap();
        for old in [None, Some("precious")] {
            let out = tmp.path().join(format!("out-{}", old.is_some()));
            fs::create_dir(&out).unwrap();
            if let Some(old) = old {
                fs::write(out.join("big.bin"), old).unwrap();
            }
            let err = extract(&cancelling_ctx(), &archive, &out, &extract_opts(None, false)).unwrap_err();
            assert!(err.is_cancelled(), "{format}: {err}");
            match old {
                None => assert!(names_in(&out).is_empty(), "{format}: {:?}", names_in(&out)),
                Some(old) => {
                    assert_eq!(names_in(&out), ["big.bin"], "{format}");
                    assert_eq!(fs::read_to_string(out.join("big.bin")).unwrap(), old, "{format}");
                }
            }
        }
    }
}

/// 归档里先放一个指向外面的链接，再经由它写文件。
fn link_escape_archives(dir: &Path, outside: &Path) -> Vec<PathBuf> {
    use std::io::Write;
    let target = outside.to_string_lossy().to_string();
    let zip_path = dir.join("evil.zip");
    let mut w = zip::ZipWriter::new(fs::File::create(&zip_path).unwrap());
    let o = zip::write::SimpleFileOptions::default();
    w.start_file("ok.txt", o).unwrap();
    w.write_all(b"ok").unwrap();
    w.add_symlink("esc", &target, o).unwrap();
    w.start_file("esc/pwned.txt", o).unwrap();
    w.write_all(b"pwned").unwrap();
    w.finish().unwrap();

    let tar_path = dir.join("evil.tar");
    let mut b = tar::Builder::new(fs::File::create(&tar_path).unwrap());
    let file = |b: &mut tar::Builder<fs::File>, name: &str, data: &[u8]| {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        b.append_data(&mut h, name, data).unwrap();
    };
    file(&mut b, "ok.txt", b"ok");
    let mut h = tar::Header::new_gnu();
    h.set_entry_type(tar::EntryType::Symlink);
    h.set_size(0);
    b.append_link(&mut h, "esc", &target).unwrap();
    file(&mut b, "esc/pwned.txt", b"pwned");
    b.into_inner().unwrap();
    vec![zip_path, tar_path]
}

#[test]
fn links_cannot_escape_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    for archive in link_escape_archives(tmp.path(), &outside) {
        let out = tmp.path().join(format!("out-{}", archive.extension().unwrap().to_string_lossy()));
        let err = extract(&ctx(), &archive, &out, &extract_opts(None, false)).unwrap_err();
        assert!(matches!(&err, origami_core::Error::UnsafeLinks(v) if v == &["esc"]), "{err}");
        assert!(names_in(&outside).is_empty(), "{}", archive.display());
        // 其余内容照常解出，链接位置是真实目录。
        assert_eq!(fs::read_to_string(out.join("ok.txt")).unwrap(), "ok");
        assert!(!out.join("esc").is_symlink());
    }
}

/// 目标目录里原有的目录链接也不能经由它写出去。
#[test]
fn existing_link_is_not_followed() {
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let out = tmp.path().join("out");
    fs::create_dir(&out).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, out.join("数据目录")).unwrap();
    // 联接点不需要特权，和符号链接一样会把写入带到别处。
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .args([out.join("数据目录"), outside.clone()])
        .output()
        .unwrap()
        .status
        .success());
    let sources = make_sources(tmp.path());
    for format in ["zip", "7z", "tar"] {
        let archive = tmp.path().join(format!("a.{format}"));
        create(&ctx(), &archive, &sources, &create_opts(format, None)).unwrap();
        let err = extract(&ctx(), &archive, &out, &extract_opts(None, false)).unwrap_err();
        assert!(err.to_string().contains("链接"), "{format}: {err}");
        assert!(names_in(&outside).is_empty(), "{format}");
    }
}

#[test]
fn unsafe_names_stay_inside() {
    use origami_core::sanitize_rel_path as clean;
    assert_eq!(clean("../../a/./b"), Some(Path::new("a").join("b")));
    assert_eq!(clean("/etc/passwd"), Some(Path::new("etc").join("passwd")));
    assert_eq!(clean(".."), None);
    assert_eq!(clean("./"), None);
    #[cfg(windows)]
    for (name, want) in [
        ("C:\\Windows\\x", "Windows\\x"),
        ("a/C:/Windows/x", "a\\C_\\Windows\\x"),
        ("a.txt:Zone.Identifier", "a.txt_Zone.Identifier"),
        ("what?.txt", "what_.txt"),
        ("dir. /nul.txt", "dir__\\_nul.txt"),
        ("COM1", "_COM1"),
        ("COMMON", "COMMON"),
        ("\\\\host\\share\\x", "host\\share\\x"),
    ] {
        assert_eq!(clean(name), Some(PathBuf::from(want)), "{name}");
    }
}

/// 固实 7z 里只取后面的文件：前面跳过的内容要读掉，位置才对。
#[test]
fn solid_7z_selective_extract_and_preview() {
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter, SourceReader};
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("solid.7z");
    let names = ["a.txt", "b.txt", "c.txt"];
    let mut w = ArchiveWriter::create(&archive).unwrap();
    w.push_archive_entries(
        names.iter().map(|n| ArchiveEntry::new_file(n)).collect(),
        names.iter().map(|n| SourceReader::new(std::io::Cursor::new(n.repeat(1000)))).collect(),
    )
    .unwrap();
    w.finish().unwrap();

    let out = tmp.path().join("out");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("b.txt"), "precious").unwrap();
    let mut opts = extract_opts(None, false);
    opts.entries = vec!["b.txt".into(), "c.txt".into()];
    opts.on_conflict = OnConflict::Always(ConflictAction::Skip);
    extract(&ctx(), &archive, &out, &opts).unwrap();
    assert_eq!(names_in(&out), ["b.txt", "c.txt"]);
    assert_eq!(fs::read_to_string(out.join("b.txt")).unwrap(), "precious");
    assert_eq!(fs::read_to_string(out.join("c.txt")).unwrap(), "c.txt".repeat(1000));

    let p = origami_core::preview::preview_entry(&archive, "c.txt", None, LazyPasswords::none(), "auto").unwrap();
    assert_eq!(p.text.unwrap(), "c.txt".repeat(1000));
}

/// 硬链接：内容一致；目标被改名时也跟着走。
#[test]
fn tar_hard_links() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("h.tar");
    let mut b = tar::Builder::new(fs::File::create(&archive).unwrap());
    let mut h = tar::Header::new_gnu();
    h.set_size(4);
    h.set_mode(0o644);
    b.append_data(&mut h, "./a.txt", &b"data"[..]).unwrap();
    let mut h = tar::Header::new_gnu();
    h.set_entry_type(tar::EntryType::Link);
    h.set_size(0);
    b.append_link(&mut h, "sub/b.txt", "a.txt").unwrap();
    b.into_inner().unwrap();
    let out = tmp.path().join("out");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("a.txt"), "precious").unwrap();
    let mut opts = extract_opts(None, false);
    opts.on_conflict = OnConflict::Always(ConflictAction::Rename);
    extract(&ctx(), &archive, &out, &opts).unwrap();
    assert_eq!(fs::read_to_string(out.join("a.txt")).unwrap(), "precious");
    assert_eq!(fs::read_to_string(out.join("a (1).txt")).unwrap(), "data");
    assert_eq!(fs::read_to_string(out.join("sub/b.txt")).unwrap(), "data");
}

/// 编辑 7z / TAR 时，凡是不能原样保留的条目都要报错，原归档不动、旁边不留临时文件。
#[test]
fn rebuild_edit_refuses_lossy_names() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("d");
    fs::create_dir(&dir).unwrap();
    let archive = dir.join("a.tar");
    let mut b = tar::Builder::new(fs::File::create(&archive).unwrap());
    let mut h = tar::Header::new_gnu();
    h.set_size(4);
    h.as_gnu_mut().unwrap().name[..8].copy_from_slice(b"../x.txt");
    h.set_cksum();
    b.append(&h, &b"data"[..]).unwrap();
    b.into_inner().unwrap();
    let before = fs::read(&archive).unwrap();
    let added = write_with_mtime(&tmp.path().join("new.txt"), WINTER);
    let err = origami_core::edit::add_files(&ctx(), &archive, &[added], "", &edit_opts()).unwrap_err();
    assert!(err.to_string().contains("../x.txt"), "{err}");
    assert_eq!(fs::read(&archive).unwrap(), before);
    assert_eq!(names_in(&dir), ["a.tar"]);
}

/// “来自网络”标记传给解出的文件；编辑归档后标记仍在。
#[cfg(windows)]
#[test]
fn zone_identifier_is_propagated() {
    let zone = |p: &Path| fs::read_to_string(format!("{}:Zone.Identifier", p.display())).ok();
    let mark = "[ZoneTransfer]\r\nZoneId=3\r\n";
    for format in FORMATS {
        let tmp = tempfile::tempdir().unwrap();
        let src = write_with_mtime(&tmp.path().join("f.txt"), WINTER);
        let archive = tmp.path().join(format!("a.{format}"));
        create(&ctx(), &archive, &[src], &create_opts(format, None)).unwrap();
        extract(&ctx(), &archive, &tmp.path().join("local"), &extract_opts(None, false)).unwrap();
        assert_eq!(zone(&tmp.path().join("local/f.txt")), None, "{format}");

        fs::write(format!("{}:Zone.Identifier", archive.display()), mark).unwrap();
        let added = write_with_mtime(&tmp.path().join("new.txt"), WINTER);
        origami_core::edit::add_files(&ctx(), &archive, &[added], "", &edit_opts()).unwrap();
        assert_eq!(zone(&archive).as_deref(), Some(mark), "{format}");
        let out = tmp.path().join("out");
        extract(&ctx(), &archive, &out, &extract_opts(None, false)).unwrap();
        assert_eq!(zone(&out.join("f.txt")).as_deref(), Some(mark), "{format}");
        assert_eq!(file_mtime(&out.join("f.txt")), WINTER, "{format}");
    }
}

fn lazy(passwords: &[&str]) -> LazyPasswords {
    let passwords: Vec<String> = passwords.iter().map(|p| p.to_string()).collect();
    LazyPasswords::new(move || passwords.clone())
}

/// 加密归档的内容只能用 `right` 解开：不给密码、给错密码都要求输入密码，且不留下文件；
/// 已存密码里排在前面的错误密码不影响后面的正确密码。
fn assert_needs_password(archive: &Path, entry: &str, wrong: &str, right: &str, content: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");
    let preview = |password: Option<&str>, saved: LazyPasswords| {
        origami_core::preview::preview_entry(archive, entry, password.map(String::from), saved, "auto")
    };
    for password in [None, Some(wrong)] {
        let err = extract(&ctx(), archive, &out, &extract_opts(password, false)).unwrap_err();
        assert!(err.is_password_required(), "extract {password:?}: {err:#}");
        assert!(!out.exists() || names_in(&out).is_empty(), "extract {password:?}");
        let err = test_archive(&ctx(), archive, "t", password.map(String::from), LazyPasswords::none()).unwrap_err();
        assert!(err.is_password_required(), "test {password:?}: {err:#}");
        let err = preview(password, LazyPasswords::none()).err().unwrap();
        assert!(err.is_password_required(), "preview {password:?}: {err:#}");
    }
    let saved = lazy(&[wrong, right]);
    let mut opts = extract_opts(None, false);
    opts.fallback_passwords = saved.clone();
    extract(&ctx(), archive, &out, &opts).unwrap();
    assert_eq!(fs::read_to_string(out.join(entry)).unwrap(), content);
    test_archive(&ctx(), archive, "t", None, saved.clone()).unwrap();
    assert_eq!(preview(None, saved).unwrap().text.unwrap(), content);
}

/// 写一个只加密内容、不加密文件名的 7z（7-Zip 的默认方式）。
fn write_7z_plain_header(dest: &Path, method: sevenz_rust2::EncoderMethod, solid: bool, names: &[&str]) {
    use sevenz_rust2::encoder_options::AesEncoderOptions;
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter, Password, SourceReader};
    let mut w = ArchiveWriter::create(dest).unwrap();
    w.set_content_methods(vec![AesEncoderOptions::new(Password::from("right")).into(), method.into()]);
    w.set_encrypt_header(false);
    let reader = |n: &str| std::io::Cursor::new(n.repeat(1000));
    if solid {
        w.push_archive_entries(
            names.iter().map(|n| ArchiveEntry::new_file(n)).collect(),
            names.iter().map(|n| SourceReader::new(reader(n))).collect(),
        )
        .unwrap();
    } else {
        for n in names {
            w.push_archive_entry(ArchiveEntry::new_file(n), Some(reader(n))).unwrap();
        }
    }
    w.finish().unwrap();
}

#[test]
fn sevenz_with_plain_header_asks_for_password() {
    use sevenz_rust2::EncoderMethod;
    for (method, solid) in [(EncoderMethod::LZMA2, false), (EncoderMethod::LZMA2, true), (EncoderMethod::COPY, false)] {
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("a.7z");
        write_7z_plain_header(&archive, method, solid, &["a.txt", "b.txt", "c.txt"]);
        // 文件名没加密，不给密码也能列出。
        let info = list(&archive, &list_opts(None)).unwrap();
        assert!(info.has_encrypted && info.entries.iter().all(|e| e.encrypted));
        assert_needs_password(&archive, "b.txt", "wrong", "right", &"b.txt".repeat(1000));
    }
}

/// 损坏的 7z 不是密码问题，不该让用户输入密码。
#[test]
fn damaged_7z_is_not_a_password_error() {
    let tmp = tempfile::tempdir().unwrap();
    let sources = make_sources(tmp.path());
    let archive = tmp.path().join("a.7z");
    create(&ctx(), &archive, &sources, &create_opts("7z", None)).unwrap();
    let mut bytes = fs::read(&archive).unwrap();
    let half = bytes.len() / 2;
    bytes.truncate(half);
    fs::write(&archive, bytes).unwrap();
    let err = extract(&ctx(), &archive, &tmp.path().join("out"), &extract_opts(None, false)).unwrap_err();
    assert!(!err.is_password_required(), "{err:#}");
}

/// ZipCrypto 的密码校验只有 1 字节：碰巧通过校验的错误密码也要识别出来。
#[test]
fn zipcrypto_false_positive_is_rejected() {
    use std::io::Write;
    use zip::unstable::write::FileOptionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("enc.zip");
    let content = "zipcrypto ".repeat(500);
    let mut w = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    let opts = zip::write::SimpleFileOptions::default().with_deprecated_encryption(b"right").unwrap();
    w.start_file("a.txt", opts).unwrap();
    w.write_all(content.as_bytes()).unwrap();
    w.finish().unwrap();

    let mut zip = zip::ZipArchive::new(fs::File::open(&archive).unwrap()).unwrap();
    let lucky = (0..).map(|i| format!("wrong{i}")).find(|p| zip.by_index_decrypt(0, p.as_bytes()).is_ok()).unwrap();
    assert_needs_password(&archive, "a.txt", &lucky, "right", &content);
}

/// RAR4 没有密码校验值，密码不对时 unrar 报的是数据损坏。
#[test]
fn rar4_wrong_password_is_recognised() {
    // 手工生成：secret.txt，仅存储，RAR 2.9 加密，密码 right。
    const HEX: &str = "526172211a0700cf907300000d00000000000000c21b740484320020000000110000000\
3cd170ca10060215a1d300a00a48100007365637265742e7478746f726967616d69217cae2311e7b15afd4b70099663bf082\
013fd9c97f30afb30ab7c950b917e282dc43d7b00400700";
    let bytes: Vec<u8> = (0..HEX.len()).step_by(2).map(|i| u8::from_str_radix(&HEX[i..i + 2], 16).unwrap()).collect();
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("a.rar");
    fs::write(&archive, &bytes).unwrap();
    assert_needs_password(&archive, "secret.txt", "wrong", "right", "rar4 secret text\n");
}

/// 单个大文件的 RAR 解到一半也能取消，且逐块汇报。
#[test]
fn rar_reports_blocks_and_cancels_within_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("big.rar");
    let size = 6 * 1024 * 1024;
    write_rar4(&archive, "big.bin", (2024, 1, 2, 3, 4, 6), &vec![7u8; size]);

    let open = || unrar::Archive::new(&archive).open_for_processing().unwrap().read_header().unwrap().unwrap();
    let (mut blocks, mut total) = (0, 0);
    open()
        .test_with(&mut |n| {
            blocks += 1;
            total += n;
            true
        })
        .unwrap();
    assert!(blocks > 1);
    assert_eq!(total, size);
    let mut blocks = 0;
    let stopped = open().test_with(&mut |_| {
        blocks += 1;
        false
    });
    assert!(stopped.is_err());
    assert_eq!(blocks, 1);

    let out = tmp.path().join("out");
    let err = extract(&cancelling_ctx(), &archive, &out, &extract_opts(None, false)).unwrap_err();
    assert!(err.is_cancelled(), "{err:#}");
    assert_eq!(names_in(&out), [""; 0]);
    let err = test_archive(&cancelling_ctx(), &archive, "t", None, LazyPasswords::none()).unwrap_err();
    assert!(err.is_cancelled(), "{err:#}");
    extract(&ctx(), &archive, &out, &extract_opts(None, false)).unwrap();
    assert_eq!(fs::metadata(out.join("big.bin")).unwrap().len(), size as u64);
}

/// `tar -C dist -cf site.tar .` 打的包：条目都以 `./` 开头，顶层有多项时仍要套一层文件夹。
#[test]
fn smart_extract_ignores_dot_segments() {
    let build = |dest: &Path, names: &[&str]| {
        let mut b = tar::Builder::new(fs::File::create(dest).unwrap());
        for name in names {
            let mut h = tar::Header::new_gnu();
            let dir = name.ends_with('/');
            h.set_entry_type(if dir { tar::EntryType::Directory } else { tar::EntryType::Regular });
            h.set_size(if dir { 0 } else { 4 });
            h.set_mode(if dir { 0o755 } else { 0o644 });
            h.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name.as_bytes());
            h.set_cksum();
            b.append(&h, if dir { &b""[..] } else { &b"data"[..] }).unwrap();
        }
        b.into_inner().unwrap();
    };
    let tmp = tempfile::tempdir().unwrap();
    let many = tmp.path().join("site.tar");
    build(&many, &["./", "./index.html", "./css/", "./css/a.css"]);
    let out = tmp.path().join("many");
    extract(&ctx(), &many, &out, &extract_opts(None, true)).unwrap();
    assert_eq!(names_in(&out), ["site"]);
    assert_eq!(names_in(&out.join("site")), ["css", "index.html"]);

    let one = tmp.path().join("one.tar");
    build(&one, &["./", "./css/", "./css/a.css"]);
    let out = tmp.path().join("one");
    extract(&ctx(), &one, &out, &extract_opts(None, true)).unwrap();
    assert_eq!(names_in(&out), ["css"]);
}

/// 7z 保留符号链接与权限；经编辑重新打包后仍在。
#[cfg(unix)]
#[test]
fn sevenz_keeps_links_and_modes() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("app");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("run"), "#!/bin/sh\n").unwrap();
    fs::set_permissions(root.join("run"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(root.join("data"), "data").unwrap();
    fs::set_permissions(root.join("data"), fs::Permissions::from_mode(0o640)).unwrap();
    symlink("run", root.join("link")).unwrap();
    fs::create_dir(root.join("private")).unwrap();
    fs::set_permissions(root.join("private"), fs::Permissions::from_mode(0o700)).unwrap();

    let archive = tmp.path().join("app.7z");
    create(&ctx(), &archive, &[root.to_string_lossy().into_owned()], &create_opts("7z", None)).unwrap();
    let check = |out: &Path| {
        extract(&ctx(), &archive, out, &extract_opts(None, false)).unwrap();
        let mode = |n: &str| fs::symlink_metadata(out.join("app").join(n)).unwrap().permissions().mode() & 0o777;
        assert_eq!([mode("run"), mode("data"), mode("private")], [0o755, 0o640, 0o700]);
        assert_eq!(fs::read_link(out.join("app/link")).unwrap(), Path::new("run"));
    };
    check(&tmp.path().join("out1"));
    let added = write_with_mtime(&tmp.path().join("new.txt"), WINTER);
    origami_core::edit::add_files(&ctx(), &archive, &[added], "", &edit_opts()).unwrap();
    check(&tmp.path().join("out2"));
}
