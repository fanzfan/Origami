use origami_lib::archive::create::{create, CreateOptions};
use origami_lib::archive::extract::{extract, test_archive, Ctx, ExtractOptions};
use origami_lib::archive::list::{list, ListOptions};
use origami_lib::passwords::LazyPasswords;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn ctx() -> Ctx {
    Ctx::silent(Arc::new(AtomicBool::new(false)))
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
    let ctx = Ctx::silent(Arc::new(AtomicBool::new(true)));

    let error = create(&ctx, &dest, &sources, &opts).unwrap_err();
    assert!(format!("{error:#}").contains("CANCELLED"), "got {error:#}");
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
    assert!(format!("{err}").contains("PASSWORD_REQUIRED"), "got: {err}");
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
    let pv = origami_lib::archive::preview::preview_entry(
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
    use origami_lib::archive::edit::{add_files, remove_entries, EditOptions};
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

// 引擎只通过 ProgressSink 上报进度：任务最后一条必须是本任务的 done 事件，
// 前端靠它收起进度条。这里用闭包收集事件，不需要任何 Tauri 运行时。
#[test]
fn progress_sink_receives_done_event_for_job() {
    use origami_lib::archive::extract::Progress;
    use std::sync::Mutex;

    let events: Arc<Mutex<Vec<Progress>>> = Arc::default();
    let sink = {
        let events = events.clone();
        move |p: &Progress| events.lock().unwrap().push(p.clone())
    };
    let ctx = Ctx::new(Arc::new(sink), Arc::new(AtomicBool::new(false)));

    let tmp = tempfile::tempdir().unwrap();
    let sources = make_sources(tmp.path());
    let dest = tmp.path().join("progress.zip");
    create(&ctx, &dest, &sources, &create_opts("zip", None)).unwrap();
    let out = tmp.path().join("extracted");
    fs::create_dir_all(&out).unwrap();
    extract(&ctx, &dest, &out, &extract_opts(None, true)).unwrap();

    let events = events.lock().unwrap();
    assert!(events.iter().all(|p| p.job_id == "t"), "job id leaked: {events:?}");
    let done: Vec<_> = events.iter().filter(|p| p.done).collect();
    assert!(done.len() >= 2, "create and extract should each finish with done, got {events:?}");
    assert!(events.last().unwrap().done, "last event must be done");
}
