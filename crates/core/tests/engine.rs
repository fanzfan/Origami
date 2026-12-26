use origami_core::create::{create, CreateOptions};
use origami_core::extract::{extract, test_archive, ExtractOptions};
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

/// 手工拼一个最小的 RAR4（单文件、仅存储），以便指定任意 DOS 时间。
#[cfg(unix)]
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
    add_files(&ctx(), &dest, &[added], "", &edit_opts()).unwrap();
    remove_entries(&ctx(), &dest, &["b.txt".into()], &edit_opts()).unwrap();

    let info = list(&dest, &list_opts(None)).unwrap();
    let flags: Vec<_> = info.entries.iter().map(|e| (e.path.as_str(), e.encrypted)).collect();
    assert_eq!(flags, [("a.txt", true), ("new.txt", false)]);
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
