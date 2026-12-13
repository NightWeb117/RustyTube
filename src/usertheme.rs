// ---------- Themes people make (the theme creator) and share (Community themes) ----------
//
// A theme is a small JSON file: a name, colours, and optionally a background (gradient, one of
// the built-in moving backgrounds, or a picture), a custom logo (recoloured gear or a picture,
// and the "Rusty"/"Tube" words), corner roundness and size. Pictures sit next to the JSON file
// as <name>.logo.png and <name>.background.jpg. Nothing in a theme is code, so a theme from
// someone else can only change how RustyTube looks.
//
//   Your themes:       <data folder>/rustytube/themes/
//   Community themes:  the themes/ folder of RustyTube's GitHub repository, downloaded into
//                      <cache folder>/rustytube/community-themes/ and kept for offline use.
//
// Sharing opens GitHub with the theme filled in (or, with pictures, GitHub's upload page and
// a folder with the files to drop in); GitHub turns that into a pull request, and once it's
// merged the theme appears under Community for everyone.

use super::*;

/// The GitHub repository that hosts Community themes.
pub const GITHUB_REPO: &str = "NightWeb117/RustyTube";
/// The biggest theme file we accept (a real one is under 2 KB).
const MAX_FILE: usize = 8 * 1024;
const MAX_LOGO: usize = 300 * 1024;
const MAX_BACKGROUND: usize = 1536 * 1024;
const MAX_COMMUNITY: usize = 500;
/// Biggest sizes of the pictures RustyTube makes from the ones you pick.
const LOGO_PX: u32 = 256;
const BG_W: u32 = 1920;
const BG_H: u32 = 1080;

fn one() -> f32 {
    1.0
}
fn is_one(v: &f32) -> bool {
    (*v - 1.0).abs() < 0.001
}
fn yes() -> bool {
    true
}
fn is_true(v: &bool) -> bool {
    *v
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct ThemeFile {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// "dark" or "light" ("animated" in older files = dark with a moving background).
    #[serde(default = "default_style")]
    pub style: String,
    /// The moving background, by the built-in theme's name ("Aurora"...).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub animation: String,
    pub colors: ThemeColors,
    #[serde(default, skip_serializing_if = "MoreColors::is_empty")]
    pub more_colors: MoreColors,
    #[serde(default, skip_serializing_if = "Background::is_plain")]
    pub background: Background,
    #[serde(default, skip_serializing_if = "LogoSpec::is_default")]
    pub logo: LogoSpec,
    /// Corner roundness: 0 = square, 1 = normal, 2 = very round.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub corners: f32,
    /// Size of everything (text, buttons...): 0.85 to 1.3.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub size: f32,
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

/// Extra colours; empty = worked out from the six main ones.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Debug)]
pub struct MoreColors {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub window: String, // pop-up windows and menus
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hover: String, // what you point at
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub border: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub field: String, // the search box and other text boxes
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub titles: String, // video titles (normally the text colour)
}

impl MoreColors {
    fn is_empty(&self) -> bool {
        *self == MoreColors::default()
    }
    pub fn fields_mut(&mut self) -> [(&'static str, &'static str, &mut String); 6] {
        [
            ("Pop-up windows", "Menus, Settings and this window", &mut self.window),
            ("Pointed at", "Cards and rows under the mouse", &mut self.hover),
            ("Borders", "Thin lines around boxes", &mut self.border),
            ("Search box", "And other text boxes", &mut self.field),
            ("Errors", "Warnings and problems", &mut self.error),
            ("Video titles", "Normally the text colour", &mut self.titles),
        ]
    }
    fn all(&self) -> [&String; 6] {
        [&self.window, &self.hover, &self.border, &self.field, &self.error, &self.titles]
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct Background {
    /// "solid", "gradient", "animation" or "picture" ("" = solid, or animation for old animated themes).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub top: String, // gradient colours
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bottom: String,
    /// The picture's file name (next to the theme file).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image: String,
    /// How much the picture is darkened (or lightened, in a light theme) so text stays readable: 0.2 to 0.85.
    #[serde(default = "default_dim")]
    pub dim: f32,
    /// How solid the side bar and top bar are over the background: 0.2 to 1.
    #[serde(default = "default_panels")]
    pub panels: f32,
}

fn default_dim() -> f32 {
    0.45
}
fn default_panels() -> f32 {
    0.5
}

impl Default for Background {
    fn default() -> Self {
        Background { kind: String::new(), top: String::new(), bottom: String::new(), image: String::new(), dim: default_dim(), panels: default_panels() }
    }
}

impl Background {
    fn is_plain(&self) -> bool {
        *self == Background::default() || (self.kind == "solid" && Background { kind: String::new(), ..self.clone() } == Background::default())
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct LogoSpec {
    /// Gear colours (top left to bottom right), the middle, and the play triangle. Empty = RustyTube's own.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub gear: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub gear2: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub center: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub play: String,
    /// Your own picture instead of the gear (file name next to the theme file).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image: String,
    /// The gear spins while something loads.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub spin: bool,
    /// The words beside the logo, normally "Rusty" and "Tube".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub word1: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub word2: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub word1_color: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub word2_color: String,
}

impl Default for LogoSpec {
    fn default() -> Self {
        LogoSpec {
            gear: String::new(),
            gear2: String::new(),
            center: String::new(),
            play: String::new(),
            image: String::new(),
            spin: true,
            word1: String::new(),
            word2: String::new(),
            word1_color: String::new(),
            word2_color: String::new(),
        }
    }
}

impl LogoSpec {
    fn is_default(&self) -> bool {
        *self == LogoSpec::default()
    }
}

// ----- What a theme looks like on screen (besides the palette) -----

#[derive(Clone, PartialEq, Debug)]
pub enum BgLook {
    Plain,
    Gradient(Color32, Color32),
    /// The picture, how much it's darkened (0..1), and the colour it's darkened towards.
    Picture(PathBuf, f32, Color32),
}

#[derive(Clone, PartialEq, Debug)]
pub struct LogoLook {
    pub gear: Color32,
    pub gear2: Color32,
    pub center: Color32,
    pub play: Color32,
    pub picture: Option<PathBuf>,
    pub spin: bool,
    pub word1: String,
    pub word2: String,
    pub word1_color: Option<Color32>, // None = the text colour
    pub word2_color: Option<Color32>, // None = the accent colour
}

impl Default for LogoLook {
    fn default() -> Self {
        LogoLook {
            gear: rgb(247, 118, 32),
            gear2: rgb(222, 32, 38),
            center: rgb(24, 24, 24),
            play: rgb(250, 250, 250),
            picture: None,
            spin: true,
            word1: "Rusty".into(),
            word2: "Tube".into(),
            word1_color: None,
            word2_color: None,
        }
    }
}

impl LogoLook {
    /// The parts of the logo that need the logo pictures redrawn.
    pub fn image_key(&self) -> (Color32, Color32, Color32, Color32, Option<PathBuf>) {
        (self.gear, self.gear2, self.center, self.play, self.picture.clone())
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Look {
    pub corners: f32,
    pub size: f32,
    pub titles: Option<Color32>,
    pub logo: LogoLook,
    pub bg: BgLook,
}

impl Default for Look {
    fn default() -> Self {
        Look { corners: 1.0, size: 1.0, titles: None, logo: LogoLook::default(), bg: BgLook::Plain }
    }
}

/// The six main colours as the theme creator edits them.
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

/// An optional colour: "" = automatic (None). Bad values count as automatic too.
fn opt_hex(s: &str) -> Option<Color32> {
    if s.is_empty() { None } else { parse_hex(s) }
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

/// A picture's file name inside a theme folder: "<name>.logo.png" or "<name>.background.jpg".
pub fn valid_image_name(s: &str) -> bool {
    let Some((rest, ext)) = s.rsplit_once('.') else { return false };
    let Some((stem, kind)) = rest.rsplit_once('.') else { return false };
    !stem.is_empty()
        && stem.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && ["logo", "background"].contains(&kind)
        && ["png", "jpg", "jpeg", "webp"].contains(&ext)
}

/// The words beside the logo can't pretend to be YouTube or Google.
fn bad_word(s: &str) -> bool {
    let w: String = s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    w.contains("youtube") || w.contains("google")
}

impl ThemeFile {
    /// An empty theme with RustyTube's normal look.
    pub fn blank() -> ThemeFile {
        ThemeFile {
            name: String::new(),
            author: String::new(),
            description: String::new(),
            style: default_style(),
            animation: String::new(),
            colors: ThemeColors { background: String::new(), surface: String::new(), text: String::new(), subtext: String::new(), accent: String::new(), link: String::new() },
            more_colors: MoreColors::default(),
            background: Background::default(),
            logo: LogoSpec::default(),
            corners: 1.0,
            size: 1.0,
        }
    }

    pub fn six(&self) -> Option<Six> {
        let c = &self.colors;
        Some([parse_hex(&c.background)?, parse_hex(&c.surface)?, parse_hex(&c.text)?, parse_hex(&c.subtext)?, parse_hex(&c.accent)?, parse_hex(&c.link)?])
    }

    pub fn set_six(&mut self, s: &Six) {
        self.colors = ThemeColors { background: hex(s[0]), surface: hex(s[1]), text: hex(s[2]), subtext: hex(s[3]), accent: hex(s[4]), link: hex(s[5]) };
    }

    /// "solid", "gradient", "animation" or "picture".
    pub fn bg_kind(&self) -> &str {
        match self.background.kind.as_str() {
            "" if self.style == "animated" => "animation",
            "" => "solid",
            k => k,
        }
    }

    pub fn is_light(&self) -> bool {
        self.style == "light"
    }

    /// Older files say style "animated"; the creator works with dark + a moving background.
    pub fn normalize(&mut self) {
        if self.style == "animated" {
            self.style = "dark".into();
            if self.background.kind.is_empty() {
                self.background.kind = "animation".into();
            }
        }
        if self.bg_kind() == "animation" && self.animation.is_empty() {
            self.animation = "Aurora".into();
        }
    }

    pub fn palette(&self) -> Palette {
        let Some([bg, surface, text, sub, accent, link]) = self.six() else { return DARK };
        let mut p = if self.is_light() { light(bg, surface, text, sub, accent, link) } else { dark(bg, surface, text, sub, accent, link) };
        if self.bg_kind() != "solid" {
            // See-through panels and cards, so the background shows.
            let panels = self.background.panels.clamp(0.2, 1.0);
            p.panel = bg.gamma_multiply(panels);
            p.raised = surface.gamma_multiply((0.82_f32).max(panels));
            p.hover = mix(bg, surface, 0.8).gamma_multiply((0.7_f32).max(panels));
            p.window = surface;
        }
        let m = &self.more_colors;
        for (s, slot) in [(&m.window, &mut p.window), (&m.hover, &mut p.hover), (&m.border, &mut p.border), (&m.field, &mut p.field), (&m.error, &mut p.error)] {
            if let Some(c) = opt_hex(s) {
                *slot = c;
            }
        }
        p
    }

    pub fn anim(&self) -> Anim {
        if self.bg_kind() != "animation" {
            return Anim::None;
        }
        theme_anim(if self.animation.is_empty() { "Aurora" } else { &self.animation })
    }

    /// Everything besides the colours, with pictures looked for in `dir`.
    pub fn look(&self, dir: &std::path::Path) -> Look {
        let six = self.six().unwrap_or([DARK.bg, DARK.raised, DARK.text, DARK.sub, DARK.accent, DARK.link]);
        let pic = |name: &str| Some(dir.join(name)).filter(|p| valid_image_name(name) && p.exists());
        let l = &self.logo;
        let d = LogoLook::default();
        let word = |w: &str, default: &str| if w.trim().is_empty() { default.to_string() } else { w.trim().to_string() };
        let logo = LogoLook {
            gear: opt_hex(&l.gear).unwrap_or(d.gear),
            gear2: opt_hex(&l.gear2).or(opt_hex(&l.gear)).unwrap_or(d.gear2),
            center: opt_hex(&l.center).unwrap_or(d.center),
            play: opt_hex(&l.play).unwrap_or(d.play),
            picture: if l.image.is_empty() { None } else { pic(&l.image) },
            spin: l.spin,
            word1: word(&l.word1, &d.word1),
            word2: if l.word1.trim().is_empty() && l.word2.trim().is_empty() { d.word2 } else { l.word2.trim().to_string() },
            word1_color: opt_hex(&l.word1_color),
            word2_color: opt_hex(&l.word2_color),
        };
        let b = &self.background;
        let bg = match self.bg_kind() {
            "gradient" => BgLook::Gradient(opt_hex(&b.top).unwrap_or(six[0]), opt_hex(&b.bottom).unwrap_or(six[1])),
            "picture" => match pic(&b.image) {
                Some(p) => BgLook::Picture(p, b.dim.clamp(0.0, 0.9), six[0]),
                None => BgLook::Plain,
            },
            _ => BgLook::Plain,
        };
        Look { corners: self.corners.clamp(0.0, 2.0), size: self.size.clamp(0.85, 1.3), titles: opt_hex(&self.more_colors.titles), logo, bg }
    }

    /// Problems that stop the theme being saved or shared (empty = fine).
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let name = self.name.trim();
        if name.is_empty() {
            out.push("Give your theme a name (on the Details tab).".into());
        }
        if name.chars().count() > 40 || self.name.chars().any(char::is_control) {
            out.push("The name can be at most 40 characters, on one line.".into());
        }
        if THEMES.iter().any(|t| t.name.eq_ignore_ascii_case(name)) {
            out.push("That name is taken by a built-in theme.".into());
        }
        if self.author.chars().count() > 40 || self.author.chars().any(char::is_control) {
            out.push("\"Made by\" can be at most 40 characters, on one line.".into());
        }
        if self.description.chars().count() > 200 {
            out.push("The description can be at most 200 characters.".into());
        }
        if !["dark", "light", "animated"].contains(&self.style.as_str()) {
            out.push("The style must be dark or light.".into());
        }
        let kind = self.bg_kind();
        if !["solid", "gradient", "animation", "picture"].contains(&kind) {
            out.push(format!("Unknown background \"{kind}\"."));
        }
        if kind == "animation" {
            if !self.animation.is_empty() && !animation_names().contains(&self.animation.as_str()) {
                out.push(format!("Unknown moving background \"{}\".", self.animation));
            }
            if self.is_light() {
                out.push("Moving backgrounds are dark: use the Dark style with them.".into());
            }
        }
        if kind == "picture" && !valid_image_name(&self.background.image) {
            out.push("Pick a background picture (or another kind of background).".into());
        }
        if !(0.2..=0.9).contains(&self.background.dim) {
            out.push("The background darkening must be between 20% and 90%.".into());
        }
        if !(0.2..=1.0).contains(&self.background.panels) {
            out.push("Panel see-through must be between 0% and 80%.".into());
        }
        if !(0.0..=2.0).contains(&self.corners) {
            out.push("Corner roundness must be between 0% and 200%.".into());
        }
        if !(0.85..=1.3).contains(&self.size) {
            out.push("The size must be between 85% and 130%.".into());
        }
        let l = &self.logo;
        if !l.image.is_empty() && !valid_image_name(&l.image) {
            out.push("The logo picture's file name isn't right.".into());
        }
        for w in [&l.word1, &l.word2] {
            if w.chars().count() > 16 || w.chars().any(char::is_control) {
                out.push("The words beside the logo can be at most 16 characters each.".into());
            }
        }
        if bad_word(&format!("{}{}", l.word1, l.word2)) {
            out.push("The words beside the logo can't say YouTube or Google (RustyTube isn't theirs).".into());
        }
        let optional = [&l.gear, &l.gear2, &l.center, &l.play, &l.word1_color, &l.word2_color, &self.background.top, &self.background.bottom];
        if optional.iter().chain(self.more_colors.all().iter()).any(|s| !s.is_empty() && parse_hex(s).is_none()) {
            out.push("Every colour must look like #1a2b3c.".into());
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
                if self.is_light() && contrast(Color32::WHITE, s[0]) > contrast(Color32::BLACK, s[0]) {
                    out.push("A light theme needs a light background (or pick Dark).".into());
                }
                if !self.is_light() && contrast(Color32::BLACK, s[0]) > contrast(Color32::WHITE, s[0]) {
                    out.push("A dark theme needs a dark background (or pick Light).".into());
                }
                if kind == "gradient" {
                    let (top, bottom) = (opt_hex(&self.background.top).unwrap_or(s[0]), opt_hex(&self.background.bottom).unwrap_or(s[1]));
                    if contrast(s[2], top) < 3.0 || contrast(s[2], bottom) < 3.0 {
                        out.push("The text is hard to read on the gradient: make its colours darker (or lighter, in a light theme).".into());
                    }
                }
                if let Some(t) = opt_hex(&self.more_colors.titles) {
                    if contrast(t, s[0]) < 3.0 {
                        out.push("The video titles are hard to read on the background.".into());
                    }
                }
                let window = opt_hex(&self.more_colors.window).unwrap_or(s[1]);
                if contrast(s[2], window) < 4.5 {
                    out.push("The text is hard to read in pop-up windows.".into());
                }
            }
        }
        out.dedup();
        out
    }

    /// The pictures this theme uses: (field, file name).
    pub fn images(&self) -> Vec<(&'static str, String)> {
        let mut v = Vec::new();
        if !self.logo.image.is_empty() {
            v.push(("logo", self.logo.image.clone()));
        }
        if self.bg_kind() == "picture" && !self.background.image.is_empty() {
            v.push(("background", self.background.image.clone()));
        }
        v
    }

    fn set_image(&mut self, kind: &str, name: String) {
        if kind == "logo" { self.logo.image = name } else { self.background.image = name }
    }

    /// A copy without pictures it doesn't use (so they aren't saved or shared).
    pub fn tidy(&self) -> ThemeFile {
        let mut f = self.clone();
        if f.bg_kind() != "picture" {
            f.background.image.clear();
        }
        if f.bg_kind() != "gradient" {
            f.background.top.clear();
            f.background.bottom.clear();
        }
        if f.bg_kind() == "solid" {
            f.background.dim = default_dim();
            f.background.panels = default_panels();
        }
        if f.bg_kind() != "animation" {
            f.animation.clear();
        }
        if f.background.kind == "solid" {
            f.background.kind.clear();
        }
        f.name = f.name.trim().into();
        f.author = f.author.trim().into();
        f.description = f.description.trim().into();
        f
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

// ----- Pictures -----

/// Open a picture safely: at most 8192 pixels wide or high, and a sensible amount of memory.
pub fn decode_limited(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut lim = image::Limits::default();
    lim.max_image_width = Some(8192);
    lim.max_image_height = Some(8192);
    lim.max_alloc = Some(300 << 20);
    r.limits(lim);
    r.decode().map_err(|_| "That picture couldn't be opened (use a PNG, JPEG or WebP picture).".to_string())
}

/// Where the theme creator keeps pictures until you save.
pub fn drafts_dir() -> PathBuf {
    os::cache_base().join("rustytube").join("theme-drafts")
}

/// Make a picture you picked into a theme picture: the logo becomes a square PNG (at most
/// 256×256), the background a JPEG (at most 1920×1080). Returns its file name in drafts_dir().
pub fn prepare_picture(src: &std::path::Path, kind: &str) -> Result<String, String> {
    let len = std::fs::metadata(src).map_err(|e| e.to_string())?.len();
    if len > 50 << 20 {
        return Err("That picture is too big (over 50 MB).".into());
    }
    let img = decode_limited(&std::fs::read(src).map_err(|e| e.to_string())?)?;
    let dir = drafts_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let mut out = Vec::new();
    let name = if kind == "logo" {
        // Square: keep the middle.
        let side = img.width().min(img.height());
        let sq = img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side);
        let sq = if side > LOGO_PX { sq.resize_exact(LOGO_PX, LOGO_PX, image::imageops::FilterType::Lanczos3) } else { sq };
        sq.to_rgba8().write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).map_err(|e| e.to_string())?;
        format!("draft-{stamp}.logo.png")
    } else {
        let img = if img.width() > BG_W || img.height() > BG_H { img.resize(BG_W, BG_H, image::imageops::FilterType::Lanczos3) } else { img };
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&img.to_rgb8()).map_err(|e| e.to_string())?;
        format!("draft-{stamp}.background.jpg")
    };
    let limit = if kind == "logo" { MAX_LOGO } else { MAX_BACKGROUND };
    if out.len() > limit {
        return Err("That picture is still too big after shrinking it; try a simpler one.".into());
    }
    std::fs::write(dir.join(&name), out).map_err(|e| e.to_string())?;
    Ok(name)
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
    pub fn dir(&self) -> PathBuf {
        self.path.parent().map(PathBuf::from).unwrap_or_default()
    }
    pub fn look(&self) -> Look {
        self.file.look(&self.dir())
    }
    fn stem(&self) -> String {
        self.path.file_stem().unwrap_or_default().to_string_lossy().to_string()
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

/// What a theme looks like besides its colours (built-in themes: the normal look).
pub fn look_of(id: &str) -> Look {
    get(id).map_or_else(Look::default, |t| t.look())
}

/// A copy of a theme for the creator, with its pictures copied into drafts_dir().
pub fn to_draft(t: &CustomTheme) -> ThemeFile {
    let mut f = t.file.clone();
    f.normalize();
    let _ = std::fs::create_dir_all(drafts_dir());
    for (kind, name) in f.images() {
        let ext = name.rsplit('.').next().unwrap_or("png").to_string();
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let draft = format!("draft-{stamp}.{kind}.{ext}");
        if std::fs::copy(t.dir().join(&name), drafts_dir().join(&draft)).is_ok() {
            f.set_image(kind, draft);
        } else {
            f.set_image(kind, String::new());
        }
    }
    f
}

/// Delete a theme's pictures: <stem>.logo.* and <stem>.background.*, except `keep`.
fn remove_pictures(dir: &std::path::Path, stem: &str, keep: &[String]) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        let mine = n.strip_prefix(stem).and_then(|r| r.strip_prefix('.')).is_some_and(|r| r.starts_with("logo.") || r.starts_with("background."));
        if mine && !keep.contains(&n) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Save one of your themes. `old` = the file it was loaded from (when editing); pictures are
/// copied from `pictures` (the creator's drafts folder). Returns its id.
pub fn save(file: &ThemeFile, old: Option<&std::path::Path>, pictures: &std::path::Path) -> Result<String, String> {
    let dir = user_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let base = slug(&file.name);
    let mut path = dir.join(format!("{base}.json"));
    let mut n = 2;
    while path.exists() && Some(path.as_path()) != old {
        path = dir.join(format!("{base}-{n}.json"));
        n += 1;
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let mut f = file.tidy();
    let mut kept = Vec::new();
    for (kind, name) in f.images() {
        let ext = name.rsplit('.').next().unwrap_or("png").to_lowercase();
        let new_name = format!("{stem}.{kind}.{ext}");
        let (src, dst) = (pictures.join(&name), dir.join(&new_name));
        if src != dst {
            std::fs::copy(&src, &dst).map_err(|e| format!("couldn't copy the {kind} picture: {e}"))?;
        }
        f.set_image(kind, new_name.clone());
        kept.push(new_name);
    }
    std::fs::write(&path, f.to_json()).map_err(|e| e.to_string())?;
    remove_pictures(&dir, &stem, &kept);
    // Only ever remove your own old file (never a downloaded Community theme).
    if let Some(o) = old.filter(|o| *o != path && o.parent() == Some(dir.as_path())) {
        let _ = std::fs::remove_file(o);
        if let Some(s) = o.file_stem() {
            remove_pictures(&dir, &s.to_string_lossy(), &[]);
        }
    }
    load();
    Ok(format!("user:{stem}"))
}

pub fn delete(id: &str) {
    if let Some(t) = get(id).filter(|t| !t.community()) {
        let _ = std::fs::remove_file(&t.path);
        remove_pictures(&t.dir(), &t.stem(), &[]);
        load();
    }
}

// ----- Sharing on GitHub -----

pub enum Share {
    /// Open this GitHub page: the theme is filled in.
    Page(String),
    /// Themes with pictures: open GitHub's upload page and this folder, and drop the files in.
    Upload { page: String, folder: PathBuf, files: usize },
}

fn share_stem(file: &ThemeFile) -> String {
    let mut name = slug(&file.name);
    if !file.author.trim().is_empty() {
        name = format!("{name}-by-{}", slug(&file.author));
    }
    name
}

/// GitHub's "create a new file" page with the theme already filled in. For people who can't
/// change the repository, GitHub makes a copy (fork) and a pull request for them.
pub fn share_url(file: &ThemeFile) -> String {
    format!("https://github.com/{GITHUB_REPO}/new/main/themes?filename={}.json&value={}", url_encode(&share_stem(file)), url_encode(&file.tidy().to_json()))
}

pub fn share(t: &CustomTheme) -> Result<Share, String> {
    let file = t.file.tidy();
    if file.images().is_empty() {
        return Ok(Share::Page(share_url(&file)));
    }
    let stem = share_stem(&file);
    let folder = os::cache_base().join("rustytube").join("share").join(&stem);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let mut f = file.clone();
    for (kind, name) in file.images() {
        let ext = name.rsplit('.').next().unwrap_or("png").to_lowercase();
        let new_name = format!("{stem}.{kind}.{ext}");
        std::fs::copy(t.dir().join(&name), folder.join(&new_name)).map_err(|e| e.to_string())?;
        f.set_image(kind, new_name);
    }
    std::fs::write(folder.join(format!("{stem}.json")), f.to_json()).map_err(|e| e.to_string())?;
    Ok(Share::Upload { page: format!("https://github.com/{GITHUB_REPO}/upload/main/themes"), folder, files: f.images().len() + 1 })
}

// ----- Community themes -----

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
    let files: HashMap<String, &serde_json::Value> = list
        .iter()
        .filter(|i| i["type"] == "file")
        .filter_map(|i| Some((i["name"].as_str()?.to_string(), i)))
        // Only plain file names, so nothing can be written outside the folder.
        .filter(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !n.starts_with('.'))
        .collect();
    let dir = community_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Which version (git sha) of each file we have, so unchanged ones aren't downloaded again.
    let index_path = dir.join("index.txt");
    let index = std::fs::read_to_string(&index_path).unwrap_or_default();
    let mut have: HashMap<String, String> = index.lines().filter_map(|l| l.split_once(' ')).map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let mut keep: HashSet<String> = HashSet::new();
    // Download one file (if it changed) and return its bytes; None if it's missing or too big.
    let mut get_file = |name: &str, limit: usize| -> Option<Vec<u8>> {
        let item = files.get(name)?;
        let (sha, url) = (item["sha"].as_str()?, item["download_url"].as_str()?);
        if item["size"].as_u64().unwrap_or(u64::MAX) as usize > limit || !url.starts_with("https://raw.githubusercontent.com/") {
            return None;
        }
        let path = dir.join(name);
        if have.get(name).is_some_and(|s| s == sha) {
            if let Ok(b) = std::fs::read(&path) {
                return Some(b);
            }
        }
        let resp = ureq::get(url).timeout(Duration::from_secs(30)).call().ok()?;
        let mut body = Vec::new();
        resp.into_reader().take(limit as u64 + 1).read_to_end(&mut body).ok()?;
        if body.len() > limit {
            return None;
        }
        std::fs::write(&path, &body).ok()?;
        have.insert(name.to_string(), sha.to_string());
        Some(body)
    };
    let mut names: Vec<&String> = files.keys().filter(|n| n.ends_with(".json")).collect();
    names.sort();
    let mut count = 0;
    for name in names.into_iter().take(MAX_COMMUNITY) {
        let Some(body) = get_file(name, MAX_FILE) else { continue };
        let Ok(file) = serde_json::from_slice::<ThemeFile>(&body) else { continue };
        if !file.problems().is_empty() {
            continue;
        }
        // Its pictures must be there, small enough, and real pictures.
        let mut ok = true;
        let mut pics = Vec::new();
        for (kind, pic) in file.images() {
            let limit = if kind == "logo" { MAX_LOGO } else { MAX_BACKGROUND };
            match get_file(&pic, limit).map(|b| decode_limited(&b)) {
                Some(Ok(img)) if img.width() <= BG_W.max(LOGO_PX) && img.height() <= BG_H.max(LOGO_PX) => pics.push(pic),
                _ => ok = false,
            }
        }
        if ok {
            keep.insert(name.clone());
            keep.extend(pics);
            count += 1;
        }
    }
    // Themes removed from GitHub go away here too.
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if n != "index.txt" && !keep.contains(&n) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    have.retain(|k, _| keep.contains(k));
    let _ = std::fs::write(&index_path, have.iter().map(|(a, b)| format!("{a} {b}\n")).collect::<String>());
    load();
    Ok(count)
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
        // A simple theme stays a simple file: no empty extra sections.
        assert!(!t.to_json().contains("logo") && !t.to_json().contains("corners"));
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
        let mut t = sample();
        (t.logo.word1, t.logo.word2) = ("You".into(), "Tube".into());
        assert!(t.problems().iter().any(|p| p.contains("YouTube")));
        let mut t = sample();
        t.logo.image = "../../etc/passwd".into();
        assert!(!t.problems().is_empty());
        let mut t = sample();
        t.background.kind = "gradient".into();
        t.background.top = "#ffffff".into();
        assert!(t.problems().iter().any(|p| p.contains("gradient")));
        let mut t = sample();
        t.size = 3.0;
        assert!(!t.problems().is_empty());
    }

    #[test]
    fn old_animated_themes_still_work() {
        let t: ThemeFile = serde_json::from_str(include_str!("../themes/neon-arcade-by-rustytube.json")).unwrap();
        assert!(t.anim() == Anim::Synthwave);
        assert!(t.palette().panel.a() < 255, "see-through panels");
        let mut n = t.clone();
        n.normalize();
        assert_eq!((n.style.as_str(), n.bg_kind()), ("dark", "animation"));
        assert!(n.anim() == Anim::Synthwave && n.palette() == t.palette());
        assert!(sample().anim() == Anim::None);
    }

    #[test]
    fn extras_change_the_look() {
        let mut t = sample();
        t.more_colors.titles = "#ffd0e0".into();
        t.more_colors.window = "#3a2433".into();
        (t.logo.gear, t.logo.word1, t.logo.word2) = ("#ff00aa".into(), "Cherry".into(), "Tube".into());
        t.corners = 0.0;
        t.size = 1.1;
        t.background.kind = "gradient".into();
        (t.background.top, t.background.bottom) = ("#2a1020".into(), "#100810".into());
        assert!(t.problems().is_empty(), "{:?}", t.problems());
        let look = t.look(std::path::Path::new("/nowhere"));
        assert_eq!(look.titles, Some(rgb(255, 208, 224)));
        assert_eq!((look.logo.gear, look.logo.gear2), (rgb(255, 0, 170), rgb(255, 0, 170)));
        assert_eq!((look.logo.word1.as_str(), look.logo.word2.as_str()), ("Cherry", "Tube"));
        assert_eq!((look.corners, look.size), (0.0, 1.1));
        assert_eq!(look.bg, BgLook::Gradient(rgb(42, 16, 32), rgb(16, 8, 16)));
        assert_eq!(t.palette().window, rgb(58, 36, 51));
        let back: ThemeFile = serde_json::from_str(&t.to_json()).unwrap();
        assert_eq!(back, t);
    }

    #[test]
    fn file_names() {
        assert_eq!(slug("Cherry Blossom!"), "cherry-blossom");
        assert_eq!(slug("  ../../etc  "), "etc");
        assert_eq!(slug("日本"), "theme");
        assert!(valid_image_name("cherry-blossom.logo.png") && valid_image_name("a_b.background.jpg"));
        assert!(!valid_image_name("../x.logo.png") && !valid_image_name("x.icon.png") && !valid_image_name("x.logo.exe") && !valid_image_name("X.logo.png"));
        let mut t = sample();
        t.author = "Some One".into();
        let url = share_url(&t);
        assert!(url.starts_with("https://github.com/NightWeb117/RustyTube/new/main/themes?filename=cherry-blossom-by-some-one.json&value=%7B"));
    }

    #[test]
    fn save_edit_delete_share_and_desktop_shortcut() {
        // Everything goes into a throwaway home folder.
        let tmp = std::env::temp_dir().join(format!("rustytube-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::env::set_var("HOME", &tmp);
        std::env::set_var("XDG_DATA_HOME", tmp.join("data"));
        std::env::set_var("XDG_CACHE_HOME", tmp.join("cache"));
        std::env::set_var("XDG_CONFIG_HOME", tmp.join("config"));
        let drafts = drafts_dir();

        let t = sample();
        let id = save(&t, None, &drafts).unwrap();
        assert_eq!(id, "user:cherry-blossom");
        let id2 = save(&t, None, &drafts).unwrap();
        assert_eq!(id2, "user:cherry-blossom-2", "a second theme with the same name gets its own file");
        assert_eq!(get(&id).unwrap().file, t);
        assert!(theme_palette(&id) == t.palette());

        // Pictures: a big photo becomes a 256×256 logo and a ≤1920×1080 background.
        let photo = tmp.join("photo.png");
        image::RgbImage::from_fn(3000, 2000, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 90])).save(&photo).unwrap();
        let logo = prepare_picture(&photo, "logo").unwrap();
        let bg = prepare_picture(&photo, "background").unwrap();
        assert_eq!(image::image_dimensions(drafts.join(&logo)).unwrap(), (256, 256));
        assert_eq!(image::image_dimensions(drafts.join(&bg)).unwrap(), (1620, 1080));
        std::fs::write(tmp.join("not-a-picture.png"), b"hello").unwrap();
        assert!(prepare_picture(&tmp.join("not-a-picture.png"), "logo").is_err());

        let mut p = t.clone();
        p.logo.image = logo;
        p.background.kind = "picture".into();
        p.background.image = bg;
        assert!(p.problems().is_empty(), "{:?}", p.problems());
        let old = get(&id).unwrap().path;
        let pid = save(&p, Some(&old), &drafts).unwrap();
        assert_eq!(pid, "user:cherry-blossom");
        let saved = get(&pid).unwrap();
        assert_eq!(saved.file.logo.image, "cherry-blossom.logo.png");
        assert_eq!(saved.file.background.image, "cherry-blossom.background.jpg");
        assert!(matches!(saved.look().bg, BgLook::Picture(..)) && saved.look().logo.picture.is_some());

        // Renaming while editing moves the pictures too.
        let mut renamed = to_draft(&saved);
        renamed.name = "Plum".into();
        let id3 = save(&renamed, Some(&saved.path), &drafts).unwrap();
        assert_eq!(id3, "user:plum");
        assert!(!saved.path.exists() && !user_dir().join("cherry-blossom.logo.png").exists());
        assert!(user_dir().join("plum.logo.png").exists() && user_dir().join("plum.background.jpg").exists());

        // Sharing a theme with pictures makes a folder with all three files, named for GitHub.
        match share(&get(&id3).unwrap()).unwrap() {
            Share::Upload { folder, files, page } => {
                assert_eq!(files, 3);
                assert!(page.ends_with("/upload/main/themes"));
                // Named "<name>-by-<maker>" so different people's themes don't clash on GitHub.
                let json: ThemeFile = serde_json::from_str(&std::fs::read_to_string(folder.join("plum-by-rustytube.json")).unwrap()).unwrap();
                assert_eq!(json.logo.image, "plum-by-rustytube.logo.png");
                assert!(folder.join("plum-by-rustytube.logo.png").exists() && folder.join("plum-by-rustytube.background.jpg").exists());
            }
            Share::Page(_) => panic!("a theme with pictures needs the upload page"),
        }
        assert!(matches!(share(&get(&id2).unwrap()).unwrap(), Share::Page(_)));

        delete(&id3);
        delete(&id2);
        assert!(all().is_empty());
        assert_eq!(std::fs::read_dir(user_dir()).unwrap().count(), 0, "deleting removes the pictures too");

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
