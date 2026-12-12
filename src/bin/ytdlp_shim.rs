// Windows only: a tiny "yt-dlp.exe" for RustyTube's bundle. mpv (and anything else that
// wants a yt-dlp program) runs this, and it passes everything on to the bundled Python
// running yt-dlp's zip file, so there's just one copy of yt-dlp to keep up to date.
// Layout: tools\yt-dlp.exe (this), tools\yt-dlp (the zip), python\python.exe.

fn main() {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let tools = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default();
        let python = tools.parent().map(|d| d.join("python").join("python.exe")).unwrap_or_default();
        let status = std::process::Command::new(python)
            .arg(tools.join("yt-dlp"))
            .args(std::env::args_os().skip(1))
            .creation_flags(CREATE_NO_WINDOW)
            .status();
        std::process::exit(match status {
            Ok(s) => s.code().unwrap_or(1),
            Err(e) => {
                eprintln!("yt-dlp: couldn't start the bundled Python: {e}");
                1
            }
        });
    }
    #[cfg(not(windows))]
    {
        eprintln!("This helper is only for RustyTube on Windows.");
        std::process::exit(1);
    }
}
