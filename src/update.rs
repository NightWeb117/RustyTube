// ---------- Keeping RustyTube itself up to date ----------
//
// Once a day RustyTube asks GitHub for its newest release. When there's a newer one it
// downloads the file that matches how RustyTube was installed, checks it against the release's
// SHA256SUMS.txt (a broken or changed download is refused), and installs it:
//
//   Windows installer   the new setup runs quietly (and starts RustyTube again)
//   Windows zip         the new files are copied over the old ones once RustyTube has closed
//   Linux portable      the program file is swapped for the new one (install.sh / .tar.gz)
//   Arch, .deb, .rpm    your package tool installs it (pacman, apt, dnf or zypper), after
//                       asking for your password in the system's own window (pkexec)
//
// A copy RustyTube can't update itself (built from source, or installed some other way) only
// gets told about the new version.

use super::*;
use std::io::{Read as _, Write as _};
#[cfg(windows)]
use std::os::windows::process::CommandExt as _;

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// "v1.2.3" → (1, 2, 3). Anything after the numbers ("-beta") is ignored.
fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let s = s.trim().trim_start_matches('v');
    let core = s.split(['-', '+']).next()?;
    let mut n = core.split('.').map(|p| p.parse::<u64>());
    let a = n.next()?.ok()?;
    let b = n.next().unwrap_or(Ok(0)).ok()?;
    let c = n.next().unwrap_or(Ok(0)).ok()?;
    Some((a, b, c))
}

/// Is version `a` newer than `b`?
pub fn newer(a: &str, b: &str) -> bool {
    matches!((parse_version(a), parse_version(b)), (Some(x), Some(y)) if x > y)
}

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub page: String, // the release page on GitHub
    pub assets: Vec<Asset>,
}

/// Where to ask for the newest release. Hidden test option: RUSTYTUBE_UPDATE_API=URL (a fake
/// release on this computer).
fn api_url() -> String {
    std::env::var("RUSTYTUBE_UPDATE_API").unwrap_or_else(|_| format!("https://api.github.com/repos/{}/releases/latest", usertheme::GITHUB_REPO))
}

/// Downloads only come from GitHub (or the test server).
fn allowed_url(url: &str) -> bool {
    url.starts_with("https://github.com/")
        || std::env::var("RUSTYTUBE_UPDATE_API").is_ok_and(|api| url.starts_with("http://127.0.0.1:") && api.starts_with("http://127.0.0.1:"))
}

/// Ask GitHub for the newest release: Some if it's newer than this RustyTube.
pub fn check() -> Result<Option<Release>, String> {
    let body = ureq::get(&api_url())
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(404, _) => "No releases yet.".to_string(),
            ureq::Error::Status(403 | 429, _) => "GitHub is busy; try again in a while.".to_string(),
            _ => "Couldn't reach GitHub.".to_string(),
        })?
        .into_string()
        .map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| "GitHub sent something unexpected.".to_string())?;
    if v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) {
        return Ok(None);
    }
    let version = v["tag_name"].as_str().unwrap_or_default().trim_start_matches('v').to_string();
    if !newer(&version, current()) {
        return Ok(None);
    }
    let assets = v["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| Some(Asset { name: x["name"].as_str()?.to_string(), url: x["browser_download_url"].as_str()?.to_string(), size: x["size"].as_u64().unwrap_or(0) }))
                .collect()
        })
        .unwrap_or_default();
    Ok(Some(Release {
        version,
        notes: v["body"].as_str().unwrap_or_default().to_string(),
        page: v["html_url"].as_str().unwrap_or_default().to_string(),
        assets,
    }))
}

// ----- How this RustyTube was installed -----

#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)] // some kinds only exist on Windows, others only on Linux
pub enum Kind {
    WinSetup { all_users: bool },
    WinZip,
    Portable,
    Pacman,
    Deb,
    Rpm { zypper: bool },
    /// RustyTube can't update this copy; the text says how to.
    Other(String),
}

fn exe() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?;
    // Linux: follow links (like /usr/bin/rustytube → …). Windows: keep the plain C:\… form.
    if cfg!(windows) { Some(p) } else { Some(p.canonicalize().unwrap_or(p)) }
}

#[cfg(not(windows))]
fn owned_by(cmd: &str, args: &[&str], exe: &std::path::Path) -> bool {
    Command::new(cmd).args(args).arg(exe).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

#[cfg_attr(windows, allow(dead_code))]
fn have(cmd: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
}

impl Kind {
    pub fn detect() -> Kind {
        let Some(exe) = exe() else { return Kind::Other("RustyTube couldn't find its own program file.".into()) };
        let s = exe.display().to_string().replace('\\', "/");
        if s.contains("/target/release/") || s.contains("/target/debug/") || s.contains("/target/x86_64") {
            return Kind::Other("This copy was built from the source code: update it with git pull and cargo build.".into());
        }
        #[cfg(windows)]
        {
            let dir = exe.parent().map(PathBuf::from).unwrap_or_default();
            if dir.join("unins000.exe").exists() {
                let all_users = ["ProgramFiles", "ProgramW6432"]
                    .iter()
                    .filter_map(|v| std::env::var(v).ok())
                    .any(|pf| s.to_lowercase().starts_with(&pf.replace('\\', "/").to_lowercase()));
                return Kind::WinSetup { all_users };
            }
            if writable(&dir) { Kind::WinZip } else { Kind::Other("RustyTube can't write to its own folder; download the new version from GitHub.".into()) }
        }
        #[cfg(not(windows))]
        {
            if s.starts_with("/usr/") || s.starts_with("/opt/") {
                if have("pacman") && owned_by("pacman", &["-Qqo"], &exe) {
                    return Kind::Pacman;
                }
                if have("dpkg") && owned_by("dpkg", &["-S"], &exe) {
                    return Kind::Deb;
                }
                if have("rpm") && owned_by("rpm", &["-qf"], &exe) {
                    return Kind::Rpm { zypper: have("zypper") && !have("dnf") };
                }
                return Kind::Other("RustyTube was installed in a way it can't update itself; update it the same way you installed it.".into());
            }
            let dir = exe.parent().map(PathBuf::from).unwrap_or_default();
            if writable(&dir) { Kind::Portable } else { Kind::Other("RustyTube can't write to its own folder; download the new version from GitHub.".into()) }
        }
    }

    /// The release file for this kind of install.
    fn pick<'a>(&self, r: &'a Release) -> Option<&'a Asset> {
        let suffix = match self {
            Kind::WinSetup { .. } => "-windows-x64-setup.exe",
            Kind::WinZip => "-windows-x64.zip",
            Kind::Portable => "-linux-x86_64.tar.gz",
            Kind::Pacman => "-x86_64.pkg.tar.zst",
            Kind::Deb => "_amd64.deb",
            Kind::Rpm { .. } => ".x86_64.rpm",
            Kind::Other(_) => return None,
        };
        r.assets.iter().find(|a| a.name.starts_with("rustytube") && a.name.ends_with(suffix))
    }

    /// How big this install's download is.
    pub fn size_of(&self, r: &Release) -> u64 {
        self.pick(r).map_or(0, |a| a.size)
    }

    pub fn can_update(&self) -> bool {
        !matches!(self, Kind::Other(_))
    }

    /// Updating needs your password (system packages).
    pub fn needs_password(&self) -> bool {
        matches!(self, Kind::Pacman | Kind::Deb | Kind::Rpm { .. })
    }

    pub fn describe(&self) -> String {
        match self {
            Kind::WinSetup { .. } => "the Windows installer".into(),
            Kind::WinZip => "the Windows zip".into(),
            Kind::Portable => "the portable Linux version".into(),
            Kind::Pacman => "an Arch package (pacman)".into(),
            Kind::Deb => "a .deb package (apt)".into(),
            Kind::Rpm { zypper: true } => "an .rpm package (zypper)".into(),
            Kind::Rpm { .. } => "an .rpm package (dnf)".into(),
            Kind::Other(why) => why.clone(),
        }
    }
}

fn writable(dir: &std::path::Path) -> bool {
    let probe = dir.join(format!(".rustytube-write-test-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

// ----- Downloading -----

/// SHA-256, fed a piece at a time (so a big download isn't kept in memory).
struct Sha256 {
    h: [u32; 8],
    buf: Vec<u8>,
    len: u64,
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];

    fn new() -> Self {
        Sha256 { h: [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19], buf: Vec::with_capacity(64), len: 0 }
    }

    fn block(&mut self, b: &[u8]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = self.h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(Self::K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for (h, x) in self.h.iter_mut().zip(v) {
            *h = h.wrapping_add(x);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.len += data.len() as u64;
        if !self.buf.is_empty() {
            let take = (64 - self.buf.len()).min(data.len());
            self.buf.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.buf.len() == 64 {
                let b = std::mem::take(&mut self.buf);
                self.block(&b);
            }
        }
        while data.len() >= 64 {
            self.block(&data[..64]);
            data = &data[64..];
        }
        self.buf.extend_from_slice(data);
    }

    fn hex(mut self) -> String {
        let bits = self.len * 8;
        let mut tail = std::mem::take(&mut self.buf);
        tail.push(0x80);
        while tail.len() % 64 != 56 {
            tail.push(0);
        }
        tail.extend_from_slice(&bits.to_be_bytes());
        for b in tail.chunks(64) {
            self.block(b);
        }
        self.h.iter().map(|x| format!("{x:08x}")).collect()
    }
}

pub fn update_dir() -> PathBuf {
    os::cache_base().join("rustytube").join("update")
}

/// Download this install's file from the release and check its fingerprint. `progress` counts
/// downloaded bytes. Returns the file.
pub fn download(r: &Release, kind: &Kind, progress: &AtomicU64) -> Result<PathBuf, String> {
    let asset = kind.pick(r).ok_or_else(|| format!("This release has no file for {}.", kind.describe()))?;
    let sums = r.assets.iter().find(|a| a.name == "SHA256SUMS.txt").ok_or("This release has no SHA256SUMS.txt, so the download can't be checked.")?;
    if !allowed_url(&asset.url) || !allowed_url(&sums.url) {
        return Err("The download isn't on GitHub, so it wasn't used.".into());
    }
    if asset.size > 600 << 20 || asset.name.contains(['/', '\\']) {
        return Err("The download looks wrong, so it wasn't used.".into());
    }
    let sums_text = ureq::get(&sums.url).timeout(Duration::from_secs(30)).call().map_err(|_| "Couldn't download SHA256SUMS.txt.")?.into_string().map_err(|e| e.to_string())?;
    let want = sums_text
        .lines()
        .filter_map(|l| l.split_once(char::is_whitespace))
        .find(|(_, n)| n.trim().trim_start_matches('*') == asset.name)
        .map(|(h, _)| h.trim().to_lowercase())
        .ok_or("SHA256SUMS.txt doesn't list this file, so it can't be checked.")?;
    let dir = update_dir();
    let _ = std::fs::remove_dir_all(&dir); // old downloads
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(&asset.name);
    let part = dir.join(format!("{}.part", asset.name));
    let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(20)).timeout_read(Duration::from_secs(60)).build();
    let resp = agent.get(&asset.url).call().map_err(|_| "The download didn't start (check your internet).")?;
    let mut reader = resp.into_reader().take(asset.size.max(1) + (1 << 20));
    let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut sha = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|_| "The download stopped part-way (check your internet).")?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        progress.fetch_add(n as u64, Ordering::Relaxed);
    }
    drop(out);
    if sha.hex() != want {
        let _ = std::fs::remove_file(&part);
        return Err("The download doesn't match its fingerprint (it's broken or was changed), so it wasn't used.".into());
    }
    std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
    Ok(path)
}

// ----- Installing -----

/// What to do after installing.
#[derive(Debug, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum After {
    /// RustyTube must close now (Windows: the installer or copier is waiting for it).
    Quit,
    /// Installed: it's used once RustyTube starts again.
    Restart,
}

/// Start `exe` once this RustyTube has closed (Linux).
pub fn relaunch_when_closed() {
    #[cfg(not(windows))]
    if let Some(exe) = exe() {
        let mut c = Command::new("sh");
        c.args(["-c", "while kill -0 \"$0\" 2>/dev/null; do sleep 0.2; done; exec \"$1\""]).arg(std::process::id().to_string()).arg(exe);
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let _ = os::spawn_detached(c);
    }
}

/// The command that runs a package tool as administrator: pkexec shows the system's own password
/// window. Hidden test option: RUSTYTUBE_UPDATE_SUDO=sudo (for automatic tests without a desktop).
#[cfg(not(windows))]
fn as_admin() -> Result<Command, String> {
    let tool = std::env::var("RUSTYTUBE_UPDATE_SUDO").unwrap_or_else(|_| "pkexec".into());
    if !have(&tool) {
        return Err("pkexec isn't installed, so RustyTube can't ask for your password.".into());
    }
    Ok(Command::new(tool))
}

/// The command to type yourself if installing a package didn't work.
pub fn manual_command(kind: &Kind, file: &std::path::Path) -> String {
    let f = file.display();
    match kind {
        Kind::Pacman => format!("sudo pacman -U '{f}'"),
        Kind::Deb => format!("sudo apt install '{f}'"),
        Kind::Rpm { zypper: true } => format!("sudo zypper install --allow-unsigned-rpm '{f}'"),
        Kind::Rpm { .. } => format!("sudo dnf install '{f}'"),
        _ => String::new(),
    }
}

/// Install the downloaded `file`. `relaunch` = start RustyTube again afterwards (Windows;
/// on Linux call relaunch_when_closed()).
pub fn install(kind: &Kind, file: &std::path::Path, relaunch: bool) -> Result<After, String> {
    let _ = relaunch;
    match kind {
        Kind::Other(why) => Err(why.clone()),
        #[cfg(windows)]
        Kind::WinSetup { all_users } => {
            let mut c = Command::new(file);
            c.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS", "/UPDATE=1", if *all_users { "/ALLUSERS" } else { "/CURRENTUSER" }]);
            if relaunch {
                c.arg("/RELAUNCH=1");
            }
            os::spawn_detached(c).map_err(|e| format!("Couldn't start the installer: {e}"))?;
            Ok(After::Quit)
        }
        #[cfg(windows)]
        Kind::WinZip => {
            let dir = exe().and_then(|e| e.parent().map(PathBuf::from)).ok_or("RustyTube couldn't find its folder.")?;
            let unpack = update_dir().join("unpacked");
            let _ = std::fs::remove_dir_all(&unpack);
            // Windows' own tar (in Windows since 2018) unpacks zips, without needing PowerShell's add-ons.
            std::fs::create_dir_all(&unpack).map_err(|e| e.to_string())?;
            let tar = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join(r"System32\tar.exe");
            let ok = Command::new(tar)
                .arg("-xf")
                .arg(file)
                .arg("-C")
                .arg(&unpack)
                .creation_flags(0x0800_0000)
                .stdin(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            let src = std::fs::read_dir(&unpack).ok().and_then(|mut d| d.find_map(|e| e.ok().map(|e| e.path()).filter(|p| p.join("rustytube.exe").exists())));
            let Some(src) = src.filter(|_| ok) else { return Err("Couldn't unpack the new version.".into()) };
            // The new RustyTube (from the unpacked download) waits for this one to close, then copies itself
            // and its files over the old ones (see finish_update_cli).
            let mut c = Command::new(src.join("rustytube.exe"));
            c.arg("--finish-update").arg(std::process::id().to_string()).arg(&src).arg(&dir).arg(if relaunch { "1" } else { "0" });
            os::spawn_detached(c).map_err(|e| format!("Couldn't start the update: {e}"))?;
            Ok(After::Quit)
        }
        #[cfg(not(windows))]
        Kind::Portable => {
            let exe = exe().ok_or("RustyTube couldn't find its own program file.")?;
            let unpack = update_dir().join("unpacked");
            let _ = std::fs::remove_dir_all(&unpack);
            std::fs::create_dir_all(&unpack).map_err(|e| e.to_string())?;
            let ok = Command::new("tar").arg("-xzf").arg(file).arg("-C").arg(&unpack).stdin(Stdio::null()).status().is_ok_and(|s| s.success());
            let new = std::fs::read_dir(&unpack).ok().and_then(|mut d| d.find_map(|e| e.ok().map(|e| e.path().join("rustytube")).filter(|p| p.is_file())));
            let Some(new) = new.filter(|_| ok) else { return Err("Couldn't unpack the new version.".into()) };
            // Copy next to the old one, then swap them in one step (the running RustyTube keeps the old file open).
            let tmp = exe.with_file_name(".rustytube.new");
            std::fs::copy(&new, &tmp).map_err(|e| format!("Couldn't copy the new version: {e}"))?;
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, &exe).map_err(|e| format!("Couldn't replace RustyTube: {e}"))?;
            let _ = std::fs::remove_dir_all(&unpack);
            Ok(After::Restart)
        }
        #[cfg(not(windows))]
        Kind::Pacman | Kind::Deb | Kind::Rpm { .. } => {
            let mut c = as_admin()?;
            match kind {
                Kind::Pacman => c.args(["pacman", "-U", "--noconfirm"]),
                Kind::Deb => c.args(["apt-get", "install", "-y", "--allow-downgrades"]),
                Kind::Rpm { zypper: true } => c.args(["zypper", "--non-interactive", "install", "--allow-unsigned-rpm"]),
                _ => c.args(["dnf", "install", "-y"]),
            };
            let out = c.arg(file).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
            match out.status.code() {
                Some(0) => Ok(After::Restart),
                Some(126) | Some(127) if std::env::var_os("RUSTYTUBE_UPDATE_SUDO").is_none() => Err("Cancelled (the password wasn't entered).".into()),
                _ => {
                    let err = String::from_utf8_lossy(&out.stderr);
                    let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
                    Err(format!("The package tool said: {last}"))
                }
            }
        }
        #[allow(unreachable_patterns)]
        _ => Err("RustyTube can't update itself here.".into()),
    }
}

fn process_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        let out = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .creation_flags(0x0800_0000)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
    }
    #[cfg(not(windows))]
    {
        Command::new("kill").arg("-0").arg(pid.to_string()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
    }
}

/// Copy everything in `from` into `to` (folders too), replacing what's there. A file that's in use
/// is tried again for a few seconds. Returns how many files were copied.
fn copy_over(from: &std::path::Path, to: &std::path::Path, log: &mut impl std::io::Write) -> Result<usize, String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut n = 0;
    for e in std::fs::read_dir(from).map_err(|e| e.to_string())?.flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            n += copy_over(&src, &dst, log)?;
            continue;
        }
        let mut tries = 0;
        loop {
            match std::fs::copy(&src, &dst) {
                Ok(_) => break,
                Err(err) if tries < 15 => {
                    tries += 1;
                    let _ = writeln!(log, "{} is in use ({err}); trying again", dst.display());
                    thread::sleep(Duration::from_secs(1));
                }
                Err(err) => return Err(format!("{}: {err}", dst.display())),
            }
        }
        n += 1;
    }
    Ok(n)
}

/// `rustytube --finish-update PID FROM TO RELAUNCH`: run by the new version (Windows zip) once it's
/// unpacked. Waits for the old RustyTube (PID) to close, copies the new files over it, and starts
/// it again if RELAUNCH is 1. Writes what happened to update.log.
pub fn finish_update_cli(args: &[String]) -> i32 {
    use std::io::Write;
    let _ = std::fs::create_dir_all(update_dir());
    let mut log = std::fs::File::create(update_dir().join("update.log")).map(Box::new).map(|b| b as Box<dyn Write>).unwrap_or_else(|_| Box::new(std::io::sink()));
    let (Some(pid), Some(from), Some(to)) = (args.first().and_then(|p| p.parse::<u32>().ok()), args.get(1), args.get(2)) else {
        let _ = writeln!(log, "Wrong arguments: {args:?}");
        return 2;
    };
    let relaunch = args.get(3).map(String::as_str) == Some("1");
    let _ = writeln!(log, "Updating {to} to RustyTube {} (waiting for {pid} to close)", current());
    for _ in 0..300 {
        if !process_alive(pid) {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    // RustyTube's upload checker runs the same program file, so it has to stop too.
    #[cfg(windows)]
    {
        let me = std::process::id();
        let _ = Command::new("taskkill")
            .args(["/F", "/IM", "rustytube.exe", "/FI", &format!("PID ne {me}")])
            .creation_flags(0x0800_0000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    thread::sleep(Duration::from_millis(500));
    let code = match copy_over(std::path::Path::new(from), std::path::Path::new(to), &mut log) {
        Ok(n) => {
            let _ = writeln!(log, "Updated ({n} files).");
            0
        }
        Err(e) => {
            let _ = writeln!(log, "The update could not copy the new files: {e}");
            1
        }
    };
    if relaunch {
        let exe = std::path::Path::new(to).join(if cfg!(windows) { "rustytube.exe" } else { "rustytube" });
        let _ = os::spawn_detached(Command::new(exe));
    }
    code
}

/// `rustytube --update-now`: check, download, check the fingerprint and install, without a window
/// (used by the automatic tests; also handy in a terminal). Returns the exit code.
pub fn update_now_cli() -> i32 {
    println!("RustyTube {} ({})", current(), Kind::detect().describe());
    let r = match check() {
        Ok(Some(r)) => r,
        Ok(None) => {
            println!("Up to date.");
            return 0;
        }
        Err(e) => {
            println!("ERROR: {e}");
            return 1;
        }
    };
    let kind = Kind::detect();
    println!("Downloading RustyTube {}…", r.version);
    let file = match download(&r, &kind, &AtomicU64::new(0)) {
        Ok(f) => f,
        Err(e) => {
            println!("ERROR: {e}");
            return 1;
        }
    };
    println!("Fingerprint OK. Installing…");
    match install(&kind, &file, false) {
        Ok(After::Quit) => println!("The update finishes once this closes."),
        Ok(After::Restart) => println!("Updated to {}.", r.version),
        Err(e) => {
            println!("ERROR: {e}");
            return 1;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("0.3.0", "0.2.0") && newer("v1.0", "0.9.9") && newer("0.2.10", "0.2.9"));
        assert!(!newer("0.2.0", "0.2.0") && !newer("0.1.9", "0.2.0") && !newer("garbage", "0.1.0"));
        assert_eq!(parse_version("v2.1.3-beta"), Some((2, 1, 3)));
    }

    #[test]
    fn sha256_matches_known_answers() {
        let h = |b: &[u8]| {
            let mut s = Sha256::new();
            s.update(b);
            s.hex()
        };
        assert_eq!(h(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(h(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        // Fed in uneven pieces, it's the same as all at once (and as the SponsorBlock one).
        let data: Vec<u8> = (0..100_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let mut s = Sha256::new();
        for c in data.chunks(997) {
            s.update(c);
        }
        assert_eq!(s.hex(), sha256_hex(&data));
    }

    #[test]
    fn picks_the_right_file() {
        let names = [
            "rustytube-0.3.0-windows-x64-setup.exe",
            "rustytube-0.3.0-windows-x64.zip",
            "rustytube-0.3.0-linux-x86_64.tar.gz",
            "rustytube-0.3.0-1-x86_64.pkg.tar.zst",
            "rustytube_0.3.0-1_amd64.deb",
            "rustytube-0.3.0-1.x86_64.rpm",
            "SHA256SUMS.txt",
        ];
        let r = Release {
            version: "0.3.0".into(),
            notes: String::new(),
            page: String::new(),
            assets: names.iter().map(|n| Asset { name: n.to_string(), url: format!("https://github.com/x/{n}"), size: 1 }).collect(),
        };
        let kinds = [Kind::WinSetup { all_users: false }, Kind::WinZip, Kind::Portable, Kind::Pacman, Kind::Deb, Kind::Rpm { zypper: false }];
        for (k, n) in kinds.iter().zip(names) {
            assert_eq!(k.pick(&r).map(|a| a.name.as_str()), Some(n), "{k:?}");
        }
        assert!(Kind::Other("x".into()).pick(&r).is_none());
        assert!(!allowed_url("https://evil.example/rustytube.exe") && allowed_url("https://github.com/NightWeb117/RustyTube/releases/download/v1/x"));
    }

    #[test]
    fn copies_new_files_over_old_ones() {
        let base = std::env::temp_dir().join(format!("rustytube-copy-test-{}", std::process::id()));
        let (new, old) = (base.join("new"), base.join("old"));
        std::fs::create_dir_all(new.join("tools")).unwrap();
        std::fs::create_dir_all(old.join("tools")).unwrap();
        std::fs::write(new.join("rustytube.exe"), "v2").unwrap();
        std::fs::write(new.join("tools/yt-dlp.exe"), "v2").unwrap();
        std::fs::write(old.join("rustytube.exe"), "v1").unwrap();
        std::fs::write(old.join("tools/yt-dlp.exe"), "v1").unwrap();
        std::fs::write(old.join("tools/keep.txt"), "mine").unwrap();
        assert_eq!(copy_over(&new, &old, &mut Vec::new()).unwrap(), 2);
        assert_eq!(std::fs::read_to_string(old.join("rustytube.exe")).unwrap(), "v2");
        assert_eq!(std::fs::read_to_string(old.join("tools/yt-dlp.exe")).unwrap(), "v2");
        assert_eq!(std::fs::read_to_string(old.join("tools/keep.txt")).unwrap(), "mine");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_development_build_is_not_updated() {
        // Tests run from target/…, so this copy counts as built from source.
        assert!(!Kind::detect().can_update());
    }
}
