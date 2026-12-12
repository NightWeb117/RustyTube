// ---------- Themes people make (the theme creator) and share (Community themes) ----------
//
// A theme file is a small JSON file with a name and six colours, plus an optional moving
// background borrowed from the built-in animated themes. It holds no code, so a theme from
// someone else can't do anything except change colours.
//
//   Your themes:       <data folder>/rustytube/themes/*.json   (made in the theme creator)
//   Community themes:  the themes/ folder of RustyTube's GitHub repository, downloaded into
//                      <cache folder>/rustytube/community-themes/ and kept for offline use.
//
// Sharing opens GitHub's "new file" page with the theme filled in; GitHub turns that into a
// pull request, and once it's merged the theme appears under Community for everyone.

use super::*;

/// The GitHub repository that hosts Community themes.
pub const GITHUB_REPO: &str = "NightWeb117/RustyTube";
/// The biggest theme file we accept (a real one is about 400 bytes).
const MAX_FILE: usize = 8 * 1024;
const MAX_COMMUNITY: usize = 500;

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct ThemeFile {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// "dark", "light" or "animated".
    #[serde(default = "default_style")]
    pub style: String,
    /// For animated themes: which moving background, by the built-in theme's name ("Aurora"...).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub animation: String,
    pub colors: ThemeColors,
}

fn default_style() -> String {
    "dark".into()
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct ThemeColors {
    pub background: String,
    pub surface: String, // cards, buttons, pop-up windows
    pub text: String,
    pub subtext: String, // grey text
    pub accent: String,  // highlights, progress bar, selected things
    pub link: String,    // links
}

/// The six colours as the theme creator edits them.
pub type Six = [Color32; 6];
pub const COLOR_NAMES: [(&str, &str); 6] = [
    ("Background", "The page behind everything"),
    ("Cards and buttons", "Boxes, buttons, menus and pop-up windows"),
    ("Text", "Titles and normal text"),
    ("Grey text", "View counts, dates and hints"),
    ("Accent", "Highlights, the progress bar and what's selected"),
    ("Links", "Links and channel names"),
];

pub fn hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

pub fn parse_hex(s: &str) -> Option<Color32> {
    let h = s.trim().strip_prefix('#')?;
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some(rgb(v(0)?, v(2)?, v(4)?))
}

/// How readable `fg` is on `bg` (WCAG contrast ratio: 1 = invisible, 21 = black on white).
pub fn contrast(fg: Color32, bg: Color32) -> f32 {
    let lum = |c: Color32| {
        let ch = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    };
    let (a, b) = (lum(fg), lum(bg));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The names of the moving backgrounds a theme can use.
pub fn animation_names() -> Vec<&'static str> {
    THEMES.iter().filter(|t| t.group == ThemeGroup::Animated).map(|t| t.name).collect()
}

impl ThemeFile {
    pub fn six(&self) -> Option<Six> {
        let c = &self.colors;
        Some([parse_hex(&c.background)?, parse_hex(&c.surface)?, parse_hex(&c.text)?, parse_hex(&c.subtext)?, parse_hex(&c.accent)?, parse_hex(&c.link)?])
    }

    pub fn set_six(&mut self, s: &Six) {
        self.colors = ThemeColors { background: hex(s[0]), surface: hex(s[1]), text: hex(s[2]), subtext: hex(s[3]), accent: hex(s[4]), link: hex(s[5]) };
    }

    pub fn palette(&self) -> Palette {
        let Some([bg, surface, text, sub, accent, link]) = self.six() else { return DARK };
        match self.style.as_str() {
            "light" => light(bg, surface, text, sub, accent, link),
            "animated" => animated(bg, surface, text, sub, accent, link),
            _ => dark(bg, surface, text, sub, accent, link),
        }
    }

    pub fn anim(&self) -> Anim {
        if self.style != "animated" {
            return Anim::None;
        }
        let name = if self.animation.is_empty() { "Aurora" } else { &self.animation };
        theme_anim(name)
    }

    /// Problems that stop the theme being saved or shared ("" = fine).
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let name = self.name.trim();
        if name.is_empty() {
            out.push("Give your theme a name.".into());
        }
        if name.chars().count() > 40 || self.name.chars().any(char::is_control) {
            out.push("The name can be at most 40 characters, on one line.".into());
        }
        if THEMES.iter().any(|t| t.name.eq_ignore_ascii_case(name)) {
            out.push("That name is taken by a built-in theme.".into());
        }
        if self.author.chars().count() > 40 || self.author.chars().any(char::is_control) {
            out.push("The author can be at most 40 characters, on one line.".into());
        }
        if self.description.chars().count() > 200 {
            out.push("The description can be at most 200 characters.".into());
        }
        if !["dark", "light", "animated"].contains(&self.style.as_str()) {
            out.push("The style must be dark, light or animated.".into());
        }
        if self.style == "animated" && !self.animation.is_empty() && !animation_names().contains(&self.animation.as_str()) {
            out.push(format!("Unknown animation \"{}\".", self.animation));
        }
        match self.six() {
            None => out.push("Every colour must look like #1a2b3c.".into()),
            Some(s) => {
                if contrast(s[2], s[0]) < 4.5 || contrast(s[2], s[1]) < 4.5 {
                    out.push("The text is hard to read on the background or the cards: make them more different.".into());
                }
                if contrast(s[3], s[0]) < 3.0 {
                    out.push("The grey text is hard to read on the background.".into());
                }
                if self.style == "light" && contrast(Color32::WHITE, s[0]) > contrast(Color32::BLACK, s[0]) {
                    out.push("A light theme needs a light background (or pick Dark).".into());
                }
                if self.style != "light" && contrast(Color32::BLACK, s[0]) > contrast(Color32::WHITE, s[0]) {
                    out.push("A dark theme needs a dark background (or pick Light).".into());
                }
            }
        }
        out
    }

    pub fn to_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).unwrap_or_default();
        s.push('\n');
        s
    }
}

/// A file name from a theme's name: "Cherry Blossom!" → "cherry-blossom".
pub fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.trim().chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
    }
    let s = s.trim_end_matches('-').chars().take(40).collect::<String>();
    if s.is_empty() { "theme".into() } else { s }
}

// ----- The themes RustyTube knows about besides the built-in ones -----

#[derive(Clone)]
pub struct CustomTheme {
    pub id: String, // "user:cherry-blossom" or "community:cherry-blossom"
    pub file: ThemeFile,
    pub path: PathBuf,
}

impl CustomTheme {
    pub fn community(&self) -> bool {
        self.id.starts_with("community:")
    }
}

static CUSTOM: Mutex<Vec<CustomTheme>> = Mutex::new(Vec::new());

pub fn user_dir() -> PathBuf {
    data_dir().join("themes")
}

pub fn community_dir() -> PathBuf {
    os::cache_base().join("rustytube").join("community-themes")
}

fn read_dir(dir: &std::path::Path, kind: &str) -> Vec<CustomTheme> {
    let mut out: Vec<CustomTheme> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("json") || e.metadata().ok()?.len() > MAX_FILE as u64 {
                return None;
            }
            let file: ThemeFile = serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
            if !file.problems().is_empty() {
                return None;
            }
            let stem = path.file_stem()?.to_string_lossy().to_string();
            Some(CustomTheme { id: format!("{kind}:{stem}"), file, path })
        })
        .collect();
    out.sort_by_key(|t| t.file.name.to_lowercase());
    out
}

/// (Re)read your themes and the downloaded Community themes.
pub fn load() {
    let mut all = read_dir(&user_dir(), "user");
    all.extend(read_dir(&community_dir(), "community"));
    *CUSTOM.lock().unwrap() = all;
}

pub fn all() -> Vec<CustomTheme> {
    CUSTOM.lock().unwrap().clone()
}

pub fn get(id: &str) -> Option<CustomTheme> {
    if !id.contains(':') {
        return None;
    }
    CUSTOM.lock().unwrap().iter().find(|t| t.id == id).cloned()
}

/// Save one of your themes. `old` = the file it was loaded from (when editing). Returns its id.
pub fn save(file: &ThemeFile, old: Option<&std::path::Path>) -> Result<String, String> {
    let dir = user_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let base = slug(&file.name);
    let mut path = dir.join(format!("{base}.json"));
    let mut n = 2;
    while path.exists() && Some(path.as_path()) != old {
        path = dir.join(format!("{base}-{n}.json"));
        n += 1;
    }
    std::fs::write(&path, file.to_json()).map_err(|e| e.to_string())?;
    if let Some(o) = old.filter(|o| *o != path) {
        let _ = std::fs::remove_file(o);
    }
    load();
    Ok(format!("user:{}", path.file_stem().unwrap_or_default().to_string_lossy()))
}

pub fn delete(id: &str) {
    if let Some(t) = get(id).filter(|t| !t.community()) {
        let _ = std::fs::remove_file(&t.path);
        load();
    }
}

/// GitHub's "create a new file" page with the theme already filled in. For people who can't
/// change the repository, GitHub makes a copy (fork) and a pull request for them.
pub fn share_url(file: &ThemeFile) -> String {
    let mut name = slug(&file.name);
    if !file.author.trim().is_empty() {
        name = format!("{name}-by-{}", slug(&file.author));
    }
    format!("https://github.com/{GITHUB_REPO}/new/main/themes?filename={}.json&value={}", url_encode(&name), url_encode(&file.to_json()))
}

/// Download the Community themes from GitHub (only files that changed since last time).
/// Returns how many there are.
pub fn fetch_community() -> Result<usize, String> {
    // Hidden test option: RUSTYTUBE_THEMES_REF=BRANCH reads the themes from another branch.
    let branch = std::env::var("RUSTYTUBE_THEMES_REF").unwrap_or_else(|_| "main".into());
    let list = ureq::get(&format!("https://api.github.com/repos/{GITHUB_REPO}/contents/themes?ref={}", url_encode(&branch)))
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(404, _) => "No Community themes yet.".to_string(),
            ureq::Error::Status(403 | 429, _) => "GitHub is busy; try again in a while.".to_string(),
            _ => "Couldn't reach GitHub.".to_string(),
        })?
        .into_string()
        .map_err(|e| e.to_string())?;
    let list: Vec<serde_json::Value> = serde_json::from_str(&list).map_err(|_| "GitHub sent something unexpected.".to_string())?;
    let dir = community_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Which version (git sha) of each file we have, so unchanged ones aren't downloaded again.
    let index_path = dir.join("index.txt");
    let index = std::fs::read_to_string(&index_path).unwrap_or_default();
    let mut have: HashMap<String, String> = index.lines().filter_map(|l| l.split_once(' ')).map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let mut keep = HashSet::new();
    for item in list.iter().take(MAX_COMMUNITY) {
        let (Some(name), Some(sha), Some(url)) = (item["name"].as_str(), item["sha"].as_str(), item["download_url"].as_str()) else { continue };
        let Some(stem) = name.strip_suffix(".json") else { continue };
        // Only plain file names, so nothing can be written outside the folder.
        if item["type"] != "file" || stem.is_empty() || !stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            continue;
        }
        if item["size"].as_u64().unwrap_or(0) as usize > MAX_FILE || !url.starts_with("https://raw.githubusercontent.com/") {
            continue;
        }
        let path = dir.join(name);
        if have.get(stem).is_some_and(|s| s == sha) && path.exists() {
            keep.insert(stem.to_string());
            continue;
        }
        let Ok(resp) = ureq::get(url).timeout(Duration::from_secs(15)).call() else { continue };
        let mut body = String::new();
        if resp.into_reader().take(MAX_FILE as u64 + 1).read_to_string(&mut body).is_err() || body.len() > MAX_FILE {
            continue;
        }
        let Ok(file) = serde_json::from_str::<ThemeFile>(&body) else { continue };
        if !file.problems().is_empty() {
            continue;
        }
        if std::fs::write(&path, &body).is_ok() {
            have.insert(stem.to_string(), sha.to_string());
            keep.insert(stem.to_string());
        }
    }
    // Themes removed from GitHub go away here too.
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) == Some("json") && !keep.contains(&*p.file_stem().unwrap_or_default().to_string_lossy()) {
            let _ = std::fs::remove_file(p);
        }
    }
    have.retain(|k, _| keep.contains(k));
    let _ = std::fs::write(&index_path, have.iter().map(|(a, b)| format!("{a} {b}\n")).collect::<String>());
    load();
    Ok(keep.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ThemeFile {
        serde_json::from_str(include_str!("../themes/cherry-blossom-by-rustytube.json")).unwrap()
    }

    #[test]
    fn starter_themes_are_fine() {
        for f in std::fs::read_dir("themes").unwrap().flatten() {
            if f.path().extension().is_some_and(|x| x == "json") {
                let t: ThemeFile = serde_json::from_str(&std::fs::read_to_string(f.path()).unwrap()).unwrap();
                assert!(t.problems().is_empty(), "{:?}: {:?}", f.path(), t.problems());
            }
        }
    }

    #[test]
    fn colours_round_trip() {
        let t = sample();
        let mut u = t.clone();
        u.set_six(&t.six().unwrap());
        assert_eq!(t, u);
        assert_eq!(parse_hex("#ff7eb6"), Some(rgb(255, 126, 182)));
        assert_eq!(parse_hex("red"), None);
        assert_eq!(parse_hex("#12345"), None);
    }

    #[test]
    fn unreadable_and_bad_themes_are_refused() {
        let mut t = sample();
        t.colors.text = t.colors.background.clone();
        assert!(t.problems().iter().any(|p| p.contains("hard to read")));
        let mut t = sample();
        t.name = "Dark".into();
        assert!(!t.problems().is_empty());
        let mut t = sample();
        t.style = "light".into();
        assert!(t.problems().iter().any(|p| p.contains("light background")));
        let mut t = sample();
        t.name = "   ".into();
        assert!(!t.problems().is_empty());
    }

    #[test]
    fn animated_theme_uses_its_background() {
        let t: ThemeFile = serde_json::from_str(include_str!("../themes/neon-arcade-by-rustytube.json")).unwrap();
        assert!(t.anim() == Anim::Synthwave);
        assert!(sample().anim() == Anim::None);
    }

    #[test]
    fn file_names() {
        assert_eq!(slug("Cherry Blossom!"), "cherry-blossom");
        assert_eq!(slug("  ../../etc  "), "etc");
        assert_eq!(slug("日本"), "theme");
        let mut t = sample();
        t.author = "Some One".into();
        let url = share_url(&t);
        assert!(url.starts_with("https://github.com/NightWeb117/RustyTube/new/main/themes?filename=cherry-blossom-by-some-one.json&value=%7B"));
    }

    #[test]
    fn save_edit_delete_and_desktop_shortcut() {
        // Everything goes into a throwaway home folder.
        let tmp = std::env::temp_dir().join(format!("rustytube-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::env::set_var("HOME", &tmp);
        std::env::set_var("XDG_DATA_HOME", tmp.join("data"));
        std::env::set_var("XDG_CACHE_HOME", tmp.join("cache"));
        std::env::set_var("XDG_CONFIG_HOME", tmp.join("config"));

        let t = sample();
        let id = save(&t, None).unwrap();
        assert_eq!(id, "user:cherry-blossom");
        let id2 = save(&t, None).unwrap();
        assert_eq!(id2, "user:cherry-blossom-2", "a second theme with the same name gets its own file");
        assert_eq!(get(&id).unwrap().file, t);
        assert!(theme_palette(&id) == t.palette());
        // Renaming while editing replaces the old file.
        let mut renamed = t.clone();
        renamed.name = "Plum".into();
        let old = get(&id).unwrap().path;
        let id3 = save(&renamed, Some(&old)).unwrap();
        assert_eq!(id3, "user:plum");
        assert!(!old.exists());
        delete(&id3);
        delete(&id2);
        assert!(all().is_empty());

        #[cfg(not(windows))]
        {
            let exe = tmp.join("my apps/rustytube");
            os::make_desktop_shortcut(&exe, None).unwrap();
            let p = os::desktop_shortcut_path();
            let text = std::fs::read_to_string(&p).unwrap();
            assert!(text.contains("Exec=\"") && text.contains("my apps/rustytube\""), "{text}");
            use std::os::unix::fs::PermissionsExt;
            assert!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o111 != 0);
            os::remove_desktop_shortcut();
            assert!(!p.exists());
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
