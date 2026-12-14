// RustyTube for Meta Quest (Android): getting ready before the window opens.
//
// The app (see quest/build-apk.sh) carries:
// - lib/<abi>/: RustyTube itself, the video player (libmpv and FFmpeg, from mpv-android),
//   Python (python.org's Android build), libpyrun.so (a tiny "python" program) and libqjs.so
//   (QuickJS, which yt-dlp uses for YouTube's JavaScript checks). Android unpacks these
//   into the one folder where an app may run programs.
// - assets/runtime.zip: Python's standard library, yt-dlp and certifi. Unpacked into the
//   app's own folder the first time a version starts.

use winit::platform::android::activity::AndroidApp;
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// Set everything up. Call before anything else.
pub fn setup(app: &AndroidApp) {
    let files = app.internal_data_path().unwrap_or_else(|| PathBuf::from("/data/local/tmp/rustytube"));
    let cache = files.parent().map(|p| p.join("cache")).unwrap_or_else(|| files.join("cache"));
    for d in [&files, &cache, &cache.join("tmp"), &cache.join("run")] {
        let _ = std::fs::create_dir_all(d);
    }
    log_to(&files.join("log.txt"));
    let libs = lib_dir().unwrap_or_default();
    let runtime = files.join("runtime");
    eprintln!("RustyTube {} for Meta Quest starting; programs in {}", env!("CARGO_PKG_VERSION"), libs.display());
    // Safe: nothing else is running yet.
    unsafe {
        std::env::set_var("HOME", &files);
        std::env::set_var("XDG_DATA_HOME", files.join("data"));
        std::env::set_var("XDG_CONFIG_HOME", files.join("config"));
        std::env::set_var("XDG_CACHE_HOME", &cache);
        std::env::set_var("XDG_RUNTIME_DIR", cache.join("run"));
        std::env::set_var("TMPDIR", cache.join("tmp"));
        std::env::set_var("RUSTYTUBE_ANDROID_LIBS", &libs);
        std::env::set_var("RUSTYTUBE_ANDROID_RUNTIME", &runtime);
        // The app's folder on the Quest's storage (you can put files there with SideQuest).
        if let Some(ext) = app.external_data_path() {
            let _ = std::fs::create_dir_all(&ext);
            std::env::set_var("RUSTYTUBE_ANDROID_EXTERNAL", ext);
        }
        std::env::set_var("PYTHONHOME", runtime.join("python"));
        std::env::set_var("PYTHONDONTWRITEBYTECODE", "1");
        std::env::set_var("PYTHONIOENCODING", "utf-8");
        std::env::set_var("LD_LIBRARY_PATH", &libs);
        // Programs yt-dlp looks for by name (ffmpeg, ffprobe, yt-dlp): links in files/bin to the
        // app's lib*.so programs, with files/bin first on the PATH.
        let bin = files.join("bin");
        let _ = std::fs::create_dir_all(&bin);
        for (name, lib) in [("ffmpeg", "libffmpeg.so"), ("ffprobe", "libffprobe.so"), ("yt-dlp", "libytdlp.so")] {
            let link = bin.join(name);
            if std::fs::read_link(&link).ok().as_deref() != Some(libs.join(lib).as_path()) {
                let _ = std::fs::remove_file(&link); // the app's folder changes with each update
                let _ = std::os::unix::fs::symlink(libs.join(lib), &link);
            }
        }
        let path = std::env::var("PATH").unwrap_or_else(|_| "/system/bin".into());
        std::env::set_var("PATH", format!("{}:{path}", bin.display()));
        std::env::set_var("SSL_CERT_FILE", runtime.join("python/lib/python3.14/site-packages/certifi/cacert.pem"));
    }
    // Testing: KEY=VALUE lines in files/env.txt (put there with adb) turn on RustyTube's hidden test options.
    if let Ok(t) = std::fs::read_to_string(files.join("env.txt")) {
        for (k, v) in t.lines().filter_map(|l| l.trim().split_once('=')) {
            eprintln!("test option {k}={v}");
            unsafe { std::env::set_var(k.trim(), v.trim()) };
        }
    }
    unpack_runtime(app, &runtime);
    hardware_decoding(app);
}

/// The folder Android unpacked our programs into (found from where this library was loaded).
fn lib_dir() -> Option<PathBuf> {
    let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
    let line = maps.lines().find(|l| l.ends_with("/librustytube.so"))?;
    let path = &line[line.find('/')?..];
    Path::new(path).parent().map(PathBuf::from)
}

/// Everything printed with eprintln! goes to log.txt (adb can fetch it; useful for bug reports).
fn log_to(path: &Path) {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > 2_000_000) {
        let _ = std::fs::rename(path, path.with_extension("old.txt"));
    }
    use std::os::fd::IntoRawFd as _;
    if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let fd = f.into_raw_fd();
        unsafe {
            libc::dup2(fd, 1);
            libc::dup2(fd, 2);
        }
    }
}

/// Unpack runtime.zip, unless this version already did.
fn unpack_runtime(app: &AndroidApp, dir: &Path) {
    let stamp = dir.join(".unpacked");
    // (build-apk.sh sets RUSTYTUBE_BUILD_ID, so a new test build unpacks again too.)
    let want = format!("{} {}", env!("CARGO_PKG_VERSION"), option_env!("RUSTYTUBE_BUILD_ID").unwrap_or("dev"));
    if std::fs::read_to_string(&stamp).is_ok_and(|s| s == want) && !want.ends_with(" dev") {
        return;
    }
    let t0 = std::time::Instant::now();
    let Some(mut asset) = app.asset_manager().open(c"runtime.zip") else {
        eprintln!("runtime.zip is missing from the app");
        return;
    };
    let mut bytes = Vec::new();
    if asset.read_to_end(&mut bytes).is_err() {
        eprintln!("could not read runtime.zip");
        return;
    }
    let _ = std::fs::remove_dir_all(dir);
    match zip::ZipArchive::new(std::io::Cursor::new(bytes)).and_then(|mut z| z.extract(dir)) {
        Ok(()) => {
            let _ = std::fs::write(&stamp, want);
            eprintln!("unpacked Python and yt-dlp in {:.1} s", t0.elapsed().as_secs_f64());
        }
        Err(e) => eprintln!("could not unpack runtime.zip: {e}"),
    }
}

/// Let FFmpeg use the Quest's video chip (MediaCodec): it needs to know Android's Java VM.
fn hardware_decoding(app: &AndroidApp) {
    unsafe {
        let Ok(lib) = libloading::Library::new("libavcodec.so") else { return };
        type SetVm = unsafe extern "C" fn(*mut std::ffi::c_void, *mut std::ffi::c_void) -> i32;
        if let Ok(f) = lib.get::<SetVm>(b"av_jni_set_java_vm\0") {
            let r = f(app.vm_as_ptr(), std::ptr::null_mut());
            eprintln!("hardware video decoding: {}", if r == 0 { "ready" } else { "not available" });
        }
        std::mem::forget(lib); // keep it loaded
    }
}

/// yt-dlp and Python, from inside the app.
pub fn tool(name: &str) -> std::process::Command {
    let libs = PathBuf::from(std::env::var_os("RUSTYTUBE_ANDROID_LIBS").unwrap_or_default());
    let python = libs.join("libpyrun.so");
    match name {
        "python3" => std::process::Command::new(python),
        "yt-dlp" => std::process::Command::new(libs.join("libytdlp.so")), // see quest/pyrun.c
        _ => std::process::Command::new(name), // not on the Quest: fails, and the caller says so
    }
}
