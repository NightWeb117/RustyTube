// The parts of RustyTube that work differently on Linux and Windows: where files go,
// how other programs are started, opened and stopped, notifications, and talking to
// other programs (Discord, a second RustyTube). Everything else is the same on both.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

/// Windows: start helper programs without a black console window popping up.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Windows: put the bundled tools (yt-dlp.exe, ffmpeg.exe, deno.exe) on this program's PATH,
/// so the video player and yt-dlp find them. Call once at start-up.
pub fn setup() {
    #[cfg(windows)]
    if let Some(dir) = exe_dir() {
        let mut parts = vec![dir.join("tools")];
        parts.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
        if let Ok(p) = std::env::join_paths(parts) {
            // Safe here: called first thing in main, before any other threads start.
            unsafe { std::env::set_var("PATH", p) };
        }
    }
}

/// Your home folder.
pub fn home() -> PathBuf {
    if cfg!(windows) {
        env_dir("USERPROFILE").unwrap_or_default()
    } else {
        env_dir("HOME").unwrap_or_default()
    }
}

/// Where RustyTube keeps its settings and history (the "rustytube" folder goes inside).
/// Linux: ~/.local/share. Windows: %APPDATA% (C:\Users\you\AppData\Roaming).
pub fn data_base() -> PathBuf {
    if cfg!(windows) {
        env_dir("APPDATA").unwrap_or_else(|| home().join("AppData").join("Roaming"))
    } else {
        env_dir("XDG_DATA_HOME").unwrap_or_else(|| home().join(".local/share"))
    }
}

/// Where thumbnails are cached. Linux: ~/.cache. Windows: %LOCALAPPDATA%.
pub fn cache_base() -> PathBuf {
    if cfg!(windows) {
        env_dir("LOCALAPPDATA").unwrap_or_else(|| home().join("AppData").join("Local"))
    } else {
        env_dir("XDG_CACHE_HOME").unwrap_or_else(|| home().join(".cache"))
    }
}

/// A private folder for short-lived files (deleted when you log out on Linux).
pub fn runtime_dir() -> PathBuf {
    if cfg!(windows) {
        std::env::temp_dir()
    } else {
        env_dir("XDG_RUNTIME_DIR").unwrap_or_else(std::env::temp_dir)
    }
}

/// One of your standard folders: kind is "VIDEOS", "PICTURES", "DOWNLOAD" or "MUSIC".
pub fn user_dir(kind: &str, fallback: &str) -> PathBuf {
    // Meta Quest: the app's folder on the Quest's storage, where SideQuest can copy files off.
    #[cfg(target_os = "android")]
    if let Some(ext) = std::env::var_os("RUSTYTUBE_ANDROID_EXTERNAL") {
        return PathBuf::from(ext).join(fallback);
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        if let Ok(o) = Command::new("xdg-user-dir").arg(kind).stdin(Stdio::null()).stderr(Stdio::null()).output() {
            let p = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if !p.is_empty() {
                return PathBuf::from(p);
            }
        }
    }
    let _ = kind;
    home().join(fallback)
}

/// The folder rustytube(.exe) is in.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from))
}

/// A helper program: yt-dlp, ffmpeg, deno, python3, firefox...
/// On Windows the ones RustyTube brings along live next to rustytube.exe (python\, tools\).
pub fn tool(name: &str) -> Command {
    #[cfg(windows)]
    {
        let dir = exe_dir().unwrap_or_default();
        let mut cmd = match name {
            // Python and yt-dlp come as a small private Python with yt-dlp inside it.
            // A small private Python (yt-dlp itself is tools\yt-dlp.exe, which runs it).
            "python3" => Command::new(dir.join("python").join("python.exe")),
            "firefox" => Command::new(firefox_path().unwrap_or_else(|| PathBuf::from("firefox.exe"))),
            _ => {
                let bundled = dir.join("tools").join(format!("{name}.exe"));
                Command::new(if bundled.exists() { bundled } else { PathBuf::from(format!("{name}.exe")) })
            }
        };
        // (yt-dlp finds deno and ffmpeg through PATH, which setup() extended.)
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(target_os = "android")]
    {
        super::android::tool(name)
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        Command::new(name)
    }
}

#[cfg(windows)]
fn firefox_path() -> Option<PathBuf> {
    let mut places = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Some(d) = env_dir(var) {
            places.push(d.join("Mozilla Firefox").join("firefox.exe"));
        }
    }
    places.into_iter().find(|p| p.exists())
}

/// Open a web link, file or folder with your usual app.
pub fn open(target: impl AsRef<std::ffi::OsStr>) {
    #[cfg(windows)]
    {
        // "start" handles links, files and folders; the empty "" is the window title it expects first.
        let _ = Command::new("cmd").args(["/C", "start", ""]).arg(target.as_ref()).creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("xdg-open").arg(target.as_ref()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
}

/// Like `open`, but returns the started opener (so its exit can be watched).
pub fn open_child(target: impl AsRef<std::ffi::OsStr>) -> std::io::Result<Child> {
    #[cfg(windows)]
    {
        Command::new("cmd").args(["/C", "start", "/WAIT", ""]).arg(target.as_ref()).creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
    }
    #[cfg(not(windows))]
    {
        Command::new("xdg-open").arg(target.as_ref()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
    }
}

/// Ask a program (by process id) to stop.
pub fn stop_pid(pid: u32) {
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill").arg("-TERM").arg(pid.to_string()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

/// Start a program that keeps running on its own (not stopped when RustyTube closes).
pub fn spawn_detached(mut cmd: Command) -> std::io::Result<Child> {
    #[cfg(windows)]
    {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
}

/// Run a program and collect what it prints, but stop it after `secs` seconds.
pub fn output_timeout(mut cmd: Command, secs: u64) -> std::io::Result<Output> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let mut out = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(o) = out.as_mut() {
            let _ = o.read_to_end(&mut buf);
        }
        buf
    });
    let end = Instant::now() + Duration::from_secs(secs);
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Instant::now() > end {
            let _ = child.kill();
            break child.wait()?;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let stdout = reader.join().unwrap_or_default();
    Ok(Output { status, stdout, stderr: Vec::new() })
}

/// Is the program with this process id still running, and was it started with `arg`?
pub fn pid_running_with(pid: &str, arg: &str) -> bool {
    #[cfg(windows)]
    {
        let _ = arg;
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains("rustytube"))
    }
    #[cfg(not(windows))]
    {
        std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| String::from_utf8_lossy(&c).contains(arg))
    }
}

/// Only you may read this file (it holds a login).
pub fn make_private(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    // Windows: files in your AppData are already private to your account.
    let _ = path;
}

/// A desktop notification. With `action` (like "Watch"), waits up to 15 minutes for a click
/// and returns true if it was clicked. (Windows notifications can't report clicks this way.)
pub fn notify(title: &str, body: &str, action: Option<&str>) -> bool {
    #[cfg(windows)]
    {
        let _ = action;
        // A Windows toast through PowerShell (no extra programs needed).
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\'', "''");
        let script = format!(
            "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null;\
             $x = [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime]::New();\
             $x.LoadXml('<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>');\
             [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('RustyTube').Show([Windows.UI.Notifications.ToastNotification]::New($x))",
            esc(title),
            esc(body)
        );
        let _ = Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script]).creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        false
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("timeout");
        cmd.args(["900", "notify-send", "-a", "RustyTube", "-i", "rustytube"]);
        if let Some(a) = action {
            cmd.arg(format!("--action=go={a}"));
        }
        cmd.args([title, body]);
        match action {
            Some(_) => cmd.stdin(Stdio::null()).stderr(Stdio::null()).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "go"),
            None => {
                let _ = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
                false
            }
        }
    }
}

/// A short "ding" (for chat mentions).
pub fn ping_sound() {
    #[cfg(windows)]
    {
        let _ = Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", "[System.Media.SystemSounds]::Asterisk.Play()"]).creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    #[cfg(not(windows))]
    {
        let f = "/usr/share/sounds/freedesktop/stereo/message-new-instant.oga";
        if Command::new("pw-play").arg(f).stdout(Stdio::null()).stderr(Stdio::null()).status().map_or(true, |s| !s.success()) {
            let _ = Command::new("paplay").arg(f).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
    }
}

/// Your time zone's distance from UTC in seconds.
pub fn tz_offset_secs() -> i64 {
    #[cfg(windows)]
    {
        Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", "[int][TimeZoneInfo]::Local.GetUtcOffset((Get-Date)).TotalSeconds"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
            .unwrap_or(0)
    }
    #[cfg(not(windows))]
    {
        let s = Command::new("date").arg("+%z").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default(); // like "+0100"
        if s.len() != 5 {
            return 0;
        }
        let sign = if s.starts_with('-') { -1 } else { 1 };
        let h: i64 = s[1..3].parse().unwrap_or(0);
        let m: i64 = s[3..5].parse().unwrap_or(0);
        sign * (h * 3600 + m * 60)
    }
}

/// End the program right away, skipping the libraries' clean-up code (which can get stuck).
pub fn end_now(code: i32) -> ! {
    unsafe extern "C" {
        fn _exit(code: i32) -> !;
    }
    unsafe { _exit(code) }
}

// ---------- Talking to other programs ----------

/// Something we can read from and write to (a socket or a pipe).
pub trait Duplex: Read + Write + Send {}
impl<T: Read + Write + Send> Duplex for T {}

/// Connect to the Discord app running on this computer.
pub fn discord_connect() -> Option<Box<dyn Duplex>> {
    #[cfg(windows)]
    {
        (0..10).find_map(|i| {
            std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{i}")).ok().map(|f| Box::new(f) as Box<dyn Duplex>)
        })
    }
    #[cfg(unix)]
    {
        // Hidden test option: RUSTYTUBE_DISCORD_DIR = a folder with a stand-in Discord socket.
        let run = env_dir("RUSTYTUBE_DISCORD_DIR").unwrap_or_else(runtime_dir);
        // Discord installed normally, as a Flatpak or as a Snap puts its socket in different places.
        let dirs = [run.clone(), run.join("app/com.discordapp.Discord"), run.join("app/com.discordapp.DiscordCanary"), run.join("snap.discord"), run.join("snap.discord-canary"), PathBuf::from("/tmp")];
        dirs.iter()
            .flat_map(|d| (0..10).map(move |i| d.join(format!("discord-ipc-{i}"))))
            .find_map(|p| std::os::unix::net::UnixStream::connect(p).ok())
            .map(|s| {
                let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                Box::new(s) as Box<dyn Duplex>
            })
    }
}

// ---------- Only one RustyTube at a time ----------
// Linux: a socket file in the runtime folder. Windows: a local network port (only reachable
// from this computer) written to a file in the temp folder.

fn instance_name() -> &'static str {
    // Hidden test option: RUSTYTUBE_INSTANCE_TEST uses a separate one.
    if std::env::var_os("RUSTYTUBE_INSTANCE_TEST").is_some() {
        "rustytube-test"
    } else {
        "rustytube"
    }
}

/// Send a line to the RustyTube that's already running. False if none is running.
pub fn instance_send(line: &str) -> bool {
    #[cfg(windows)]
    {
        let Ok(port) = std::fs::read_to_string(runtime_dir().join(format!("{}.port", instance_name()))) else { return false };
        let Ok(addr) = format!("127.0.0.1:{}", port.trim()).parse::<std::net::SocketAddr>() else { return false };
        match std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(1)) {
            Ok(mut s) => {
                let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
                s.write_all(format!("rustytube {line}\n").as_bytes()).is_ok()
            }
            Err(_) => false,
        }
    }
    #[cfg(unix)]
    {
        match std::os::unix::net::UnixStream::connect(runtime_dir().join(format!("{}.sock", instance_name()))) {
            Ok(mut s) => {
                let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
                s.write_all(format!("rustytube {line}\n").as_bytes()).is_ok()
            }
            Err(_) => false,
        }
    }
}

/// Listen for other RustyTubes starting; `on_line` gets what they send.
pub fn instance_listen(on_line: impl Fn(String) + Send + 'static) {
    use std::io::BufRead;
    let handle = move |r: Box<dyn Read>| {
        let mut line = String::new();
        let _ = std::io::BufReader::new(r).read_line(&mut line);
        // Only lines from another RustyTube count.
        if let Some(l) = line.trim().strip_prefix("rustytube ") {
            on_line(l.to_string());
        }
    };
    #[cfg(windows)]
    {
        let Ok(listener) = std::net::TcpListener::bind("127.0.0.1:0") else { return };
        let Ok(addr) = listener.local_addr() else { return };
        let _ = std::fs::write(runtime_dir().join(format!("{}.port", instance_name())), addr.port().to_string());
        std::thread::spawn(move || {
            for conn in listener.incoming().map_while(Result::ok) {
                let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
                handle(Box::new(conn));
            }
        });
    }
    #[cfg(unix)]
    {
        let path = runtime_dir().join(format!("{}.sock", instance_name()));
        let _ = std::fs::remove_file(&path); // left over from a copy that didn't close cleanly
        let Ok(listener) = std::os::unix::net::UnixListener::bind(&path) else { return };
        std::thread::spawn(move || {
            for conn in listener.incoming().map_while(Result::ok) {
                let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
                handle(Box::new(conn));
            }
        });
    }
}

/// Clean up when RustyTube closes.
pub fn instance_done() {
    let ext = if cfg!(windows) { "port" } else { "sock" };
    let _ = std::fs::remove_file(runtime_dir().join(format!("{}.{ext}", instance_name())));
}

/// Start `exe --alerts` (the upload checker) when you log in, or stop doing that.
pub fn set_login_item(on: bool, exe: &std::path::Path) {
    #[cfg(windows)]
    {
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let mut c = Command::new("reg");
        if on {
            c.args(["add", key, "/v", "RustyTubeAlerts", "/t", "REG_SZ", "/f", "/d"]).arg(format!("\"{}\" --alerts", exe.display()));
        } else {
            c.args(["delete", key, "/v", "RustyTubeAlerts", "/f"]);
        }
        let _ = c.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    #[cfg(not(windows))]
    {
        let path = env_dir("XDG_CONFIG_HOME").unwrap_or_else(|| home().join(".config")).join("autostart/rustytube-alerts.desktop");
        if on {
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let entry = format!(
                "[Desktop Entry]\nType=Application\nName=RustyTube upload alerts\nComment=Tells you when channels you subscribe to upload\nExec={} --alerts\nIcon=rustytube\nNoDisplay=true\nX-KDE-autostart-phase=2\n",
                exe.display()
            );
            let _ = std::fs::write(&path, entry);
        } else {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Where the desktop shortcut goes: Desktop\RustyTube.lnk or ~/Desktop/rustytube.desktop.
pub fn desktop_shortcut_path() -> PathBuf {
    #[cfg(windows)]
    {
        // Ask Windows: the Desktop may have moved (for example into OneDrive).
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn SHGetFolderPathW(hwnd: isize, csidl: i32, token: isize, flags: u32, path: *mut u16) -> i32;
        }
        const CSIDL_DESKTOPDIRECTORY: i32 = 0x10;
        let mut buf = [0u16; 260];
        let desktop = if unsafe { SHGetFolderPathW(0, CSIDL_DESKTOPDIRECTORY, 0, 0, buf.as_mut_ptr()) } == 0 {
            let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            PathBuf::from(String::from_utf16_lossy(&buf[..n]))
        } else {
            home().join("Desktop")
        };
        desktop.join("RustyTube.lnk")
    }
    #[cfg(not(windows))]
    {
        user_dir("DESKTOP", "Desktop").join("rustytube.desktop")
    }
}

/// Put a RustyTube shortcut on the desktop. `icon` = a picture file to use when RustyTube's
/// icon isn't installed (Linux only).
pub fn make_desktop_shortcut(exe: &std::path::Path, icon: Option<&std::path::Path>) -> Result<(), String> {
    let path = desktop_shortcut_path();
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    #[cfg(windows)]
    {
        let _ = icon;
        // Windows shortcuts (.lnk) are made with the WScript.Shell helper. The paths go in as
        // environment variables, so no quoting can go wrong.
        let script = "$s=(New-Object -ComObject WScript.Shell).CreateShortcut($env:RT_LNK);$s.TargetPath=$env:RT_EXE;\
                      $s.WorkingDirectory=$env:RT_DIR;$s.IconLocation=$env:RT_EXE+',0';$s.Description='Watch YouTube with RustyTube';$s.Save()";
        let ok = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("RT_LNK", &path)
            .env("RT_EXE", exe)
            .env("RT_DIR", exe.parent().unwrap_or(exe))
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| e.to_string())?
            .success();
        if ok && path.exists() { Ok(()) } else { Err("Windows couldn't make the shortcut.".into()) }
    }
    #[cfg(not(windows))]
    {
        let exe_s = exe.display().to_string();
        let exec = if exe_s.contains([' ', '"', '\\']) { format!("\"{}\"", exe_s.replace('\\', "\\\\").replace('"', "\\\"")) } else { exe_s };
        let icon = icon.map_or("rustytube".to_string(), |p| p.display().to_string());
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=RustyTube\nGenericName=YouTube app\nComment=Watch YouTube with RustyTube\nExec={exec}\nIcon={icon}\nTerminal=false\nCategories=AudioVideo;Video;Player;\nStartupWMClass=rustytube\n"
        );
        std::fs::write(&path, entry).map_err(|e| e.to_string())?;
        // Desktops only start shortcuts that are marked as programs (and GNOME also as trusted).
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
        let _ = Command::new("gio").args(["set"]).arg(&path).args(["metadata::trusted", "true"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        Ok(())
    }
}

pub fn remove_desktop_shortcut() {
    let _ = std::fs::remove_file(desktop_shortcut_path());
}

/// Ask for a picture file (PNG, JPEG or WebP) with the system's file chooser. Blocks until
/// you pick one or cancel, so call it from a background thread.
pub fn pick_picture() -> Option<PathBuf> {
    #[cfg(windows)]
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-STA",
            "-Command",
            "[Console]::OutputEncoding=[Text.Encoding]::UTF8;Add-Type -AssemblyName System.Windows.Forms;\
             $d=New-Object System.Windows.Forms.OpenFileDialog;$d.Title='Choose a picture';\
             $d.Filter='Pictures|*.png;*.jpg;*.jpeg;*.webp';if($d.ShowDialog() -eq 'OK'){[Console]::Out.Write($d.FileName)}",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok();
    #[cfg(not(windows))]
    let out = {
        // KDE's chooser first, then GNOME's (zenity).
        let pictures = user_dir("PICTURES", "Pictures");
        Command::new("kdialog")
            .args(["--title", "Choose a picture", "--getopenfilename"])
            .arg(&pictures)
            .arg("image/png image/jpeg image/webp")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.code().is_some_and(|c| c <= 1)) // 1 = cancelled, which counts as an answer
            .or_else(|| {
                Command::new("zenity")
                    .args(["--file-selection", "--title=Choose a picture", "--file-filter=Pictures | *.png *.jpg *.jpeg *.webp *.PNG *.JPG *.JPEG *.WEBP"])
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
                    .ok()
            })
    };
    let path = String::from_utf8_lossy(&out?.stdout).trim().to_string();
    if path.is_empty() { None } else { Some(PathBuf::from(path)) }
}
