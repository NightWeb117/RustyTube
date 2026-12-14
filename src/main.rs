// Windows: start without a black console window behind the app.
#![cfg_attr(windows, windows_subsystem = "windows")]
// RustyTube: a lightweight YouTube client.
//
// How it works:
// - `yt-dlp` fetches search results, channel videos and shorts (no account or API key).
// - mpv (as a library, libmpv) plays videos inside the window, decoding on the
//   graphics card when it can (see player.rs).
// - Thumbnails are downloaded by a few small background threads, shrunk, and kept
//   in a small cache that forgets the oldest ones.
// - Not signed in: "For You" is built from what you watch/search in this app, stored
//   on your computer at ~/.local/share/rustytube/history.json.
// - Signed in: yt-dlp borrows the YouTube login from your web browser (no password is
//   ever typed into RustyTube) to show your recommendations, subscriptions, etc.
// - The window only redraws when something changes, so it uses ~0% CPU when idle.

use eframe::egui::{
    self, text::LayoutJob, Align, Align2, Color32, ColorImage, CornerRadius, FontId, Layout,
    Margin, Rect, RichText, Sense, TextFormat, TextStyle, TextureHandle, TextureId, Vec2,
};
mod player;

use player::{NativeDisplay, Player};
mod os;
mod usertheme;
mod update;
#[cfg(target_os = "android")]
mod android;
mod link;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::atomic::{AtomicBool, Ordering, AtomicU64};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// ---------- Themes ----------
//
// Every colour on screen comes from the current palette, `tc()`. Switching theme blends
// smoothly from the old palette to the new one. Animated themes paint a moving background
// behind see-through panels; they redraw at most 24 times a second, and stop while
// RustyTube isn't the active window.

#[derive(Clone, Copy, PartialEq)]
struct Palette {
    bg: Color32,     // page background (solid)
    panel: Color32,  // panel fill (see-through for animated themes)
    window: Color32, // pop-up windows and the mini player (always solid)
    raised: Color32, // cards, boxes, buttons
    hover: Color32,
    text: Color32,
    sub: Color32, // grey text
    accent: Color32,
    link: Color32,
    error: Color32,
    field: Color32, // text box background
    border: Color32,
    button_hover: Color32,
    button_active: Color32,
    light: bool,
}

thread_local! {
    static PAL: std::cell::Cell<Palette> = const { std::cell::Cell::new(DARK) };
    /// The classic theme: nearly square corners and blue video titles, like YouTube's early years.
    static CLASSIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Corner roundness from the theme (1 = normal, 0 = square, 2 = very round).
    static CORNERS: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
    /// The colour of video titles, if the theme picks one.
    static TITLES: std::cell::Cell<Option<Color32>> = const { std::cell::Cell::new(None) };
}

fn classic() -> bool {
    CLASSIC.with(|c| c.get())
}

/// Rounded corners (nearly square in the classic theme).
fn rr(n: u8) -> CornerRadius {
    CornerRadius::same(corner(n))
}

fn rr4(nw: u8, ne: u8, sw: u8, se: u8) -> CornerRadius {
    CornerRadius { nw: corner(nw), ne: corner(ne), sw: corner(sw), se: corner(se) }
}

fn corner(n: u8) -> u8 {
    if classic() {
        return n.min(3);
    }
    let k = CORNERS.with(|c| c.get());
    if k == 1.0 { n } else { (n as f32 * k).round().clamp(0.0, 40.0) as u8 }
}

/// The colour for video titles.
fn title_color() -> Color32 {
    if classic() { tc().link } else { TITLES.with(|t| t.get()).unwrap_or(tc().text) }
}

/// The current colours.
fn tc() -> Palette {
    PAL.with(|p| p.get())
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// Mix two colours (t = 0 → a, 1 → b).
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

const DARK: Palette = Palette {
    bg: rgb(15, 15, 15),
    panel: rgb(15, 15, 15),
    window: rgb(39, 39, 39),
    raised: rgb(39, 39, 39),
    hover: rgb(33, 33, 33),
    text: rgb(241, 241, 241),
    sub: rgb(170, 170, 170),
    accent: rgb(230, 33, 23),
    link: rgb(62, 166, 255),
    error: rgb(255, 120, 120),
    field: rgb(18, 18, 18),
    border: rgb(48, 48, 48),
    button_hover: rgb(63, 63, 63),
    button_active: rgb(80, 80, 80),
    light: false,
};

/// A dark palette from a few base colours.
fn dark(bg: Color32, raised: Color32, text: Color32, sub: Color32, accent: Color32, link: Color32) -> Palette {
    Palette {
        bg,
        panel: bg,
        window: raised,
        raised,
        hover: mix(bg, raised, 0.6),
        text,
        sub,
        accent,
        link,
        error: rgb(255, 120, 120),
        field: mix(bg, Color32::BLACK, 0.25),
        border: mix(raised, text, 0.08),
        button_hover: mix(raised, text, 0.12),
        button_active: mix(raised, text, 0.22),
        light: false,
    }
}

/// A light palette from a few base colours.
fn light(bg: Color32, raised: Color32, text: Color32, sub: Color32, accent: Color32, link: Color32) -> Palette {
    Palette {
        bg,
        panel: bg,
        window: mix(raised, Color32::WHITE, 0.5),
        raised,
        hover: mix(bg, text, 0.06),
        text,
        sub,
        accent,
        link,
        error: rgb(200, 30, 30),
        field: mix(bg, Color32::WHITE, 0.6),
        border: mix(bg, text, 0.18),
        button_hover: mix(raised, text, 0.08),
        button_active: mix(raised, text, 0.16),
        light: true,
    }
}

/// An animated theme: dark, with see-through panels and cards over the moving background.
fn animated(bg: Color32, raised: Color32, text: Color32, sub: Color32, accent: Color32, link: Color32) -> Palette {
    let mut p = dark(bg, raised, text, sub, accent, link);
    p.panel = bg.gamma_multiply(0.5); // half see-through: the background shows, text stays readable
    p.raised = raised.gamma_multiply(0.82);
    p.hover = mix(bg, raised, 0.8).gamma_multiply(0.7);
    p.window = raised;
    p
}

#[derive(Clone, Copy, PartialEq)]
enum Anim {
    None,
    Aurora,
    Synthwave,
    Embers,
    Stars,
    Containment,
    DigitalRain,
    Ocean,
    Snow,
    Lava,
    Storm,
}

#[derive(Clone, Copy, PartialEq)]
enum ThemeGroup {
    Basic,
    Linux,
    Animated,
    Retro,
}

struct ThemeInfo {
    name: &'static str,
    group: ThemeGroup,
    anim: Anim,
}

const THEMES: &[ThemeInfo] = &[
    ThemeInfo { name: "Dark", group: ThemeGroup::Basic, anim: Anim::None },
    ThemeInfo { name: "Light", group: ThemeGroup::Basic, anim: Anim::None },
    ThemeInfo { name: "Follow system (KDE)", group: ThemeGroup::Basic, anim: Anim::None },
    ThemeInfo { name: "Breeze Dark", group: ThemeGroup::Linux, anim: Anim::None },
    ThemeInfo { name: "Breeze Light", group: ThemeGroup::Linux, anim: Anim::None },
    ThemeInfo { name: "CachyOS", group: ThemeGroup::Linux, anim: Anim::None },
    ThemeInfo { name: "Arch", group: ThemeGroup::Linux, anim: Anim::None },
    ThemeInfo { name: "Adwaita Dark", group: ThemeGroup::Linux, anim: Anim::None },
    ThemeInfo { name: "Catppuccin Mocha", group: ThemeGroup::Linux, anim: Anim::None },
    ThemeInfo { name: "Catppuccin Latte", group: ThemeGroup::Linux, anim: Anim::None },
    ThemeInfo { name: "Nord", group: ThemeGroup::Linux, anim: Anim::None },
    ThemeInfo { name: "Dracula", group: ThemeGroup::Linux, anim: Anim::None },
    ThemeInfo { name: "Gruvbox", group: ThemeGroup::Linux, anim: Anim::None },
    ThemeInfo { name: "Tokyo Night", group: ThemeGroup::Linux, anim: Anim::None },
    ThemeInfo { name: "Solarized Dark", group: ThemeGroup::Linux, anim: Anim::None },
    ThemeInfo { name: "Solarized Light", group: ThemeGroup::Linux, anim: Anim::None },
    ThemeInfo { name: "Aurora", group: ThemeGroup::Animated, anim: Anim::Aurora },
    ThemeInfo { name: "Synthwave", group: ThemeGroup::Animated, anim: Anim::Synthwave },
    ThemeInfo { name: "Rusty Embers", group: ThemeGroup::Animated, anim: Anim::Embers },
    ThemeInfo { name: "Starry Night", group: ThemeGroup::Animated, anim: Anim::Stars },
    ThemeInfo { name: "SCP Containment", group: ThemeGroup::Animated, anim: Anim::Containment },
    ThemeInfo { name: "Digital Rain", group: ThemeGroup::Animated, anim: Anim::DigitalRain },
    ThemeInfo { name: "Ocean Deep", group: ThemeGroup::Animated, anim: Anim::Ocean },
    ThemeInfo { name: "Snowfall", group: ThemeGroup::Animated, anim: Anim::Snow },
    ThemeInfo { name: "Lava Lamp", group: ThemeGroup::Animated, anim: Anim::Lava },
    ThemeInfo { name: "Thunderstorm", group: ThemeGroup::Animated, anim: Anim::Storm },
    ThemeInfo { name: "Classic YouTube", group: ThemeGroup::Retro, anim: Anim::None },
];

fn theme_anim(name: &str) -> Anim {
    if let Some(t) = usertheme::get(name) {
        return t.file.anim();
    }
    THEMES.iter().find(|t| t.name == name).map_or(Anim::None, |t| t.anim)
}

/// The colours for a theme by name.
fn theme_palette(name: &str) -> Palette {
    if let Some(t) = usertheme::get(name) {
        return t.file.palette();
    }
    match name {
        // Light grey page, white boxes, dark grey text, blue titles and the old darker red.
        "Classic YouTube" => Palette {
            bg: rgb(241, 241, 241),
            panel: rgb(241, 241, 241),
            window: rgb(255, 255, 255),
            raised: rgb(250, 250, 250),
            hover: rgb(230, 230, 230),
            text: rgb(51, 51, 51),
            sub: rgb(118, 118, 118),
            accent: rgb(204, 24, 30),
            link: rgb(22, 122, 198),
            error: rgb(200, 30, 30),
            field: rgb(255, 255, 255),
            border: rgb(211, 211, 211),
            button_hover: rgb(235, 235, 235),
            button_active: rgb(214, 214, 214),
            light: true,
        },
        "Light" => Palette {
            bg: rgb(255, 255, 255),
            panel: rgb(255, 255, 255),
            window: rgb(255, 255, 255),
            raised: rgb(242, 242, 242),
            hover: rgb(242, 242, 242),
            text: rgb(15, 15, 15),
            sub: rgb(96, 96, 96),
            accent: rgb(230, 33, 23),
            link: rgb(6, 95, 212),
            error: rgb(200, 30, 30),
            field: rgb(255, 255, 255),
            border: rgb(211, 211, 211),
            button_hover: rgb(229, 229, 229),
            button_active: rgb(210, 210, 210),
            light: true,
        },
        "Follow system (KDE)" => kde_palette().unwrap_or(DARK),
        "Breeze Dark" => {
            let mut p = dark(rgb(32, 35, 38), rgb(41, 44, 48), rgb(252, 252, 252), rgb(161, 169, 177), rgb(61, 174, 233), rgb(29, 153, 243));
            p.field = rgb(20, 22, 24);
            p
        }
        "Breeze Light" => light(rgb(239, 240, 241), rgb(252, 252, 252), rgb(35, 38, 41), rgb(112, 125, 138), rgb(61, 174, 233), rgb(41, 128, 185)),
        "CachyOS" => dark(rgb(16, 20, 22), rgb(28, 36, 38), rgb(228, 240, 238), rgb(140, 162, 160), rgb(0, 190, 170), rgb(90, 210, 200)),
        "Arch" => dark(rgb(20, 24, 30), rgb(32, 38, 46), rgb(235, 240, 245), rgb(150, 160, 175), rgb(23, 147, 209), rgb(90, 180, 230)),
        "Adwaita Dark" => dark(rgb(34, 34, 38), rgb(48, 48, 52), rgb(255, 255, 255), rgb(154, 154, 160), rgb(53, 132, 228), rgb(120, 174, 237)),
        "Catppuccin Mocha" => {
            let mut p = dark(rgb(30, 30, 46), rgb(49, 50, 68), rgb(205, 214, 244), rgb(166, 173, 200), rgb(203, 166, 247), rgb(137, 180, 250));
            p.field = rgb(17, 17, 27);
            p.error = rgb(243, 139, 168);
            p
        }
        "Catppuccin Latte" => {
            let mut p = light(rgb(239, 241, 245), rgb(230, 233, 239), rgb(76, 79, 105), rgb(108, 111, 133), rgb(136, 57, 239), rgb(30, 102, 245));
            p.error = rgb(210, 15, 57);
            p
        }
        "Nord" => dark(rgb(46, 52, 64), rgb(59, 66, 82), rgb(236, 239, 244), rgb(170, 180, 198), rgb(136, 192, 208), rgb(129, 161, 193)),
        "Dracula" => dark(rgb(40, 42, 54), rgb(56, 59, 78), rgb(248, 248, 242), rgb(150, 160, 205), rgb(255, 121, 198), rgb(139, 233, 253)),
        "Gruvbox" => dark(rgb(40, 40, 40), rgb(60, 56, 54), rgb(235, 219, 178), rgb(168, 153, 132), rgb(254, 128, 25), rgb(131, 165, 152)),
        "Tokyo Night" => dark(rgb(26, 27, 38), rgb(36, 40, 59), rgb(192, 202, 245), rgb(130, 140, 180), rgb(187, 154, 247), rgb(122, 162, 247)),
        "Solarized Dark" => dark(rgb(0, 43, 54), rgb(7, 54, 66), rgb(238, 232, 213), rgb(131, 148, 150), rgb(203, 75, 22), rgb(38, 139, 210)),
        "Solarized Light" => light(rgb(253, 246, 227), rgb(238, 232, 213), rgb(7, 54, 66), rgb(101, 123, 131), rgb(203, 75, 22), rgb(38, 139, 210)),
        "Aurora" => animated(rgb(8, 12, 22), rgb(26, 32, 48), rgb(235, 242, 250), rgb(160, 178, 200), rgb(80, 230, 175), rgb(120, 200, 255)),
        "Synthwave" => animated(rgb(18, 6, 34), rgb(44, 18, 70), rgb(255, 236, 255), rgb(205, 165, 225), rgb(255, 60, 170), rgb(60, 230, 255)),
        "Rusty Embers" => animated(rgb(16, 9, 7), rgb(46, 27, 21), rgb(250, 236, 226), rgb(205, 165, 145), rgb(247, 118, 32), rgb(255, 170, 80)),
        "Starry Night" => animated(rgb(5, 7, 18), rgb(26, 30, 54), rgb(235, 238, 255), rgb(160, 168, 205), rgb(255, 205, 90), rgb(130, 170, 255)),
        "SCP Containment" => animated(rgb(12, 13, 14), rgb(36, 38, 40), rgb(230, 232, 228), rgb(152, 158, 152), rgb(205, 35, 35), rgb(235, 182, 40)),
        "Digital Rain" => animated(rgb(2, 8, 4), rgb(14, 32, 19), rgb(210, 255, 220), rgb(115, 175, 130), rgb(60, 230, 110), rgb(130, 255, 175)),
        "Ocean Deep" => animated(rgb(4, 18, 32), rgb(16, 46, 68), rgb(226, 243, 250), rgb(142, 182, 202), rgb(40, 205, 230), rgb(110, 212, 255)),
        "Snowfall" => animated(rgb(10, 16, 34), rgb(32, 42, 68), rgb(240, 245, 255), rgb(166, 180, 208), rgb(150, 200, 255), rgb(185, 218, 255)),
        "Lava Lamp" => animated(rgb(24, 6, 20), rgb(54, 20, 42), rgb(255, 238, 232), rgb(216, 168, 172), rgb(255, 92, 60), rgb(255, 172, 92)),
        "Thunderstorm" => animated(rgb(12, 14, 20), rgb(34, 38, 48), rgb(232, 236, 244), rgb(152, 160, 178), rgb(150, 172, 255), rgb(172, 202, 255)),
        _ => DARK,
    }
}

/// Your KDE colour scheme (from ~/.config/kdeglobals), if there is one.
fn kde_palette() -> Option<Palette> {
    let home = std::env::var("HOME").ok()?;
    let text = std::fs::read_to_string(PathBuf::from(home).join(".config/kdeglobals")).ok()?;
    let mut section = "";
    let mut get = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line;
        } else if let Some((k, v)) = line.split_once('=') {
            let parts: Vec<u8> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if parts.len() >= 3 {
                get.insert(format!("{section}{k}"), rgb(parts[0], parts[1], parts[2]));
            }
        }
    }
    let col = |s: &str, k: &str| get.get(&format!("[Colors:{s}]{k}")).copied();
    let bg = col("Window", "BackgroundNormal")?;
    let text = col("Window", "ForegroundNormal")?;
    let raised = col("Button", "BackgroundNormal").unwrap_or(bg);
    let sub = col("Window", "ForegroundInactive").unwrap_or(mix(text, bg, 0.4));
    let accent = col("Selection", "BackgroundNormal").unwrap_or(rgb(61, 174, 233));
    let link = col("View", "ForegroundLink").unwrap_or(accent);
    let is_light = (bg.r() as u32 + bg.g() as u32 + bg.b() as u32) > 384;
    let mut p = if is_light { light(bg, raised, text, sub, accent, link) } else { dark(bg, raised, text, sub, accent, link) };
    if let Some(f) = col("View", "BackgroundNormal") {
        p.field = f;
    }
    Some(p)
}

/// Blend two palettes (for the smooth switch between themes).
fn lerp_palette(a: &Palette, b: &Palette, t: f32) -> Palette {
    Palette {
        bg: mix(a.bg, b.bg, t),
        panel: mix(a.panel, b.panel, t),
        window: mix(a.window, b.window, t),
        raised: mix(a.raised, b.raised, t),
        hover: mix(a.hover, b.hover, t),
        text: mix(a.text, b.text, t),
        sub: mix(a.sub, b.sub, t),
        accent: mix(a.accent, b.accent, t),
        link: mix(a.link, b.link, t),
        error: mix(a.error, b.error, t),
        field: mix(a.field, b.field, t),
        border: mix(a.border, b.border, t),
        button_hover: mix(a.button_hover, b.button_hover, t),
        button_active: mix(a.button_active, b.button_active, t),
        light: if t < 0.5 { a.light } else { b.light },
    }
}

// ----- Animated backgrounds -----

/// A repeatable random number in 0..1 for (i, k).
fn hash01(i: u32, k: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ k.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    (x & 0xFF_FFFF) as f32 / 0xFF_FFFF as f32
}

/// A soft round glow: `color` in the middle fading to nothing at `radius`.
fn glow(mesh: &mut egui::Mesh, center: egui::Pos2, radius: f32, color: Color32) {
    let base = mesh.vertices.len() as u32;
    mesh.colored_vertex(center, color);
    let n = 40;
    for i in 0..=n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        mesh.colored_vertex(center + Vec2::new(a.cos(), a.sin()) * radius, Color32::TRANSPARENT);
    }
    for i in 0..n {
        mesh.add_triangle(base, base + 1 + i, base + 2 + i);
    }
}

/// A rectangle fading from `top` to `bottom` colour.
fn vgradient(mesh: &mut egui::Mesh, r: Rect, top: Color32, bottom: Color32) {
    let base = mesh.vertices.len() as u32;
    mesh.colored_vertex(r.left_top(), top);
    mesh.colored_vertex(r.right_top(), top);
    mesh.colored_vertex(r.right_bottom(), bottom);
    mesh.colored_vertex(r.left_bottom(), bottom);
    mesh.add_triangle(base, base + 1, base + 2);
    mesh.add_triangle(base, base + 2, base + 3);
}

fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Paint an animated background over the whole window (behind everything else).
/// Load a theme picture (logo or background) as a texture, safely.
fn load_picture(ctx: &egui::Context, path: &std::path::Path, name: &str) -> Option<egui::TextureHandle> {
    let img = usertheme::decode_limited(&std::fs::read(path).ok()?).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(ctx.load_texture(name, ColorImage::from_rgba_unmultiplied(size, img.as_raw()), egui::TextureOptions::LINEAR))
}

/// A theme's gradient or picture behind everything.
fn paint_theme_background(ctx: &egui::Context, bg: &usertheme::BgLook, picture: Option<&egui::TextureHandle>) {
    let screen = ctx.screen_rect();
    let painter = ctx.layer_painter(egui::LayerId::background());
    match bg {
        usertheme::BgLook::Plain => {}
        usertheme::BgLook::Gradient(top, bottom) => {
            let mut mesh = egui::Mesh::default();
            vgradient(&mut mesh, screen, *top, *bottom);
            painter.add(egui::Shape::mesh(mesh));
        }
        usertheme::BgLook::Picture(_, dim, toward) => {
            painter.rect_filled(screen, 0.0, *toward);
            if let Some(tex) = picture {
                // Fill the window, cutting off the edges that don't fit (like a wallpaper).
                let (iw, ih) = (tex.size()[0] as f32, tex.size()[1] as f32);
                let (sw, sh) = (screen.width(), screen.height());
                let scale = (sw / iw).max(sh / ih);
                let (uw, uh) = (sw / (iw * scale), sh / (ih * scale));
                let uv = Rect::from_min_size(egui::pos2((1.0 - uw) / 2.0, (1.0 - uh) / 2.0), Vec2::new(uw, uh));
                painter.image(tex.id(), screen, uv, Color32::WHITE);
            }
            painter.rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(toward.r(), toward.g(), toward.b(), (dim * 255.0) as u8));
        }
    }
}

fn paint_background(ctx: &egui::Context, anim: Anim, t: f64, strength: f32) {
    if anim == Anim::None || strength <= 0.0 {
        return;
    }
    let screen = ctx.screen_rect();
    let painter = ctx.layer_painter(egui::LayerId::background());
    let (w, h) = (screen.width(), screen.height());
    let tf = t as f32;
    let mut mesh = egui::Mesh::default();
    let fade = |c: Color32| c.gamma_multiply(strength);
    match anim {
        Anim::None => {}
        Anim::Aurora => {
            vgradient(&mut mesh, screen, fade(rgb(6, 10, 22)), fade(rgb(10, 18, 30)));
            let colors = [rgba(60, 230, 170, 90), rgba(70, 120, 255, 80), rgba(170, 90, 255, 70), rgba(40, 200, 230, 75)];
            for (i, col) in colors.iter().enumerate() {
                let f = i as f32;
                let x = w * (0.15 + 0.7 * (0.5 + 0.5 * (tf * 0.045 * (f + 1.0) + f * 1.7).sin()));
                let y = h * (0.2 + 0.6 * (0.5 + 0.5 * (tf * 0.035 * (f + 2.0) + f).cos()));
                let r = w.max(h) * (0.38 + 0.08 * (tf * 0.06 + f).sin());
                glow(&mut mesh, egui::pos2(x, y), r, fade(*col));
            }
            painter.add(egui::Shape::mesh(mesh));
        }
        Anim::Synthwave => {
            let horizon = h * 0.58;
            vgradient(&mut mesh, Rect::from_min_max(screen.min, egui::pos2(w, horizon)), fade(rgb(18, 6, 36)), fade(rgb(92, 22, 96)));
            vgradient(&mut mesh, Rect::from_min_max(egui::pos2(0.0, horizon), screen.max), fade(rgb(30, 6, 44)), fade(rgb(12, 4, 24)));
            // Sun: a glowing disc with stripes sliding down.
            let sun_r = h * 0.2;
            let sun_c = egui::pos2(w * 0.5, horizon - sun_r * 0.35);
            glow(&mut mesh, sun_c, sun_r * 2.2, fade(rgba(255, 60, 150, 70)));
            painter.add(egui::Shape::mesh(mesh));
            let top_col = fade(rgb(255, 214, 90));
            let bot_col = fade(rgb(255, 60, 150));
            let rows = 40;
            for i in 0..rows {
                let y0 = sun_c.y - sun_r + 2.0 * sun_r * i as f32 / rows as f32;
                let y1 = y0 + 2.0 * sun_r / rows as f32 + 0.5;
                if y0 > horizon {
                    break;
                }
                let rel = (y0 - (sun_c.y - sun_r)) / (2.0 * sun_r);
                // Gaps in the lower half, moving down.
                let phase = ((y0 - sun_c.y) / (sun_r * 0.16) - tf * 0.8).rem_euclid(1.0);
                if rel > 0.5 && phase < 0.25 + (rel - 0.5) * 0.8 {
                    continue;
                }
                let dy = ((y0 + y1) / 2.0 - sun_c.y).abs().min(sun_r);
                let half = (sun_r * sun_r - dy * dy).sqrt();
                painter.rect_filled(Rect::from_min_max(egui::pos2(sun_c.x - half, y0), egui::pos2(sun_c.x + half, y1.min(horizon))), 0.0, mix(top_col, bot_col, rel));
            }
            // Grid floor rushing towards you.
            let line = |a: egui::Pos2, b: egui::Pos2, alpha: f32| {
                painter.line_segment([a, b], egui::Stroke::new(1.5_f32, fade(rgba(255, 70, 200, (alpha * 200.0) as u8))));
            };
            let depth = h - horizon;
            for i in 0..14 {
                let z = (i as f32 + 1.0 - (tf * 0.6).rem_euclid(1.0)) / 14.0;
                let y = horizon + depth * z * z;
                line(egui::pos2(0.0, y), egui::pos2(w, y), z.min(1.0));
            }
            for j in -16..=16 {
                let x_bottom = w * 0.5 + j as f32 * w * 0.09;
                line(egui::pos2(w * 0.5 + j as f32 * w * 0.012, horizon), egui::pos2(x_bottom, h), 0.8);
            }
            painter.line_segment([egui::pos2(0.0, horizon), egui::pos2(w, horizon)], egui::Stroke::new(2.0_f32, fade(rgb(255, 120, 220))));
        }
        Anim::Embers => {
            vgradient(&mut mesh, screen, fade(rgb(14, 8, 7)), fade(rgb(52, 18, 8)));
            glow(&mut mesh, egui::pos2(w * 0.5, h * 1.1), w.max(h) * 0.7, fade(rgba(255, 90, 20, 60)));
            for i in 0..70u32 {
                let speed = 0.025 + 0.05 * hash01(i, 1);
                let phase = hash01(i, 2);
                let life = (tf * speed + phase).rem_euclid(1.0); // 0 = bottom, 1 = top
                let x = w * hash01(i, 3) + (tf * 0.7 + phase * 6.0).sin() * 24.0;
                let y = h + 20.0 - life * (h + 40.0);
                let flicker = 0.6 + 0.4 * (tf * (2.0 + 3.0 * hash01(i, 4)) + phase * 9.0).sin();
                let a = (1.0 - life).powf(0.7) * flicker;
                let size = 1.2 + 2.6 * hash01(i, 5);
                let p = egui::pos2(x, y);
                glow(&mut mesh, p, size * 5.0, fade(rgba(255, 110, 30, (a * 70.0) as u8)));
                glow(&mut mesh, p, size, fade(rgba(255, 200, 120, (a * 255.0) as u8)));
            }
            painter.add(egui::Shape::mesh(mesh));
        }
        Anim::Containment => {
            // A secure facility's monitoring screen: grid, scan line, a slowly turning containment ring,
            // hazard stripes, and every 40 seconds a short red "breach" alarm.
            vgradient(&mut mesh, screen, fade(rgb(9, 10, 11)), fade(rgb(22, 24, 26)));
            glow(&mut mesh, egui::pos2(w * 0.5, h * 0.45), w.max(h) * 0.75, fade(rgba(110, 130, 120, 16)));
            let cyc = t.rem_euclid(40.0) as f32;
            let alarm = if cyc > 35.0 { ((cyc - 35.0) * std::f32::consts::PI * 1.2).sin().abs() * (1.0 - ((cyc - 35.0) / 5.0).powi(4)) } else { 0.0 };
            if alarm > 0.01 {
                for (x, y) in [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)] {
                    glow(&mut mesh, egui::pos2(x, y), w.max(h) * 0.55, fade(rgba(230, 20, 20, (alarm * 70.0) as u8)));
                }
            }
            painter.add(egui::Shape::mesh(mesh));
            let grid = egui::Stroke::new(1.0_f32, fade(rgba(190, 210, 200, 9)));
            let mut x = 0.0;
            while x < w {
                painter.line_segment([egui::pos2(x, 0.0), egui::pos2(x, h)], grid);
                x += 48.0;
            }
            let mut y = 0.0;
            while y < h {
                painter.line_segment([egui::pos2(0.0, y), egui::pos2(w, y)], grid);
                y += 48.0;
            }
            // Containment ring: circles, tick marks and a turning sweep.
            let c = egui::pos2(w * 0.7, h * 0.56);
            let r = h.min(w) * 0.3;
            let ring = |rad: f32, a: u8, width: f32| painter.circle_stroke(c, rad, egui::Stroke::new(width, fade(rgba(205, 215, 205, a))));
            ring(r, 22, 2.0);
            ring(r * 0.78, 14, 1.0);
            ring(r * 0.42, 18, 6.0);
            for k in 0..60 {
                let a = k as f32 / 60.0 * std::f32::consts::TAU + tf * 0.05;
                let (len, al) = if k % 5 == 0 { (14.0, 34) } else { (6.0, 18) };
                let d = Vec2::angled(a);
                painter.line_segment([c + d * (r + 4.0), c + d * (r + 4.0 + len)], egui::Stroke::new(1.5_f32, fade(rgba(205, 215, 205, al))));
            }
            let sweep = tf * 0.6;
            for k in 0..18 {
                let a = sweep - k as f32 * 0.025;
                let d = Vec2::angled(a);
                painter.line_segment([c + d * r * 0.42, c + d * r * 0.78], egui::Stroke::new(2.0_f32, fade(rgba(120, 255, 150, (36.0 * (1.0 - k as f32 / 18.0)) as u8))));
            }
            // Scan line drifting down, and fine scanlines like an old monitor.
            let sy = (tf / 9.0).rem_euclid(1.0) * (h + 120.0) - 60.0;
            for k in 0..30 {
                let yy = sy - k as f32 * 2.0;
                painter.line_segment([egui::pos2(0.0, yy), egui::pos2(w, yy)], egui::Stroke::new(2.0_f32, fade(rgba(170, 255, 190, (14.0 * (1.0 - k as f32 / 30.0)) as u8))));
            }
            let mut y = 0.0;
            while y < h {
                painter.line_segment([egui::pos2(0.0, y), egui::pos2(w, y)], egui::Stroke::new(1.0_f32, fade(rgba(0, 0, 0, 40))));
                y += 4.0;
            }
            // Hazard stripes along the bottom, sliding.
            let band = 12.0;
            painter.rect_filled(Rect::from_min_max(egui::pos2(0.0, h - band), egui::pos2(w, h)), 0.0, fade(rgba(20, 20, 20, 200)));
            let step = 28.0;
            let off = (tf * 18.0).rem_euclid(step);
            let mut x = -step * 2.0 + off;
            while x < w + step {
                let pts = vec![egui::pos2(x, h), egui::pos2(x + band, h - band), egui::pos2(x + band + step * 0.5, h - band), egui::pos2(x + step * 0.5, h)];
                painter.add(egui::Shape::convex_polygon(pts, fade(rgba(235, 182, 40, 150)), egui::Stroke::NONE));
                x += step;
            }
            // Faint labels.
            let label = |p: egui::Pos2, a: Align2, text: &str, size: f32, col: Color32| {
                painter.text(p, a, text, FontId::monospace(size), col);
            };
            label(egui::pos2(c.x, c.y), Align2::CENTER_CENTER, "SECURE · CONTAIN · PROTECT", (r * 0.075).clamp(9.0, 15.0), fade(rgba(220, 225, 220, 30)));
            let status = if alarm > 0.01 { "CONTAINMENT BREACH DETECTED" } else { "CONTAINMENT STATUS: NOMINAL" };
            let col = if alarm > 0.01 { fade(rgba(255, 60, 60, (90.0 + 120.0 * alarm) as u8)) } else { fade(rgba(170, 220, 180, 40)) };
            label(egui::pos2(w - 18.0, h - band - 10.0), Align2::RIGHT_BOTTOM, status, 12.0, col);
            label(egui::pos2(w - 18.0, h - band - 28.0), Align2::RIGHT_BOTTOM, &format!("SITE-19  ·  CAM {:02}  ·  {:06}", 7, (t * 10.0) as u64 % 1_000_000), 11.0, fade(rgba(170, 220, 180, 30)));
            // Now and then the picture flickers.
            let sec = t.floor() as u32;
            if hash01(sec, 31) < 0.08 && (t.fract() as f32) < 0.12 {
                painter.rect_filled(screen, 0.0, fade(rgba(200, 255, 210, 7)));
            }
        }
        Anim::DigitalRain => {
            // Columns of green characters falling.
            vgradient(&mut mesh, screen, fade(rgb(0, 6, 2)), fade(rgb(2, 16, 8)));
            painter.add(egui::Shape::mesh(mesh));
            const CHARS: &[u8] = b"0123456789ABCDEFGHJKLMNPQRSTUVWXYZ=+*<>$#%";
            let cw = 20.0;
            let cols = (w / cw) as u32 + 1;
            let font = FontId::monospace(15.0);
            for i in 0..cols {
                if hash01(i, 41) < 0.35 {
                    continue; // leave some columns empty
                }
                let speed = 60.0 + 110.0 * hash01(i, 42);
                let tail = 8 + (14.0 * hash01(i, 43)) as u32;
                let span = h + tail as f32 * 18.0 + 200.0;
                let head = (tf * speed + hash01(i, 44) * span).rem_euclid(span) - 100.0;
                let x = i as f32 * cw + cw * 0.5;
                for k in 0..tail {
                    let y = head - k as f32 * 18.0;
                    if y < -20.0 || y > h + 20.0 {
                        continue;
                    }
                    let tick = (tf * 3.0) as u32 + k * 7 + i * 13;
                    let ch = CHARS[(hash01(tick, i) * CHARS.len() as f32) as usize % CHARS.len()] as char;
                    let a = 1.0 - k as f32 / tail as f32;
                    let col = if k == 0 { rgba(215, 255, 225, 170) } else { rgba(50, 230, 100, (a * 105.0) as u8) };
                    painter.text(egui::pos2(x, y), Align2::CENTER_CENTER, ch, font.clone(), fade(col));
                }
            }
        }
        Anim::Ocean => {
            // Deep water: swaying light rays from above, bubbles rising, specks drifting.
            vgradient(&mut mesh, screen, fade(rgb(10, 62, 92)), fade(rgb(2, 10, 26)));
            glow(&mut mesh, egui::pos2(w * 0.5, -h * 0.1), w.max(h) * 0.7, fade(rgba(90, 200, 255, 40)));
            for i in 0..7u32 {
                let f = i as f32;
                let x = w * (0.08 + 0.14 * f) + (tf * 0.25 + f * 1.3).sin() * w * 0.04;
                let spread = w * (0.06 + 0.05 * hash01(i, 51));
                let a = (30.0 + 25.0 * (tf * 0.4 + f * 2.1).sin().abs()) as u8;
                let base = mesh.vertices.len() as u32;
                mesh.colored_vertex(egui::pos2(x - 10.0, 0.0), fade(rgba(170, 235, 255, a)));
                mesh.colored_vertex(egui::pos2(x + 10.0, 0.0), fade(rgba(170, 235, 255, a)));
                mesh.colored_vertex(egui::pos2(x + spread + w * 0.08, h * 0.95), fade(rgba(170, 235, 255, 0)));
                mesh.colored_vertex(egui::pos2(x - spread + w * 0.05, h * 0.95), fade(rgba(170, 235, 255, 0)));
                mesh.add_triangle(base, base + 1, base + 2);
                mesh.add_triangle(base, base + 2, base + 3);
            }
            for i in 0..60u32 {
                let p = egui::pos2(w * hash01(i, 52) + (tf * 0.2 + hash01(i, 53) * 9.0).sin() * 30.0, h * hash01(i, 54) + (tf * 0.15 + hash01(i, 55) * 7.0).cos() * 20.0);
                glow(&mut mesh, p, 1.5 + 1.5 * hash01(i, 56), fade(rgba(190, 240, 255, 70)));
            }
            painter.add(egui::Shape::mesh(mesh));
            for i in 0..45u32 {
                let speed = 0.03 + 0.06 * hash01(i, 57);
                let life = (tf * speed + hash01(i, 58)).rem_euclid(1.0);
                let size = 2.0 + 6.0 * hash01(i, 59).powi(2);
                let x = w * hash01(i, 60) + (tf * 1.6 + hash01(i, 61) * 6.0).sin() * (4.0 + size);
                let y = h + 20.0 - life * (h + 40.0);
                let a = (life * 4.0).min(1.0) * (1.0 - life).powf(0.5);
                painter.circle_stroke(egui::pos2(x, y), size, egui::Stroke::new(1.2_f32, fade(rgba(200, 245, 255, (a * 150.0) as u8))));
                painter.circle_filled(egui::pos2(x - size * 0.35, y - size * 0.35), size * 0.25, fade(rgba(255, 255, 255, (a * 170.0) as u8)));
            }
        }
        Anim::Snow => {
            // A winter night: snowflakes drifting down past a glowing moon.
            vgradient(&mut mesh, screen, fade(rgb(8, 13, 30)), fade(rgb(30, 42, 70)));
            let moon = egui::pos2(w * 0.82, h * 0.16);
            glow(&mut mesh, moon, h * 0.35, fade(rgba(180, 205, 255, 40)));
            glow(&mut mesh, egui::pos2(w * 0.5, h * 1.15), w * 0.8, fade(rgba(200, 220, 255, 30)));
            painter.add(egui::Shape::mesh(mesh));
            painter.circle_filled(moon, h * 0.045, fade(rgba(235, 240, 255, 220)));
            let mut flakes = egui::Mesh::default();
            for i in 0..180u32 {
                let depth = hash01(i, 71); // far flakes are small and slow
                let speed = 0.025 + 0.06 * depth;
                let life = (tf * speed + hash01(i, 72)).rem_euclid(1.0);
                let x = (w * hash01(i, 73) + (tf * (0.4 + depth) + hash01(i, 74) * 9.0).sin() * (12.0 + 30.0 * depth) + tf * 8.0 * depth).rem_euclid(w + 40.0) - 20.0;
                let y = life * (h + 30.0) - 15.0;
                glow(&mut flakes, egui::pos2(x, y), 1.0 + 3.0 * depth, fade(rgba(255, 255, 255, (110.0 + 130.0 * depth) as u8)));
            }
            painter.add(egui::Shape::mesh(flakes));
        }
        Anim::Lava => {
            // A lava lamp: warm blobs rising, stretching and sinking.
            vgradient(&mut mesh, screen, fade(rgb(30, 6, 26)), fade(rgb(70, 12, 30)));
            let cols = [rgba(255, 90, 40, 170), rgba(255, 50, 110, 160), rgba(255, 150, 40, 160), rgba(230, 40, 70, 170)];
            for i in 0..9u32 {
                let f = i as f32;
                let period = 18.0 + 14.0 * hash01(i, 81);
                let phase = ((tf / period) + hash01(i, 82)).rem_euclid(1.0);
                let y = h * (1.1 - 1.2 * (0.5 - 0.5 * (phase * std::f32::consts::TAU).cos()));
                let x = w * (0.1 + 0.8 * hash01(i, 83)) + (tf * 0.12 + f).sin() * w * 0.05;
                let r = w.min(h) * (0.1 + 0.08 * hash01(i, 84)) * (1.0 + 0.15 * (tf * 0.5 + f).sin());
                let col = fade(cols[i as usize % cols.len()]);
                glow(&mut mesh, egui::pos2(x, y), r * 1.6, col.gamma_multiply(0.6));
                glow(&mut mesh, egui::pos2(x, y), r, col);
                glow(&mut mesh, egui::pos2(x, y), r * 0.55, col);
                glow(&mut mesh, egui::pos2(x, y - r * 0.5), r * 0.6, col.gamma_multiply(0.8));
            }
            painter.add(egui::Shape::mesh(mesh));
        }
        Anim::Storm => {
            // A storm: dark clouds rolling, rain slanting down, lightning now and then.
            vgradient(&mut mesh, screen, fade(rgb(12, 14, 20)), fade(rgb(28, 32, 42)));
            for i in 0..8u32 {
                let f = i as f32;
                let x = (w * hash01(i, 91) + tf * (6.0 + 6.0 * hash01(i, 92))).rem_euclid(w * 1.4) - w * 0.2;
                glow(&mut mesh, egui::pos2(x, h * (0.02 + 0.12 * hash01(i, 93))), w * (0.18 + 0.1 * hash01(i, 94)), fade(rgba(60, 66, 82, 120)));
                let _ = f;
            }
            // Lightning: every 9–15 seconds, a quick double flash.
            let period = 12.0;
            let n = (t / period).floor() as u32;
            let local = (t - n as f64 * period) as f32 - 3.0 * hash01(n, 95);
            let flash = if (0.0..0.12).contains(&local) || (0.2..0.32).contains(&local) { 1.0 } else if (0.32..0.9).contains(&local) { 1.0 - (local - 0.32) / 0.58 } else { 0.0 };
            if flash > 0.0 {
                glow(&mut mesh, egui::pos2(w * (0.2 + 0.6 * hash01(n, 96)), 0.0), w.max(h) * 0.9, fade(rgba(200, 215, 255, (flash * 90.0) as u8)));
            }
            painter.add(egui::Shape::mesh(mesh));
            if (0.0..0.32).contains(&local) {
                // The bolt: a jagged line from the clouds.
                let mut p = egui::pos2(w * (0.2 + 0.6 * hash01(n, 96)), 0.0);
                let mut pts = vec![p];
                for k in 0..14u32 {
                    p += Vec2::new((hash01(n * 31 + k, 97) - 0.5) * 60.0, h * 0.045);
                    pts.push(p);
                }
                painter.add(egui::Shape::line(pts.clone(), egui::Stroke::new(6.0_f32, fade(rgba(170, 190, 255, 60)))));
                painter.add(egui::Shape::line(pts, egui::Stroke::new(2.0_f32, fade(rgba(245, 248, 255, 230)))));
            }
            let slant = Vec2::new(-0.22, 1.0).normalized();
            for i in 0..220u32 {
                let speed = 0.6 + 0.6 * hash01(i, 98);
                let life = (tf * speed + hash01(i, 99)).rem_euclid(1.0);
                let len = 12.0 + 18.0 * hash01(i, 100);
                let start = egui::pos2(w * 1.2 * hash01(i, 101), -30.0) + slant * life * (h + 60.0) / slant.y;
                painter.line_segment([start, start + slant * len], egui::Stroke::new(1.0_f32, fade(rgba(180, 195, 230, (40.0 + 60.0 * hash01(i, 102)) as u8))));
            }
        }
        Anim::Stars => {
            vgradient(&mut mesh, screen, fade(rgb(4, 6, 16)), fade(rgb(18, 22, 48)));
            glow(&mut mesh, egui::pos2(w * 0.8, h * 0.2), w.max(h) * 0.5, fade(rgba(80, 90, 200, 35)));
            for i in 0..170u32 {
                let p = egui::pos2(w * hash01(i, 11), h * hash01(i, 12));
                let tw = 0.35 + 0.65 * (tf * (0.6 + 2.0 * hash01(i, 13)) + 6.28 * hash01(i, 14)).sin().abs();
                let size = 0.6 + 1.3 * hash01(i, 15).powi(3);
                glow(&mut mesh, p, size * 2.2, fade(rgba(230, 235, 255, (tw * 200.0) as u8)));
            }
            painter.add(egui::Shape::mesh(mesh));
            // A shooting star every 7 seconds.
            let period = 7.0;
            let n = (t / period).floor() as u32;
            let local = (t / period).fract() as f32 * period as f32;
            if local < 1.0 {
                let start = egui::pos2(w * (0.2 + 0.6 * hash01(n, 21)), h * 0.3 * hash01(n, 22));
                let dir = Vec2::new(-0.8, 0.45).normalized();
                let head = start + dir * (local * w * 0.45);
                for k in 0..8 {
                    let a = head - dir * (k as f32 * 14.0);
                    let b = head - dir * ((k + 1) as f32 * 14.0);
                    let alpha = (1.0 - k as f32 / 8.0) * (1.0 - local);
                    painter.line_segment([a, b], egui::Stroke::new(2.0_f32 - k as f32 * 0.2, fade(rgba(255, 250, 230, (alpha * 255.0) as u8))));
                }
            }
        }
    }
}

/// A small picture of a theme for the theme picker.
fn theme_swatch(ui: &mut egui::Ui, name: &str, selected: bool, t: f64) -> egui::Response {
    let p = theme_palette(name);
    let size = Vec2::new(150.0, 84.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter_at(rect);
    let r = rr(10);
    let anim = theme_anim(name);
    if anim != Anim::None {
        // A still frame of the animated background, squeezed into the swatch.
        let mut mesh = egui::Mesh::default();
        let (top, bottom, glow_c) = match anim {
            Anim::Aurora => (rgb(6, 10, 22), rgb(10, 18, 30), rgba(60, 230, 170, 120)),
            Anim::Synthwave => (rgb(18, 6, 36), rgb(92, 22, 96), rgba(255, 120, 180, 150)),
            Anim::Embers => (rgb(14, 8, 7), rgb(52, 18, 8), rgba(255, 110, 30, 130)),
            Anim::Containment => (rgb(9, 10, 11), rgb(24, 26, 28), rgba(120, 140, 130, 50)),
            Anim::DigitalRain => (rgb(0, 6, 2), rgb(2, 18, 8), rgba(50, 230, 100, 60)),
            Anim::Ocean => (rgb(10, 62, 92), rgb(2, 10, 26), rgba(90, 200, 255, 80)),
            Anim::Snow => (rgb(8, 13, 30), rgb(30, 42, 70), rgba(180, 205, 255, 70)),
            Anim::Lava => (rgb(30, 6, 26), rgb(70, 12, 30), rgba(255, 90, 50, 150)),
            Anim::Storm => (rgb(12, 14, 20), rgb(28, 32, 42), rgba(150, 165, 220, 60)),
            _ => (rgb(4, 6, 16), rgb(18, 22, 48), rgba(120, 130, 255, 80)),
        };
        painter.rect_filled(rect, r, top);
        vgradient(&mut mesh, rect.shrink(1.0), top, bottom);
        let wobble = (t as f32 * 0.8).sin() * 12.0;
        glow(&mut mesh, rect.center() + Vec2::new(wobble, 6.0), 60.0, glow_c);
        painter.add(egui::Shape::mesh(mesh));
        if matches!(anim, Anim::Stars | Anim::Snow) {
            for i in 0..18u32 {
                let pos = rect.min + Vec2::new(rect.width() * hash01(i, 1), rect.height() * hash01(i, 2));
                painter.circle_filled(pos, if anim == Anim::Snow { 1.6 } else { 1.0 }, Color32::from_white_alpha(200));
            }
        }
        match anim {
            Anim::Containment => {
                // hazard stripes along the bottom
                let y = rect.bottom() - 7.0;
                let mut x = rect.left() - 10.0 + (t as f32 * 10.0).rem_euclid(14.0);
                while x < rect.right() {
                    let pts = vec![egui::pos2(x, rect.bottom()), egui::pos2(x + 7.0, y), egui::pos2(x + 14.0, y), egui::pos2(x + 7.0, rect.bottom())];
                    painter.add(egui::Shape::convex_polygon(pts, rgba(235, 182, 40, 190), egui::Stroke::NONE));
                    x += 14.0;
                }
                painter.circle_stroke(rect.center() + Vec2::new(30.0, 0.0), 22.0, egui::Stroke::new(1.5_f32, rgba(205, 215, 205, 70)));
            }
            Anim::DigitalRain => {
                for i in 0..12u32 {
                    let x = rect.left() + 8.0 + i as f32 * 12.0;
                    let top = rect.top() + rect.height() * hash01(i, 3);
                    for k in 0..4 {
                        painter.circle_filled(egui::pos2(x, top + k as f32 * 6.0), 1.4, rgba(60, 230, 110, 200 - k * 45));
                    }
                }
            }
            Anim::Ocean => {
                for i in 0..7u32 {
                    let pos = rect.min + Vec2::new(rect.width() * hash01(i, 4), rect.height() * hash01(i, 5));
                    painter.circle_stroke(pos, 2.0 + 2.0 * hash01(i, 6), egui::Stroke::new(1.0_f32, rgba(200, 245, 255, 150)));
                }
            }
            Anim::Storm => {
                let pts: Vec<egui::Pos2> = [(0.62, 0.0), (0.56, 0.35), (0.64, 0.4), (0.55, 0.85)].iter().map(|(x, y)| rect.min + Vec2::new(rect.width() * x, rect.height() * y)).collect();
                painter.add(egui::Shape::line(pts, egui::Stroke::new(1.6_f32, rgba(240, 245, 255, 200))));
            }
            _ => {}
        }
    } else {
        painter.rect_filled(rect, r, p.bg);
    }
    // A mini page: sidebar line, two cards, title text.
    let card = |x: f32, y: f32| Rect::from_min_size(rect.min + Vec2::new(x, y), Vec2::new(52.0, 30.0));
    painter.rect_filled(card(36.0, 14.0), rr(5), p.raised);
    painter.rect_filled(card(94.0, 14.0), rr(5), p.raised);
    painter.rect_filled(Rect::from_min_size(rect.min + Vec2::new(36.0, 50.0), Vec2::new(46.0, 5.0)), rr(2), p.text);
    painter.rect_filled(Rect::from_min_size(rect.min + Vec2::new(36.0, 60.0), Vec2::new(30.0, 4.0)), rr(2), p.sub);
    painter.rect_filled(Rect::from_min_size(rect.min + Vec2::new(94.0, 50.0), Vec2::new(40.0, 5.0)), rr(2), p.text);
    for i in 0..4 {
        painter.rect_filled(Rect::from_min_size(rect.min + Vec2::new(10.0, 14.0 + i as f32 * 10.0), Vec2::new(18.0, 4.0)), rr(2), if i == 0 { p.accent } else { p.sub });
    }
    let stroke = if selected {
        egui::Stroke::new(3.0_f32, tc().accent)
    } else if resp.hovered() {
        egui::Stroke::new(2.0_f32, tc().sub)
    } else {
        egui::Stroke::new(1.0_f32, tc().border)
    };
    painter.rect_stroke(rect, r, stroke, egui::StrokeKind::Inside);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}


// ---------- Data ----------

#[derive(Clone, Serialize, Deserialize)]
struct Video {
    id: String,
    title: String,
    channel: String,
    channel_url: String,
    #[serde(default)]
    duration: Option<u64>,
    #[serde(default)]
    views: Option<u64>,
    #[serde(default)]
    short: bool,
    /// A downloaded copy to play instead (Watch offline).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    file: String,
    /// Live right now (`views` is then how many are watching).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    live: bool,
}

impl Video {
    fn url(&self) -> String {
        if !self.file.is_empty() {
            return self.file.clone();
        }
        format!("https://www.youtube.com/watch?v={}", self.id)
    }
}

fn is_audio_file(path: &str) -> bool {
    [".mp3", ".m4a", ".opus", ".ogg", ".flac", ".wav"].iter().any(|e| path.to_lowercase().ends_with(e))
}

/// What you've watched and searched, saved between runs.
#[derive(Clone, Default, Serialize, Deserialize)]
struct History {
    watched: Vec<Video>,
    searches: Vec<String>,
}

fn history_path() -> PathBuf {
    // Linux: ~/.local/share/rustytube. Windows: %APPDATA%\rustytube.
    os::data_base().join("rustytube").join("history.json")
}

impl History {
    fn load() -> Self {
        std::fs::read_to_string(history_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    fn save(&self) {
        let p = history_path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(s) = serde_json::to_string(self) {
            let _ = std::fs::write(p, s);
        }
    }
    /// Channels you watch the most: (name, url). Videos you watched most of count extra;
    /// ones you left early count less. `done` = how much of each video you've watched.
    fn top_channels(&self, n: usize, done: &HashMap<String, f32>) -> Vec<(String, String)> {
        let mut count: HashMap<&str, (usize, &str)> = HashMap::new();
        for v in self.watched.iter().take(60).filter(|v| !v.channel_url.is_empty()) {
            let points = match done.get(&v.id) {
                Some(f) if *f >= 0.7 => 3,
                Some(f) if *f < 0.15 => 0,
                _ => 1,
            };
            count.entry(&v.channel_url).or_insert((0, &v.channel)).0 += points;
        }
        let mut list: Vec<_> = count.into_iter().collect();
        list.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
        list.into_iter().take(n).map(|(url, (_, name))| (name.to_string(), url.to_string())).collect()
    }
}

// ---------- Fetching from YouTube with yt-dlp ----------

/// One thing to ask yt-dlp for. `channel`/`channel_url` fill in blanks for channel pages.
struct Source {
    target: String,
    limit: u32,
    channel: String,
    channel_url: String,
}

fn src(target: String, limit: u32) -> Source {
    Source { target, limit, channel: String::new(), channel_url: String::new() }
}

fn parse_entry(line: &str, s: &Source) -> Option<Video> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    let id = v["id"].as_str()?.to_string();
    if id.len() != 11 {
        return None; // channels / playlists mixed into results
    }
    let get = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(String::from);
    let url = v["url"].as_str().unwrap_or("");
    Some(Video {
        title: get("title").unwrap_or_else(|| "(no title)".into()),
        channel: get("channel").or(get("uploader")).or(get("playlist_channel")).unwrap_or(s.channel.clone()),
        channel_url: get("channel_url").or(get("uploader_url")).unwrap_or(s.channel_url.clone()),
        duration: v["duration"].as_f64().map(|d| d as u64),
        views: v["view_count"].as_u64().or(v["concurrent_view_count"].as_u64()),
        short: url.contains("/shorts/"),
        file: String::new(),
        live: v["live_status"].as_str() == Some("is_live"),
        id,
    })
}

fn fetch(s: &Source) -> Result<Vec<Video>, String> {
    // Only your own pages (":ytrec", ":ytsubs", ...) need your login; searches etc. don't.
    let cookies = if s.target.starts_with(':') { COOKIES.lock().unwrap().clone() } else { None };
    fetch_as(s, cookies.as_deref())
}

/// Like `fetch`, with an explicit login file (or none).
fn fetch_as(s: &Source, cookies: Option<&str>) -> Result<Vec<Video>, String> {
    let mut cmd = os::tool("yt-dlp");
    cmd.args(["--flat-playlist", "--dump-json", "--no-warnings", "--ignore-errors", "--playlist-end"])
        .arg(s.limit.to_string());
    if let Some(f) = cookies {
        cmd.args(["--cookies", f]);
    }
    let out = cmd
        .arg(&s.target)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run yt-dlp (is it installed?): {e}"))?;
    let vids: Vec<Video> = String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| parse_entry(l, s)).collect();
    if vids.is_empty() && !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err.lines().filter(|l| l.contains("ERROR")).last().or(err.lines().last()).unwrap_or("yt-dlp failed");
        return Err(line.trim_start_matches("ERROR: ").to_string());
    }
    Ok(vids)
}

/// Run several fetches at the same time and return all their lists.
fn fetch_many(sources: Vec<Source>) -> Vec<Vec<Video>> {
    let handles: Vec<_> = sources
        .into_iter()
        .map(|s| thread::spawn(move || fetch(&s).unwrap_or_default()))
        .collect();
    handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
}

/// Take one from each list in turn, so sources get mixed together.
fn interleave(lists: Vec<Vec<Video>>) -> Vec<Video> {
    let mut iters: Vec<_> = lists.into_iter().map(|l| l.into_iter()).collect();
    let mut out = Vec::new();
    loop {
        let before = out.len();
        for it in iters.iter_mut() {
            out.extend(it.next());
        }
        if out.len() == before {
            return out;
        }
    }
}

/// Simple shuffle (no extra library needed).
fn shuffle<T>(v: &mut [T]) {
    let mut x = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1) | 1;
    for i in (1..v.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

fn finish(lists: Vec<Vec<Video>>, skip: &HashSet<String>, keep: impl Fn(&Video) -> bool) -> Result<Vec<Video>, String> {
    let mut seen = skip.clone();
    let mut list: Vec<Video> = interleave(lists).into_iter().filter(|v| keep(v) && seen.insert(v.id.clone())).collect();
    shuffle(&mut list);
    if list.is_empty() {
        Err("Couldn't load anything. Check your internet connection and try Refresh.".into())
    } else {
        Ok(list)
    }
}

/// "For You": videos from channels you watch, your searches, and things like what you watched.
/// One page of your YouTube home feed (`token` = which page), and the key for the next one.
fn home_page(cookies: Option<&str>, token: Option<&str>) -> Result<(Vec<Video>, Option<String>), String> {
    let v = run_helper(cookies, "home", "", "", token)?;
    Ok((helper_videos(&v), v["more"].as_str().map(String::from)))
}

/// Popular games: (name shown, what to search for, words that mean it in a title).
const GAMES: &[(&str, &str, &[&str])] = &[
    ("Minecraft", "Minecraft", &["minecraft"]),
    ("Fortnite", "Fortnite", &["fortnite"]),
    ("Roblox", "Roblox", &["roblox"]),
    ("GTA", "GTA", &["gta", "gta 5", "gta v", "gta 6", "gta vi", "gta rp", "grand theft auto"]),
    ("FNAF", "FNAF", &["fnaf", "five nights at freddy", "five nights at freddys", "five nights at freddy's"]),
    ("Call of Duty", "Call of Duty", &["call of duty", "cod", "warzone", "black ops", "modern warfare"]),
    ("Valorant", "Valorant", &["valorant"]),
    ("Counter-Strike", "Counter-Strike 2", &["cs2", "csgo", "cs:go", "counter-strike", "counter strike"]),
    ("League of Legends", "League of Legends", &["league of legends"]),
    ("Apex Legends", "Apex Legends", &["apex legends"]),
    ("Overwatch", "Overwatch 2", &["overwatch"]),
    ("Elden Ring", "Elden Ring", &["elden ring", "nightreign"]),
    ("Dark Souls", "Dark Souls", &["dark souls"]),
    ("Zelda", "Zelda", &["zelda"]),
    ("Mario Kart", "Mario Kart", &["mario kart"]),
    ("Mario", "Super Mario", &["mario", "super mario"]),
    ("Pokémon", "Pokemon", &["pokemon", "pokémon"]),
    ("Smash Bros", "Smash Bros", &["smash bros", "smash ultimate"]),
    ("Animal Crossing", "Animal Crossing", &["animal crossing"]),
    ("Among Us", "Among Us", &["among us"]),
    ("Terraria", "Terraria", &["terraria"]),
    ("Stardew Valley", "Stardew Valley", &["stardew valley", "stardew"]),
    ("Rocket League", "Rocket League", &["rocket league"]),
    ("Rainbow Six Siege", "Rainbow Six Siege", &["rainbow six", "r6 siege"]),
    ("Destiny 2", "Destiny 2", &["destiny 2"]),
    ("Halo", "Halo", &["halo"]),
    ("Red Dead Redemption", "Red Dead Redemption 2", &["red dead", "rdr2"]),
    ("The Sims", "The Sims 4", &["sims 4", "the sims"]),
    ("Skyrim", "Skyrim", &["skyrim"]),
    ("Fallout", "Fallout", &["fallout"]),
    ("Cyberpunk 2077", "Cyberpunk 2077", &["cyberpunk"]),
    ("Baldur's Gate 3", "Baldur's Gate 3", &["baldur's gate", "baldurs gate", "bg3"]),
    ("Hollow Knight", "Hollow Knight", &["hollow knight", "silksong"]),
    ("Lethal Company", "Lethal Company", &["lethal company"]),
    ("Phasmophobia", "Phasmophobia", &["phasmophobia"]),
    ("Dead by Daylight", "Dead by Daylight", &["dead by daylight", "dbd"]),
    ("Subnautica", "Subnautica", &["subnautica"]),
    ("Resident Evil", "Resident Evil", &["resident evil"]),
    ("Silent Hill", "Silent Hill", &["silent hill"]),
    ("Poppy Playtime", "Poppy Playtime", &["poppy playtime"]),
    ("SCP", "SCP game", &["scp", "scp:", "secret laboratory", "containment breach"]),
    ("Backrooms", "Backrooms game", &["backrooms"]),
    ("Hello Neighbor", "Hello Neighbor", &["hello neighbor"]),
    ("Clash Royale", "Clash Royale", &["clash royale"]),
    ("Clash of Clans", "Clash of Clans", &["clash of clans"]),
    ("Brawl Stars", "Brawl Stars", &["brawl stars"]),
    ("Geometry Dash", "Geometry Dash", &["geometry dash"]),
    ("Dota 2", "Dota 2", &["dota"]),
    ("World of Warcraft", "World of Warcraft", &["world of warcraft", "wow classic"]),
    ("Fall Guys", "Fall Guys", &["fall guys"]),
    ("Splatoon", "Splatoon 3", &["splatoon"]),
    ("Sea of Thieves", "Sea of Thieves", &["sea of thieves"]),
    ("Battlefield", "Battlefield 6", &["battlefield"]),
    ("Helldivers 2", "Helldivers 2", &["helldivers"]),
    ("Palworld", "Palworld", &["palworld"]),
    ("Marvel Rivals", "Marvel Rivals", &["marvel rivals"]),
    ("Valheim", "Valheim", &["valheim"]),
    ("No Man's Sky", "No Man's Sky", &["no man's sky", "no mans sky"]),
    ("EA FC", "EA FC", &["ea fc", "fifa", "fc 26", "fc 25"]),
    ("NBA 2K", "NBA 2K", &["nba 2k", "2k26", "2k25"]),
    ("Tarkov", "Escape from Tarkov", &["tarkov"]),
    ("PUBG", "PUBG", &["pubg"]),
    ("Pavlov VR", "Pavlov VR", &["pavlov"]),
    ("Half-Life", "Half-Life", &["half-life", "half life"]),
    ("Portal", "Portal 2", &["portal 2"]),
    ("Team Fortress 2", "Team Fortress 2", &["tf2", "team fortress"]),
    ("Garry's Mod", "Garry's Mod", &["gmod", "garry's mod", "garrys mod"]),
    ("Undertale", "Undertale Deltarune", &["undertale", "deltarune"]),
    ("Doom", "Doom game", &["doom"]),
    ("Assassin's Creed", "Assassin's Creed", &["assassin's creed", "assassins creed"]),
    ("God of War", "God of War", &["god of war"]),
    ("The Last of Us", "The Last of Us", &["last of us"]),
    ("Hogwarts Legacy", "Hogwarts Legacy", &["hogwarts legacy"]),
    ("Diablo", "Diablo 4", &["diablo"]),
    ("Genshin Impact", "Genshin Impact", &["genshin"]),
    ("Honkai Star Rail", "Honkai Star Rail", &["star rail"]),
    ("Osu!", "osu!", &["osu!"]),
    ("Chess", "Chess", &["chess"]),
    ("Satisfactory", "Satisfactory", &["satisfactory"]),
    ("Factorio", "Factorio", &["factorio"]),
    ("Rust (game)", "Rust game", &["rust console", "rust wipe", "rust raid"]),
    ("The Simpsons: Hit & Run", "Simpsons Hit & Run", &["hit & run", "hit and run"]),
    ("Cuphead", "Cuphead", &["cuphead"]),
    ("Peak", "PEAK game", &["peak game", "playing peak"]),
    ("R.E.P.O.", "REPO game", &["r.e.p.o"]),
    ("Postal", "Postal 2", &["postal 2", "postal"]),
];

/// Is `word` in `title` (both lower case) as a whole word or phrase?
fn mentions(title: &str, word: &str) -> bool {
    title.match_indices(word).any(|(i, _)| {
        let before = title[..i].chars().next_back();
        let after = title[i + word.len()..].chars().next();
        !before.is_some_and(|c| c.is_alphanumeric()) && !after.is_some_and(|c| c.is_alphanumeric())
    })
}

/// A game chip on the Gaming page.
#[derive(Clone)]
struct GameChip {
    name: String,
    query: String,        // what to search YouTube for
    words: Vec<String>,   // words that mean it in a title
}

impl GameChip {
    fn matches(&self, v: &Video) -> bool {
        let t = v.title.to_lowercase();
        self.words.iter().any(|w| mentions(&t, w))
    }
}

/// The games that come up in these titles, most first (each title counts `weight`).
fn count_games<'a>(titles: impl Iterator<Item = &'a str>, weight: usize, counts: &mut HashMap<usize, usize>) {
    for t in titles {
        let t = t.to_lowercase();
        for (i, (_, _, words)) in GAMES.iter().enumerate() {
            if words.iter().any(|w| mentions(&t, w)) {
                *counts.entry(i).or_insert(0) += weight;
            }
        }
    }
}

/// The first page of the Gaming feed: YouTube's own "Gaming" picks for you when signed in, otherwise searches
/// for the games you watch. Also returns the chip names on your YouTube home page.
fn gaming_first(cookies: Option<&str>, h: &History) -> Result<(Vec<Video>, Option<String>, Vec<String>), String> {
    if let Some(ck) = cookies {
        if let Ok(v) = run_helper(Some(ck), "gaming", "", "", None) {
            let list = helper_videos(&v);
            if !list.is_empty() {
                let chips = v["chips"].as_array().map(|a| a.iter().filter_map(|c| c.as_str().map(String::from)).collect()).unwrap_or_default();
                return Ok((list, v["more"].as_str().map(String::from), chips));
            }
        }
    }
    let mut counts = HashMap::new();
    count_games(h.watched.iter().map(|v| v.title.as_str()), 1, &mut counts);
    let mut top: Vec<(usize, usize)> = counts.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1));
    let games: Vec<(String, String)> = top.iter().map(|(i, _)| (GAMES[*i].0.to_string(), GAMES[*i].1.to_string())).collect();
    local_gaming(0, &games).map(|v| (v, None, Vec::new()))
}

/// More gaming videos without a YouTube page key: searches for your games (deeper each time) and gaming in general.
fn local_gaming(page: u32, games: &[(String, String)]) -> Result<Vec<Video>, String> {
    let n = (10 * (page + 2)).min(60);
    let general = ["gaming highlights", "funny gaming moments", "new video games", "best gaming videos this week"];
    let mut sources = vec![src(format!("ytsearch{n}:{}", general[page as usize % general.len()]), n)];
    for (_, q) in games.iter().take(5) {
        sources.push(src(format!("ytsearch{n}:{q}"), n));
    }
    finish(fetch_many(sources), &HashSet::new(), |v| !v.short)
}

/// Kinds of live stream on the Live page: (chip, what to search for).
/// The Movies page's chips: (name, what to search for).
const MOVIE_KINDS: &[(&str, &str)] = &[
    ("Popular", "full movie"),
    ("Action", "action full movie"),
    ("Comedy", "comedy full movie"),
    ("Horror", "horror full movie"),
    ("Thriller", "thriller full movie"),
    ("Sci-Fi", "sci-fi full movie"),
    ("Drama", "drama full movie"),
    ("Romance", "romance full movie"),
    ("Family", "family full movie"),
    ("Animation", "animated full movie"),
    ("Christmas", "christmas full movie"),
    ("Crime", "crime full movie"),
    ("Mystery", "mystery full movie"),
    ("Fantasy", "fantasy full movie"),
    ("War", "war full movie"),
    ("Western", "western full movie"),
    ("Classics", "classic full movie black and white"),
    ("Documentaries", "full documentary"),
];

/// Full movies on YouTube: a search for long videos (over 20 minutes), keeping those of 45 minutes or more
/// (which leaves out trailers and clips).
fn movie_search(q: &str, n: u32) -> Result<Vec<Video>, String> {
    let url = format!("https://www.youtube.com/results?search_query={}&sp=EgQQARgC", url_encode(q));
    fetch(&src(url, n)).map(|l| l.into_iter().filter(|v| !v.live && !v.short && v.duration.is_some_and(|d| d >= 45 * 60)).collect())
}

const LIVE_KINDS: &[(&str, &str)] = &[
    ("Gaming", "gaming"),
    ("Music", "music"),
    ("Just Chatting", "just chatting"),
    ("Podcasts", "podcast"),
    ("News", "news"),
    ("Sports", "sports"),
    ("Coding", "programming"),
    ("Lofi", "lofi"),
    ("Animals", "animal cam"),
    ("Space", "space nasa"),
    ("Cooking", "cooking"),
];

/// A YouTube search for streams that are live right now.
fn live_search(q: &str, n: u32) -> Result<Vec<Video>, String> {
    let url = format!("https://www.youtube.com/results?search_query={}&sp=EgJAAQ%3D%3D", url_encode(q));
    fetch(&src(url, n)).map(|l| l.into_iter().filter(|v| v.live && !v.short).collect())
}

/// The Live page's main list: streams from channels you follow first, then YouTube's live picks for you.
/// Signed out (or if YouTube has no picks): popular live searches. Also returns the ids from channels you follow.
fn live_first(cookies: Option<&str>) -> Result<(Vec<Video>, Vec<String>), String> {
    if let Some(ck) = cookies {
        let ck2 = ck.to_string();
        let subs = thread::spawn(move || run_helper(Some(&ck2), "live", "", "", Some("subs")).map(|v| helper_videos(&v)).unwrap_or_default());
        let picks = run_helper(Some(ck), "live", "", "", Some("foryou")).map(|v| helper_videos(&v)).unwrap_or_default();
        let subs = subs.join().unwrap_or_default();
        let following: Vec<String> = subs.iter().map(|v| v.id.clone()).collect();
        let mut seen = HashSet::new();
        let list: Vec<Video> = subs.into_iter().chain(picks).filter(|v| seen.insert(v.id.clone())).collect();
        if !list.is_empty() {
            return Ok((list, following));
        }
    }
    local_live(0, &[]).map(|v| (v, Vec::new()))
}

/// More live streams without YouTube's picks: live searches (deeper each time), including games you watch.
fn local_live(page: u32, games: &[(String, String)]) -> Result<Vec<Video>, String> {
    let n = (15 * (page + 1)).min(60);
    let mut qs: Vec<String> = ["live", "gaming", "music", "just chatting"].iter().map(|s| s.to_string()).collect();
    qs.extend(games.iter().take(3).map(|(_, q)| q.clone()));
    let lists: Vec<Vec<Video>> = qs
        .into_iter()
        .map(|q| thread::spawn(move || live_search(&q, n).unwrap_or_default()))
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().unwrap_or_default())
        .collect();
    finish(lists, &HashSet::new(), |v| v.live)
}

/// Scroll a chip row sideways with the mouse wheel while you point at it.
fn wheel_sideways(ui: &mut egui::Ui) {
    if ui.ui_contains_pointer() {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        if dy != 0.0 {
            ui.scroll_with_delta(Vec2::new(dy, 0.0));
            ui.input_mut(|i| i.smooth_scroll_delta.y = 0.0);
        }
    }
}

/// Fade a chip row's edges where there are more chips to scroll to.
fn fade_row<R>(ui: &egui::Ui, row: &egui::scroll_area::ScrollAreaOutput<R>) {
    let (r, off, content) = (row.inner_rect, row.state.offset.x, row.content_size.x);
    let fade = |x0: f32, x1: f32, left: bool| {
        let mut mesh = egui::Mesh::default();
        let (a, b) = (tc().bg, tc().bg.gamma_multiply(0.0));
        let (ca, cb) = if left { (a, b) } else { (b, a) };
        mesh.colored_vertex(egui::pos2(x0, r.top()), ca);
        mesh.colored_vertex(egui::pos2(x1, r.top()), cb);
        mesh.colored_vertex(egui::pos2(x1, r.bottom()), cb);
        mesh.colored_vertex(egui::pos2(x0, r.bottom()), ca);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        ui.painter().add(egui::Shape::mesh(mesh));
    };
    if off > 1.0 {
        fade(r.left(), r.left() + 48.0, true);
    }
    if off + r.width() < content - 1.0 {
        fade(r.right() - 48.0, r.right(), false);
    }
}

/// Videos from one of the helper's lists.
fn helper_videos(v: &serde_json::Value) -> Vec<Video> {
    v["videos"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    Some(Video {
                        id: x["id"].as_str()?.to_string(),
                        title: x["title"].as_str()?.to_string(),
                        channel: x["channel"].as_str().unwrap_or_default().to_string(),
                        channel_url: x["channel_url"].as_str().unwrap_or_default().to_string(),
                        duration: x["duration"].as_u64(),
                        views: x["views"].as_u64(),
                        short: false,
                        file: String::new(),
                        live: x["live"].as_bool().unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One game's videos on the Gaming page (from a YouTube search; `n` = how many were asked for).
#[derive(Default)]
struct GameFeed {
    videos: Vec<Video>,
    loading: bool,
    n: u32,
    done: bool, // asking for more found nothing new
    error: Option<String>,
}

/// A rounded chip button, like YouTube's topic chips.
fn chip(ui: &mut egui::Ui, text: &str, selected: bool) -> egui::Response {
    let font = FontId::proportional(14.0);
    let w = ui.painter().layout_no_wrap(text.to_string(), font.clone(), tc().text).size().x;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w + 26.0, 32.0), Sense::click());
    let hover = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
    let sel = ui.ctx().animate_bool_with_time(resp.id.with("s"), selected, 0.18);
    let fill = mix(mix(tc().raised, tc().button_hover, hover), tc().text, sel);
    ui.painter().rect_filled(rect, rr(8), fill);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font, mix(tc().text, tc().bg, sel));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// More For You when there's no YouTube page key: bigger searches from what you watch and look for.
fn local_more(h: &History, page: u32, done: &HashMap<String, f32>, feed_channels: Vec<(String, String)>) -> Result<Vec<Video>, String> {
    let n = (10 * (page + 2)).min(60); // each batch reaches a bit further down the results
    let mut sources = Vec::new();
    // A few channels already in your feed, picked at random each time, keep it fresh for as long as you scroll.
    for (name, url) in feed_channels.into_iter().take(4) {
        sources.push(Source { target: format!("{url}/videos"), limit: 20, channel: name, channel_url: url });
    }
    for (name, url) in h.top_channels(4, done) {
        sources.push(Source { target: format!("{url}/videos"), limit: n.min(60), channel: name, channel_url: url });
    }
    for q in h.searches.iter().take(3) {
        sources.push(src(format!("ytsearch{n}:{q}"), n));
    }
    // A different few of your recent videos each time, to keep it varied.
    for v in h.watched.iter().skip((page as usize * 3) % h.watched.len().max(1)).take(3) {
        sources.push(src(format!("ytsearch{n}:{}", v.title), n));
    }
    if sources.is_empty() {
        for q in ["music", "gaming", "science explained", "funny videos", "linux", "cooking", "travel"] {
            sources.push(src(format!("ytsearch{n}:{q}"), n));
        }
    }
    finish(fetch_many(sources), &HashSet::new(), |v| !v.short)
}

fn build_for_you(h: &History, signed_in: bool, done: &HashMap<String, f32>) -> Result<(Vec<Video>, Option<String>), String> {
    if signed_in {
        // Your real YouTube recommendations, mixed with new videos from the channels whose videos
        // you actually watch to the end. (Falls back to the local version if it fails.)
        let fav = h.top_channels(2, done);
        let extra_sources: Vec<Source> =
            fav.iter().map(|(name, url)| Source { target: format!("{url}/videos"), limit: 4, channel: name.clone(), channel_url: url.clone() }).collect();
        let extra = thread::spawn(move || fetch_many(extra_sources));
        let cookies = COOKIES.lock().unwrap().clone();
        let mut token = None;
        let first = match home_page(cookies.as_deref(), None) {
            Ok((list, t)) if !list.is_empty() => {
                token = t;
                Ok(list)
            }
            _ => fetch(&src(":ytrec".into(), 48)),
        };
        if let Ok(list) = first {
            // Skip shorts, and videos you've already finished.
            let mut list: Vec<Video> = list.into_iter().filter(|v| !v.short && done.get(&v.id).is_none_or(|f| *f < 0.9)).collect();
            if !list.is_empty() {
                let mut seen: HashSet<String> = list.iter().map(|v| v.id.clone()).collect();
                seen.extend(h.watched.iter().map(|v| v.id.clone()));
                let extras: Vec<Video> = extra.join().unwrap_or_default().into_iter().flatten().filter(|v| !v.short && seen.insert(v.id.clone())).collect();
                for (k, v) in extras.into_iter().enumerate() {
                    let at = (3 + k * 4).min(list.len());
                    list.insert(at, v);
                }
                return Ok((list, token));
            }
        }
    }
    let mut sources = Vec::new();
    for (name, url) in h.top_channels(3, done) {
        sources.push(Source { target: format!("{url}/videos"), limit: 6, channel: name, channel_url: url });
    }
    for q in h.searches.iter().take(3) {
        sources.push(src(format!("ytsearch6:{q}"), 6));
    }
    for v in h.watched.iter().take(2) {
        sources.push(src(format!("ytsearch6:{}", v.title), 6));
    }
    if sources.is_empty() {
        for q in ["music", "gaming", "science explained", "funny videos", "linux"] {
            sources.push(src(format!("ytsearch8:{q}"), 8));
        }
    }
    let watched: HashSet<String> = h.watched.iter().map(|v| v.id.clone()).collect();
    finish(fetch_many(sources), &watched, |v| !v.short).map(|v| (v, None))
}

/// Shorts: from the Shorts tab of channels you watch and channels in your For You feed,
/// plus the #shorts hashtag.
fn build_shorts(h: &History, feed_channels: Vec<(String, String)>, done: &HashMap<String, f32>) -> Result<Vec<Video>, String> {
    let mut channels = h.top_channels(3, done);
    for c in feed_channels {
        if channels.len() >= 8 {
            break;
        }
        if !channels.iter().any(|(_, url)| *url == c.1) {
            channels.push(c);
        }
    }
    let mut sources: Vec<Source> = channels
        .into_iter()
        .map(|(name, url)| Source { target: format!("{url}/shorts"), limit: 8, channel: name, channel_url: url })
        .collect();
    sources.push(src("https://www.youtube.com/hashtag/shorts".into(), 40));
    finish(fetch_many(sources), &HashSet::new(), |v| v.short)
}

// ---------- Thumbnails ----------

/// Downloads thumbnails on 4 background threads and keeps at most MAX of them in memory.
struct Thumbs {
    // key -> (texture once loaded, last time it was drawn)
    cache: HashMap<String, (Option<TextureHandle>, f64)>,
    jobs: Arc<(Mutex<Vec<(String, Vec<String>, u32, u32)>>, std::sync::Condvar)>,
    done: Receiver<(String, Option<ColorImage>)>,
    born: HashMap<TextureId, f64>, // when each picture arrived (to fade it in)
    max: usize,                    // how many pictures to keep
}

const MAX_THUMBS: usize = 200;

impl Thumbs {
    fn new(ctx: &egui::Context) -> Self {
        Self::with_max(ctx, MAX_THUMBS)
    }

    fn with_max(ctx: &egui::Context, max: usize) -> Self {
        let jobs = Arc::new((Mutex::new(Vec::<(String, Vec<String>, u32, u32)>::new()), std::sync::Condvar::new()));
        let (done_tx, done_rx) = channel();
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build();
        let _ = std::fs::create_dir_all(thumb_dir());
        trim_thumb_dir();
        for _ in 0..6 {
            let (jobs, done_tx, ctx, agent) = (jobs.clone(), done_tx.clone(), ctx.clone(), agent.clone());
            thread::spawn(move || loop {
                // Newest request first: what's on screen now beats what you scrolled past.
                let (key, urls, w, h) = {
                    let (lock, cv) = &*jobs;
                    let mut q = lock.lock().unwrap();
                    while q.is_empty() {
                        q = cv.wait(q).unwrap();
                    }
                    q.pop().unwrap()
                };
                let img = urls.iter().find_map(|u| download_thumb(&agent, u, w, h));
                if done_tx.send((key, img)).is_err() {
                    break;
                }
                ctx.request_repaint();
            });
        }
        Thumbs { cache: HashMap::new(), jobs, done: done_rx, born: HashMap::new(), max }
    }

    /// Get a thumbnail texture (or start downloading it). `vertical` = shorts style.
    fn get(&mut self, v: &Video, vertical: bool, now: f64) -> Option<TextureId> {
        self.get_px(v, vertical, if vertical { 180 } else { 320 }, now)
    }

    /// A thumbnail made sharp for a card `px` screen pixels wide.
    fn get_px(&mut self, v: &Video, vertical: bool, px: u32, now: f64) -> Option<TextureId> {
        let px = px.clamp(64, 1280); // exactly the card's size, so the graphics card doesn't have to blur it
        let key = format!("{}{}@{px}", v.id, if vertical { "v" } else { "" });
        if let Some(entry) = self.cache.get_mut(&key) {
            entry.1 = now;
            return entry.0.as_ref().map(|t| t.id());
        }
        let base = format!("https://i.ytimg.com/vi/{}", v.id);
        let webp = format!("https://i.ytimg.com/vi_webp/{}", v.id);
        // The big pictures YouTube itself shows (WebP is about half the download), then smaller ones if a video has none.
        let (urls, w, h) = if vertical {
            (vec![format!("{base}/oardefault.jpg"), format!("{base}/hqdefault.jpg")], px, px * 16 / 9)
        } else if px <= 320 {
            (vec![format!("{webp}/mqdefault.webp"), format!("{base}/mqdefault.jpg")], px, px * 9 / 16)
        } else {
            (vec![format!("{webp}/hq720.webp"), format!("{base}/hq720.jpg"), format!("{base}/hqdefault.jpg"), format!("{base}/mqdefault.jpg")], px, px * 9 / 16)
        };
        self.get_urls(key, urls, w, h, now)
    }

    /// Get any image by URL (tries each URL in order), shrunk to fit w×h.
    fn get_urls(&mut self, key: String, urls: Vec<String>, w: u32, h: u32, now: f64) -> Option<TextureId> {
        if let Some(entry) = self.cache.get_mut(&key) {
            entry.1 = now;
            return entry.0.as_ref().map(|t| t.id());
        }
        self.cache.insert(key.clone(), (None, now));
        let (lock, cv) = &*self.jobs;
        let mut q = lock.lock().unwrap();
        q.push((key, urls, w, h));
        // Scrolled far? Forget the oldest waiting pictures; they're asked for again if they come back on screen.
        if q.len() > 48 {
            let n = q.len() - 48;
            let old: Vec<_> = q.drain(..n).collect();
            for (k, ..) in old {
                self.cache.remove(&k);
            }
        }
        cv.notify_one();
        None
    }

    /// Pixel size of a loaded picture.
    fn size_of(&self, key: &str) -> Option<[usize; 2]> {
        self.cache.get(key)?.0.as_ref().map(|t| t.size())
    }

    /// How far a picture has faded in (0..1), 0.3 s after it arrived.
    fn fade(&self, id: TextureId, now: f64) -> f32 {
        self.born.get(&id).map_or(1.0, |b| ((now - b) / 0.3).clamp(0.0, 1.0) as f32)
    }

    /// Turn finished downloads into textures; forget the least recently shown ones.
    fn update(&mut self, ctx: &egui::Context) {
        while let Ok((key, img)) = self.done.try_recv() {
            if let (Some(entry), Some(img)) = (self.cache.get_mut(&key), img) {
                let tex = ctx.load_texture(&key, img, egui::TextureOptions::LINEAR);
                self.born.insert(tex.id(), ctx.input(|i| i.time));
                entry.0 = Some(tex);
            }
        }
        if self.cache.len() > self.max {
            let mut by_age: Vec<(String, f64)> = self.cache.iter().map(|(k, e)| (k.clone(), e.1)).collect();
            by_age.sort_by(|a, b| a.1.total_cmp(&b.1));
            let extra = self.cache.len() - self.max;
            for (k, _) in by_age.into_iter().take(extra) {
                if let Some((Some(t), _)) = self.cache.remove(&k) {
                    self.born.remove(&t.id());
                } // dropping the texture frees its memory
            }
        }
    }
}

/// A picture that fades in smoothly when it has just arrived.
fn fade_image(thumbs: &Thumbs, ui: &egui::Ui, id: TextureId, rect: Rect, now: f64) -> egui::Image<'static> {
    let a = thumbs.fade(id, now);
    if a < 1.0 {
        ui.ctx().request_repaint(); // keep going until it's fully shown
    }
    egui::Image::from_texture(egui::load::SizedTexture::new(id, rect.size())).tint(Color32::from_white_alpha((a * 255.0) as u8))
}

fn download_thumb(agent: &ureq::Agent, url: &str, w: u32, h: u32) -> Option<ColorImage> {
    // Saved on disk, so pictures show instantly next time.
    let file = thumb_dir().join(&sha256_hex(url.as_bytes())[..32]);
    let (bytes, fresh) = match std::fs::read(&file) {
        Ok(b) if !b.is_empty() => (b, false),
        _ => {
            let resp = agent.get(url).call().ok()?;
            let mut bytes = Vec::new();
            resp.into_reader().take(3_000_000).read_to_end(&mut bytes).ok()?;
            (bytes, true)
        }
    };
    let img = image::load_from_memory(&bytes).ok()?;
    if img.width() <= 120 && url.contains("ytimg.com/vi") {
        return None; // YouTube's grey "no picture" stand-in for a video: try the next size
    }
    if fresh {
        let tmp = file.with_extension("part");
        if std::fs::write(&tmp, &bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &file);
        }
    }
    if w == 0 || h == 0 {
        let img = img.to_rgba8(); // keep as it is (seek-bar preview sheets)
        return Some(ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()));
    }
    // Cut to the card's shape (old 4:3 pictures have black bars), then shrink smoothly to exactly the card's size.
    let (iw, ih) = (img.width(), img.height());
    let want = w as f64 / h as f64;
    let img = if (iw as f64 / ih as f64) < want - 0.02 {
        let ch = ((iw as f64 / want).round() as u32).min(ih);
        img.crop_imm(0, (ih - ch) / 2, iw, ch)
    } else if (iw as f64 / ih as f64) > want + 0.02 {
        let cw = ((ih as f64 * want).round() as u32).min(iw);
        img.crop_imm((iw - cw) / 2, 0, cw, ih)
    } else {
        img
    };
    let img = if img.width() > w { img.resize_exact(w, h, image::imageops::FilterType::CatmullRom) } else { img };
    let img = img.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
}

// ---------- Small helpers ----------

fn fmt_duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

fn fmt_count(n: u64) -> String {
    let (val, suffix) = match n {
        0..=999 => return n.to_string(),
        1_000..=999_999 => (n as f64 / 1e3, "K"),
        1_000_000..=999_999_999 => (n as f64 / 1e6, "M"),
        _ => (n as f64 / 1e9, "B"),
    };
    let s = if val < 10.0 { format!("{val:.1}") } else { format!("{val:.0}") };
    format!("{}{suffix}", s.trim_end_matches(".0"))
}

// ---------- Accounts (RustyTube's own Google login) ----------
//
// RustyTube never sees your password. To sign in, it opens a separate, temporary
// Firefox window just for signing in to Google. When you close that window, RustyTube
// copies the login into its own file (~/.local/share/rustytube/accounts/*.cookies.txt,
// readable only by you) and deletes the temporary browser profile.
// After that, only RustyTube uses the login, so it can't clash with your normal browser.

/// The active account's login file. `None` = signed out.
static COOKIES: Mutex<Option<String>> = Mutex::new(None);
static QUEUE_TEST_TYPED: AtomicBool = AtomicBool::new(false);
static QUEUE_TEST_REWOUND: AtomicBool = AtomicBool::new(false);
static QUEUE_TEST_PANELS: AtomicBool = AtomicBool::new(false);
static QUEUE_TEST_TRANSLATED: AtomicBool = AtomicBool::new(false);
static QUEUE_TEST_SCROLLED2: AtomicBool = AtomicBool::new(false);

/// Small Python helper (uses yt-dlp) for things that need YouTube's own web API.
const HELPER: &str = include_str!("yt_helper.py");

#[derive(Clone, Serialize, Deserialize)]
struct Account {
    #[serde(default)]
    cookie_file: String,
    #[serde(default)]
    label: String, // e.g. "Signed in 11 Dec 2026"
    #[serde(default)]
    name: String,
    #[serde(default)]
    handle: String,
    #[serde(default)]
    photo: String,
}

impl Account {
    fn display_name(&self) -> &str {
        if self.name.is_empty() { &self.label } else { &self.name }
    }
}

/// Who is logged in: (name, @handle, photo url).
type Info = (String, String, String);

fn data_dir() -> PathBuf {
    history_path().parent().map(PathBuf::from).unwrap_or_default()
}

/// Run the helper (see yt_helper.py). `cookies` = an account's login file, or None.
fn run_helper(cookies: Option<&str>, mode: &str, video: &str, text: &str, extra: Option<&str>) -> Result<serde_json::Value, String> {
    let req = serde_json::json!({ "mode": mode, "cookies": cookies, "video": video, "text": text, "extra": extra }).to_string();
    helper_raw(&req)
}

fn helper_raw(req: &str) -> Result<serde_json::Value, String> {
    let out = os::tool("python3")
        .args(["-I", "-c", HELPER, req])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run python3: {e}"))?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| "The YouTube helper gave no answer.".to_string())?;
    learn_emojis(&v["emojis"]);
    if v["ok"].as_bool() == Some(true) {
        return Ok(v);
    }
    let e = v["error"].as_str().unwrap_or("unknown error");
    Err(if e == "nologin" {
        "This account is signed out. Remove it and sign in again.".into()
    } else {
        e.trim_start_matches("ERROR: ").to_string()
    })
}

/// Ask YouTube which account a login file belongs to.
fn account_info(cookie_file: &str) -> Result<Info, String> {
    let v = run_helper(Some(cookie_file), "whoami", "", "", None)?;
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    Ok((s("name"), s("handle"), s("photo")))
}

/// Meta Quest: where you can put a cookies.txt with SideQuest (the app's own folder on the Quest's storage).
fn quest_cookie_file() -> PathBuf {
    PathBuf::from(std::env::var_os("RUSTYTUBE_ANDROID_EXTERNAL").unwrap_or_default()).join("cookies.txt")
}

/// Keep a login that came from a PC (or a cookies.txt) as a new account. Asks YouTube who it is
/// if the name didn't come with it.
fn save_sent_login(l: &link::Login) -> Result<Account, String> {
    if !l.cookies.contains("youtube.com") {
        return Err("That isn't a YouTube login.".into());
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let cookie_file = data_dir().join("accounts").join(format!("{stamp}.cookies.txt"));
    let _ = std::fs::create_dir_all(cookie_file.parent().unwrap());
    std::fs::write(&cookie_file, &l.cookies).map_err(|e| format!("Couldn't save the login: {e}"))?;
    os::make_private(&cookie_file);
    let path = cookie_file.to_string_lossy().to_string();
    let (name, handle, photo) = if l.name.is_empty() { account_info(&path).unwrap_or_default() } else { (l.name.clone(), l.handle.clone(), l.photo.clone()) };
    Ok(Account { cookie_file: path, label: "Signed in from your PC".into(), name, handle, photo })
}

/// The whole sign-in: open a temporary Firefox window, wait for it to close,
/// copy the login into a new file and check who it is. Runs on a background thread.
fn sign_in_flow() -> Result<Account, String> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let profile = data_dir().join(format!("signin-{stamp}"));
    let cookie_file = data_dir().join("accounts").join(format!("{stamp}.cookies.txt"));
    std::fs::create_dir_all(&profile).map_err(|e| format!("Couldn't create a folder: {e}"))?;
    // Keep the temporary Firefox quiet: no welcome pages or "make default browser" questions.
    let prefs = [
        ("browser.shell.checkDefaultBrowser", "false"),
        ("browser.aboutwelcome.enabled", "false"),
        ("browser.startup.homepage_override.mstone", "\"ignore\""),
        ("startup.homepage_welcome_url", "\"\""),
        ("datareporting.policy.dataSubmissionPolicyBypassNotification", "true"),
        ("toolkit.telemetry.reportingpolicy.firstRun", "false"),
        ("browser.tabs.warnOnClose", "false"),
    ];
    let user_js: String = prefs.iter().map(|(k, v)| format!("user_pref(\"{k}\", {v});\n")).collect();
    let _ = std::fs::write(profile.join("user.js"), user_js);

    let url = "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fwww.youtube.com%2F";
    SIGNIN_DONE.store(false, Ordering::Relaxed);
    let child = os::tool("firefox")
        .args(["--no-remote", "--new-instance", "--profile"])
        .arg(&profile)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let result = (|| {
        let mut child = child.map_err(|e| format!("Couldn't open Firefox: {e}"))?;
        // Wait until you're signed in (YouTube's login cookie appears), you press
        // "I've signed in", or the window closes. Firefox can keep running after its
        // window is closed, so don't rely on it quitting by itself.
        let mut ticks = 0u32;
        loop {
            if child.try_wait().ok().flatten().is_some() {
                break;
            }
            ticks += 1;
            let check = ticks % 6 == 0; // every 3 seconds
            if SIGNIN_DONE.load(Ordering::Relaxed) || (check && profile_signed_in(&profile)) {
                thread::sleep(Duration::from_secs(2)); // let the page finish saving
                os::stop_pid(child.id());
                for _ in 0..40 {
                    if child.try_wait().ok().flatten().is_some() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(250));
                }
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            thread::sleep(Duration::from_millis(500));
        }
        let req = serde_json::json!({ "mode": "export", "cookies": cookie_file.to_string_lossy(), "profile": profile.to_string_lossy() }).to_string();
        helper_raw(&req)?;
        let file = cookie_file.to_string_lossy().into_owned();
        let (name, handle, photo) = account_info(&file)
            .map_err(|_| "You didn't finish signing in (or closed the window too early). Try again.".to_string())?;
        let today = fmt_date(&chrono_today());
        Ok(Account { cookie_file: file, label: format!("Signed in {today}"), name, handle, photo })
    })();
    // The temporary browser profile holds a copy of the login: always delete it.
    let _ = std::fs::remove_dir_all(&profile);
    if result.is_err() {
        let _ = std::fs::remove_file(&cookie_file);
    }
    result
}

/// Set by the "I've signed in" button to finish the sign-in early.
static SIGNIN_DONE: AtomicBool = AtomicBool::new(false);

/// Has the temporary sign-in browser got a YouTube login yet? (Only checks cookie names.)
fn profile_signed_in(profile: &std::path::Path) -> bool {
    // Reads a copy, because Firefox may lock the real file while it runs.
    const CHECK: &str = "import sqlite3,sys,shutil,tempfile,os\nt=tempfile.mkdtemp()\ntry:\n for x in ('','-wal'):\n  if os.path.exists(sys.argv[1]+x): shutil.copy(sys.argv[1]+x,t+'/c.sqlite'+x)\n c=sqlite3.connect(t+'/c.sqlite')\n print(c.execute(\"select count(*) from moz_cookies where name='LOGIN_INFO' and host like '%youtube.com'\").fetchone()[0])\nexcept Exception:\n print(0)\nshutil.rmtree(t,ignore_errors=True)";
    os::tool("python3")
        .args(["-I", "-c", CHECK])
        .arg(profile.join("cookies.sqlite"))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| matches!(String::from_utf8_lossy(&o.stdout).trim().parse::<u32>(), Ok(n) if n > 0))
        .unwrap_or(false)
}

/// Today's date as "YYYYMMDD" (without pulling in a date library).
fn chrono_today() -> String {
    let days = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() / 86400).unwrap_or(0) as i64;
    // Civil-from-days algorithm (Howard Hinnant).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}{m:02}{d:02}")
}

#[derive(Default, Serialize, Deserialize)]
struct Config {
    #[serde(default)]
    accounts: Vec<Account>,
    #[serde(default)]
    active: Option<usize>,
    #[serde(default)]
    theme: String,
    #[serde(default)]
    last_dark: String, // for the dark/light switch
    #[serde(default)]
    last_light: String,
    #[serde(default)]
    quality: u32, // 0 = automatic
    #[serde(default)]
    subs: String, // subtitle language you like ("" = off)
    #[serde(default)]
    sponsorblock_off: bool,
    #[serde(default)]
    alerts: bool, // notify about new uploads
    #[serde(default)]
    volume: Option<f64>,
    #[serde(default)]
    ambient_off: bool,
    #[serde(default)]
    tray_off: bool, // closing the window quits instead of going to the tray
    #[serde(default)]
    tray_told: bool, // we've explained the tray once
    #[serde(default)]
    hidden_videos: Vec<String>,
    #[serde(default)]
    hidden_channels: Vec<(String, String)>, // (link, name)
    #[serde(default)]
    blocked: Vec<Blocked>, // channels you never want to see anywhere
    #[serde(default)]
    discord_on: bool, // show what you're watching on Discord
    #[serde(default)]
    discord_id: String, // a different Discord application's id (empty = RustyTube's own, DISCORD_APP_ID)
    #[serde(default)]
    together_name: String, // your name in Watch together rooms
    #[serde(default)]
    together_server: String, // the relay server ("" = https://ntfy.sh)
    #[serde(default)]
    games: Vec<String>, // games you added to the Gaming page yourself
    #[serde(default)]
    autoplay_off: bool,
    #[serde(default)]
    dislikes_off: bool,
    #[serde(default)]
    hover_preview_off: bool, // don't play videos when you point at them
    #[serde(default)]
    live_alerts_off: bool, // no notifications when channels you follow go live
    #[serde(default)]
    notif_seen: HashMap<String, u64>, // per account: the newest bell notification you've seen
    #[serde(default)]
    history_paused: bool, // don't add videos to your history (here or on YouTube)
    #[serde(default)]
    ytdlp_checked: String, // day we last checked for a newer yt-dlp
    #[serde(default)]
    update_mode: String, // RustyTube's own updates: "auto", "" (ask first) or "off"
    #[serde(default)]
    update_checked: String, // day we last checked for a newer RustyTube
    #[serde(default)]
    update_skip: String, // a version you chose to skip
}

impl Config {
    /// "Not interested" / "Don't recommend channel" / blocked.
    fn is_hidden(&self, v: &Video) -> bool {
        self.hidden_videos.contains(&v.id) || (!v.channel_url.is_empty() && self.hidden_channels.iter().any(|(u, _)| *u == v.channel_url)) || is_blocked(&v.channel_url, &v.channel)
    }
}

/// A blocked channel: its link, name, and (once looked up) its permanent id and @handle link.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Blocked {
    url: String,
    name: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    handle: String,
}

/// The blocked list, readable from anywhere (feeds, comments, chat).
static BLOCKED: std::sync::LazyLock<Mutex<Vec<Blocked>>> = std::sync::LazyLock::new(|| Mutex::new(Vec::new()));

/// The "UC…" id in a channel link, if it has one.
fn channel_id_of(url: &str) -> String {
    url.split("/channel/").nth(1).map(|r| r.split(['/', '?']).next().unwrap_or_default().to_string()).filter(|i| i.starts_with("UC")).unwrap_or_default()
}

/// Is this channel (link or, when there's no link, name) blocked?
fn is_blocked(url: &str, name: &str) -> bool {
    let list = BLOCKED.lock().unwrap();
    if list.is_empty() {
        return false;
    }
    let url_l = url.trim_end_matches('/').to_lowercase();
    list.iter().any(|b| {
        (!b.id.is_empty() && url.contains(&b.id))
            || (!url_l.is_empty() && (url_l == b.url.trim_end_matches('/').to_lowercase() || (!b.handle.is_empty() && url_l == b.handle.to_lowercase())))
            || (url.is_empty() && !name.is_empty() && name == b.name)
    })
}

fn config_path() -> PathBuf {
    history_path().with_file_name("config.json")
}

impl Config {
    /// Load settings. Returns true as the second value if old browser-based accounts were dropped.
    fn load() -> (Self, bool) {
        let mut c: Config =
            std::fs::read_to_string(config_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let before = c.accounts.len();
        let active_file = c.active.and_then(|i| c.accounts.get(i)).map(|a| a.cookie_file.clone());
        // Accounts from older versions borrowed a browser's login and have no login file.
        c.accounts.retain(|a| !a.cookie_file.is_empty() && std::path::Path::new(&a.cookie_file).exists());
        let dropped = c.accounts.len() != before;
        c.active = active_file.and_then(|f| c.accounts.iter().position(|a| a.cookie_file == f));
        (c, dropped)
    }
    fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::create_dir_all(config_path().parent().unwrap());
            let _ = std::fs::write(config_path(), s);
        }
    }
    fn current(&self) -> Option<&Account> {
        self.active.and_then(|i| self.accounts.get(i))
    }
}

// ---------- Watch page data (details + comments) ----------

/// One comment (or reply), plus the little bits of screen state that go with it.
#[derive(Clone, Default)]
struct Comment {
    id: String,
    author: String,
    channel: String, // link to the author's channel
    photo: String,
    creator: bool,
    text: String,
    time: String,
    likes: String,       // like count as YouTube shows it ("2.8K")
    likes_liked: String, // the same count including your like
    replies_count: String,
    liked: bool,
    like_action: Option<String>, // what to send YouTube to like it (only when signed in)
    unlike_action: Option<String>,
    reply_params: Option<String>, // what to send YouTube to reply (only when signed in)
    replies_token: Option<String>,
    // On-screen state
    replies: Vec<Comment>,
    replies_open: bool,
    replies_loading: bool,
    more_replies: Option<String>,
    reply_open: bool,
    reply_text: String,
    busy: bool,
}

/// A page of comments (or of replies).
#[derive(Default)]
struct CommentPage {
    comments: Vec<Comment>,
    more: Option<String>,
    create_params: Option<String>,
    off: bool,
    up_next: Option<Video>, // what YouTube would autoplay next
}

fn parse_comment(v: &serde_json::Value) -> Comment {
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let o = |k: &str| v[k].as_str().filter(|x| !x.is_empty()).map(String::from);
    Comment {
        id: s("id"),
        author: s("author"),
        channel: s("channel"),
        photo: s("photo"),
        creator: v["creator"].as_bool().unwrap_or(false),
        text: s("text"),
        time: s("time"),
        likes: s("likes"),
        likes_liked: s("likes_liked"),
        replies_count: s("replies"),
        liked: v["liked"].as_bool().unwrap_or(false),
        like_action: o("like_action"),
        unlike_action: o("unlike_action"),
        reply_params: o("reply_params"),
        replies_token: o("replies_token"),
        ..Default::default()
    }
}

/// Load comments for a video. `token` = next page, or a comment's replies.
fn fetch_comments(cookies: Option<String>, video: &str, token: Option<String>) -> Result<CommentPage, String> {
    let v = run_helper(cookies.as_deref(), "comments", video, "", token.as_deref())?;
    Ok(CommentPage {
        comments: v["comments"].as_array().map(|a| a.iter().map(parse_comment).collect()).unwrap_or_default(),
        more: v["more"].as_str().map(String::from),
        create_params: v["create_params"].as_str().map(String::from),
        off: v["off"].as_bool().unwrap_or(false),
        up_next: v["up_next"]["id"].as_str().map(|id| Video {
            id: id.to_string(),
            title: v["up_next"]["title"].as_str().unwrap_or_default().to_string(),
            channel: v["up_next"]["channel"].as_str().unwrap_or_default().to_string(),
            channel_url: String::new(),
            duration: None,
            views: None,
            short: false,
            file: String::new(),
            live: false,
        }),
    })
}

/// Find a comment (or reply) by id.
fn find_comment<'a>(list: &'a mut [Comment], id: &str) -> Option<&'a mut Comment> {
    for c in list {
        if c.id == id {
            return Some(c);
        }
        if let Some(r) = find_comment(&mut c.replies, id) {
            return Some(r);
        }
    }
    None
}

struct Details {
    title: String,
    channel: String,
    channel_url: String,
    subs: Option<u64>,
    views: Option<u64>,
    likes: Option<u64>,
    date: String,
    description: String,
    media: Media,
    live: bool,
    replay: bool, // a past live stream (may have a chat replay)
}

/// "20211012" -> "12 Oct 2021"
fn fmt_date(d: &str) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    if d.len() != 8 {
        return String::new();
    }
    let m: usize = d[4..6].parse().unwrap_or(1);
    let day: u32 = d[6..8].parse().unwrap_or(1);
    format!("{day} {} {}", MONTHS[m.clamp(1, 12) - 1], &d[..4])
}

/// Video details (title, views, description...) from yt-dlp.
fn fetch_details(id: &str) -> Result<Details, String> {
    let out = os::tool("yt-dlp")
        .args(["-J", "--skip-download", "--no-warnings"])
        .arg(format!("https://www.youtube.com/watch?v={id}"))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run yt-dlp: {e}"))?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| {
        let err = String::from_utf8_lossy(&out.stderr);
        err.lines().filter(|l| l.contains("ERROR")).last().unwrap_or("Couldn't load this video's details.").trim_start_matches("ERROR: ").to_string()
    })?;
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    Ok(Details {
        title: s("title"),
        channel: s("channel"),
        channel_url: if s("uploader_url").is_empty() { s("channel_url") } else { s("uploader_url") },
        subs: v["channel_follower_count"].as_u64(),
        views: v["view_count"].as_u64(),
        likes: v["like_count"].as_u64(),
        date: fmt_date(&s("upload_date")),
        description: s("description"),
        media: {
            let mut m = parse_media(&v);
            if m.live {
                if let Some((piece, window)) = live_timing(&v) {
                    m.live_piece = piece;
                    m.live_window = window;
                }
            }
            m
        },
        live: v["is_live"].as_bool() == Some(true),
        replay: matches!(v["live_status"].as_str(), Some("was_live" | "post_live")),
    })
}

/// The video currently open on the watch page.
struct Watch {
    video: Video,
    details: Option<Result<Details, String>>,
    comments: Option<Result<CommentPage, String>>,
    more_loading: bool,
    liked: Option<bool>, // None = unknown / not signed in
    like_busy: bool,
    subscribed: Option<bool>, // None = unknown / not signed in / no button for this channel
    sub_busy: bool,
    sub_confirm: bool, // showing "Unsubscribe?"
    show_more: bool,
    up_next: Option<Video>,
    comments_new: bool, // comments sorted newest first
    dislikes: Option<u64>,
}

/// The open video's title, from its details if they've loaded.
fn details_title(w: &Option<Watch>) -> String {
    w.as_ref().and_then(|w| w.details.as_ref()).and_then(|d| d.as_ref().ok()).map(|d| d.title.clone()).unwrap_or_default()
}

/// Round photo from a URL, or a coloured circle with a letter while it loads.
fn round_photo(ui: &mut egui::Ui, thumbs: &mut Thumbs, url: &str, letter_from: &str, size: f32, now: f64) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let tex = if url.is_empty() { None } else { thumbs.get_urls(format!("photo:{url}"), vec![url.to_string()], 88, 88, now) };
    match tex {
        Some(id) => {
            fade_image(thumbs, ui, id, rect, now)
                .corner_radius(rr((size / 2.0) as u8))
                .paint_at(ui, rect);
        }
        None => {
            let hue = letter_from.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32)) % 360;
            let color: Color32 = egui::ecolor::Hsva::new(hue as f32 / 360.0, 0.55, 0.75, 1.0).into();
            ui.painter().circle_filled(rect.center(), size / 2.0, color);
            let letter = letter_from.trim_start_matches('@').chars().next().unwrap_or('?').to_uppercase().to_string();
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, letter, FontId::proportional(size * 0.5), Color32::WHITE);
        }
    }
    resp
}

// ---------- Emojis (YouTube's own and normal ones, shown as pictures) ----------

#[derive(Clone, Deserialize, Default)]
struct EmojiItem {
    e: String, // what goes in the text: the emoji, or ":shortcut:"
    u: String, // its picture
    #[serde(default)]
    t: String, // search words
}

#[derive(Deserialize)]
struct EmojiCat {
    title: String,
    items: Vec<EmojiItem>,
}

/// The emoji picker's lists.
#[derive(Deserialize)]
struct EmojiBook {
    glob: Vec<EmojiItem>, // YouTube's own
    cats: Vec<EmojiCat>,  // normal emojis by kind
}

#[derive(Default)]
struct EmojiMaps {
    custom: HashMap<String, String>, // ":shortcut:" -> picture
    uni: HashMap<String, String>,    // normal emoji -> picture
    longest: usize,                  // longest normal emoji, in characters
    version: u64,                    // changes when new emojis arrive
}

static EMOJI: std::sync::LazyLock<Mutex<EmojiMaps>> = std::sync::LazyLock::new(Default::default);
static EMOJI_BOOK: Mutex<Option<Arc<EmojiBook>>> = Mutex::new(None);

/// Remember emoji pictures a helper answer mentioned (":shortcut:" -> picture).
fn learn_emojis(v: &serde_json::Value) {
    let Some(m) = v.as_object().filter(|m| !m.is_empty()) else { return };
    let mut e = EMOJI.lock().unwrap();
    let mut new = false;
    for (k, u) in m {
        if let Some(u) = u.as_str().filter(|u| !u.is_empty()) {
            if e.custom.get(k).map(String::as_str) != Some(u) {
                e.custom.insert(k.clone(), u.to_string());
                new = true;
            }
        }
    }
    if new {
        e.version += 1;
    }
}

/// Load the emoji picker's lists (saved for two weeks), in the background.
fn load_emoji_book(ctx: egui::Context) {
    thread::spawn(move || {
        let file = thumb_dir().with_file_name("emojis.json");
        let fresh = std::fs::metadata(&file).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a < Duration::from_secs(14 * 86400)));
        let saved = fresh.then(|| std::fs::read_to_string(&file).ok()).flatten().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
        let v = match saved {
            Some(v) => v,
            None => match run_helper(None, "emojis", "", "", None) {
                Ok(v) => {
                    let _ = std::fs::write(&file, v.to_string());
                    v
                }
                Err(_) => match std::fs::read_to_string(&file).ok().and_then(|s| serde_json::from_str(&s).ok()) {
                    Some(v) => v, // an old list beats none
                    None => return,
                },
            },
        };
        let Ok(book) = serde_json::from_value::<EmojiBook>(v.clone()) else { return };
        {
            let mut e = EMOJI.lock().unwrap();
            for g in &book.glob {
                e.custom.entry(g.e.clone()).or_insert_with(|| g.u.clone());
            }
            if let Some(all) = v["all"].as_object() {
                for (k, u) in all {
                    if let Some(u) = u.as_str() {
                        e.longest = e.longest.max(k.chars().count());
                        e.uni.insert(k.clone(), u.to_string());
                    }
                }
            }
            e.version += 1;
        }
        *EMOJI_BOOK.lock().unwrap() = Some(Arc::new(book));
        ctx.request_repaint();
    });
}

/// A piece of text: words, or an emoji picture.
enum Seg {
    T(String),
    I(String, String), // picture, the text it stands for
    Z(String),         // joiner leftovers: kept (so typing works) but not shown
}

/// Split text into words and emoji pictures.
fn split_emojis(text: &str, m: &EmojiMaps) -> Vec<Seg> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut i = 0;
    let flush = |buf: &mut String, out: &mut Vec<Seg>| {
        if !buf.is_empty() {
            out.push(Seg::T(std::mem::take(buf)));
        }
    };
    while i < chars.len() {
        let (b, ch) = chars[i];
        // YouTube's own emojis: ":shortcut:"
        if ch == ':' {
            let rest = &text[b + 1..];
            if let Some(end) = rest.find(|c: char| c == ':' || c.is_whitespace()).filter(|&e| e > 0 && e < 80 && rest[e..].starts_with(':')) {
                let tok = &text[b..b + end + 2];
                if let Some(u) = m.custom.get(tok) {
                    flush(&mut buf, &mut out);
                    out.push(Seg::I(u.clone(), tok.to_string()));
                    i += tok.chars().count();
                    continue;
                }
            }
        }
        // Normal emojis (longest match first, so 👍🏽 beats 👍)
        if ch as u32 >= 0x2000 && !m.uni.is_empty() {
            let mut found = None;
            for n in (1..=m.longest.min(chars.len() - i)).rev() {
                let end = chars.get(i + n).map_or(text.len(), |c| c.0);
                let s = &text[b..end];
                let u = m.uni.get(s).or_else(|| if s.contains('\u{fe0f}') { m.uni.get(&s.replace('\u{fe0f}', "")) } else { None });
                if let Some(u) = u {
                    found = Some((n, u.clone(), s.to_string()));
                    break;
                }
            }
            if let Some((n, u, s)) = found {
                flush(&mut buf, &mut out);
                out.push(Seg::I(u, s));
                i += n;
                continue;
            }
            if ch == '\u{fe0f}' || ch == '\u{200d}' {
                flush(&mut buf, &mut out);
                out.push(Seg::Z(ch.to_string())); // leftover joiners would show as boxes
                i += 1;
                continue;
            }
        }
        buf.push(ch);
        i += 1;
    }
    flush(&mut buf, &mut out);
    out
}

thread_local! {
    static SEGS: std::cell::RefCell<(u64, HashMap<String, std::rc::Rc<Vec<Seg>>>)> = std::cell::RefCell::new((0, HashMap::new()));
    static EMOJI_IMGS: std::cell::RefCell<Option<Thumbs>> = const { std::cell::RefCell::new(None) };
}

/// The pieces of a text (remembered, so long chats stay fast).
fn emoji_segs(text: &str) -> std::rc::Rc<Vec<Seg>> {
    SEGS.with(|c| {
        let mut c = c.borrow_mut();
        let Ok(m) = EMOJI.try_lock() else { return std::rc::Rc::new(vec![Seg::T(text.to_string())]) };
        if c.0 != m.version || c.1.len() > 3000 {
            c.0 = m.version;
            c.1.clear();
        }
        if let Some(s) = c.1.get(text) {
            return s.clone();
        }
        let s = std::rc::Rc::new(split_emojis(text, &m));
        c.1.insert(text.to_string(), s.clone());
        s
    })
}

/// Draw an emoji picture (or a faint dot while it downloads).
fn paint_emoji(p: &egui::Painter, url: &str, rect: Rect) {
    let now = p.ctx().input(|i| i.time);
    let tex = EMOJI_IMGS.with(|t| t.borrow_mut().as_mut().and_then(|t| t.get_urls(format!("emoji:{url}"), vec![url.to_string()], 48, 48, now)));
    match tex {
        Some(id) => {
            p.image(id, rect, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
        None => {
            p.circle_filled(rect.center(), rect.width() * 0.3, tc().sub.gamma_multiply(0.25));
        }
    }
}

/// Lay out text with a gap where each emoji picture goes. Also returns (text piece, picture) for each gap.
/// A chat name shown before a message: colours (YouTube's: owner, moderator, member) and a member badge.
struct NameTag<'a> {
    name: &'a str,
    color: Color32,
    bg: Color32,
    badge: &'a str, // picture link, or ""
}

fn emoji_job(text: &str, size: f32, color: Color32, prefix: Option<&NameTag>, wrap: f32) -> (LayoutJob, Vec<(u32, String)>) {
    let segs = emoji_segs(text);
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    let px = emoji_px(size);
    let hidden = TextFormat { font_id: FontId::proportional(0.5), color: Color32::TRANSPARENT, ..Default::default() };
    let normal = TextFormat { font_id: FontId::proportional(size), color, ..Default::default() };
    let mut pics = Vec::new();
    if let Some(tag) = prefix {
        if !tag.badge.is_empty() {
            pics.push((job.sections.len() as u32, tag.badge.to_string()));
            job.append("·", px + 2.0, TextFormat { line_height: Some(px + 3.0), ..hidden.clone() });
        }
        job.append(tag.name, 0.0, TextFormat { font_id: FontId::proportional(size - 0.5), color: tag.color, background: tag.bg, ..Default::default() });
        job.append("  ", 0.0, TextFormat { font_id: FontId::proportional(size - 0.5), ..Default::default() });
    }
    for s in segs.iter() {
        match s {
            Seg::T(t) => job.append(t, 0.0, normal.clone()),
            Seg::Z(t) => job.append(t, 0.0, hidden.clone()),
            Seg::I(url, alt) => {
                let first = alt.chars().next().map_or(0, |c| c.len_utf8());
                pics.push((job.sections.len() as u32, url.clone()));
                // Room for the picture goes before its first character; its characters take (almost) no room.
                job.append(&alt[..first], px + 2.0, TextFormat { line_height: Some(px + 3.0), ..hidden.clone() });
                if alt.len() > first {
                    job.append(&alt[first..], 0.0, hidden.clone());
                }
            }
        }
    }
    (job, pics)
}

fn emoji_px(size: f32) -> f32 {
    (size * 1.4).round()
}

/// Paint the pictures into a laid-out text's emoji gaps.
fn paint_job_emojis(p: &egui::Painter, galley: &egui::Galley, origin: egui::Pos2, pics: &[(u32, String)], size: f32) {
    if pics.is_empty() {
        return;
    }
    let px = emoji_px(size);
    for row in &galley.rows {
        let mut last = u32::MAX;
        for g in &row.glyphs {
            if g.section_index == last {
                continue; // only the first character of each gap
            }
            last = g.section_index;
            if let Some((_, url)) = pics.iter().find(|(sec, _)| *sec == g.section_index) {
                let cy = origin.y + row.rect.center().y;
                paint_emoji(p, url, Rect::from_min_size(egui::pos2(origin.x + g.pos.x - px - 1.0, cy - px / 2.0), Vec2::splat(px)));
            }
        }
    }
}

/// Text with emojis drawn as pictures, like YouTube. `prefix` = a name before it (live chat).
fn emoji_label(ui: &mut egui::Ui, text: &str, size: f32, color: Color32, prefix: Option<&NameTag>) -> egui::Response {
    let (job, pics) = emoji_job(text, size, color, prefix, ui.available_width());
    if pics.is_empty() {
        return ui.add(egui::Label::new(job).wrap().sense(Sense::click()));
    }
    let galley = ui.fonts(|f| f.layout_job(job));
    let (rect, resp) = ui.allocate_exact_size(galley.size(), Sense::click());
    if ui.is_rect_visible(rect) {
        ui.painter().galley(rect.min, galley.clone(), color);
        paint_job_emojis(ui.painter(), &galley, rect.min, &pics, size);
    }
    resp
}

// ---------- Translation (Google Translate, the free web version) ----------

static TRANSLATE: std::sync::OnceLock<(Mutex<Sender<Msg>>, egui::Context)> = std::sync::OnceLock::new();

thread_local! {
    // original text -> None while translating, then the translation (or why not)
    static TRANSLATED: std::cell::RefCell<HashMap<String, Option<Result<String, String>>>> = std::cell::RefCell::new(HashMap::new());
}

/// Your language, from the system (e.g. "en").
fn my_language() -> String {
    let l = std::env::var("LANG").unwrap_or_default();
    let l: String = l.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if l.len() == 2 { l } else { "en".into() }
}

/// Start translating a text into your language (shown by `translation_ui`).
fn translate(text: &str) {
    let Some((tx, ctx)) = TRANSLATE.get() else { return };
    TRANSLATED.with(|t| t.borrow_mut().insert(text.to_string(), None));
    let (tx, ctx, text) = (tx.lock().unwrap().clone(), ctx.clone(), text.to_string());
    thread::spawn(move || {
        let lang = my_language();
        let url = format!("https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl={lang}&dt=t&q={}", url_encode(&text));
        let r = ureq::get(&url)
            .timeout(Duration::from_secs(8))
            .call()
            .map_err(|_| "Couldn't reach Google Translate.".to_string())
            .and_then(|r| r.into_string().ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).ok_or(()).map_err(|_| "Google Translate gave no answer.".to_string()))
            .and_then(|v| {
                if v[2].as_str() == Some(lang.as_str()) {
                    return Err("This is already in your language.".into());
                }
                let t: String = v[0].as_array().into_iter().flatten().filter_map(|p| p[0].as_str()).collect();
                if t.trim().is_empty() {
                    Err("Couldn't translate this.".into())
                } else if t.trim() == text.trim() {
                    Err("This is already in your language.".into())
                } else {
                    Ok(t)
                }
            });
        let _ = tx.send(Msg::Translated(text, r));
        ctx.request_repaint();
    });
}

fn is_translated(text: &str) -> bool {
    TRANSLATED.with(|t| t.borrow().contains_key(text))
}

fn forget_translation(text: &str) {
    TRANSLATED.with(|t| t.borrow_mut().remove(text));
}

/// The translation of a text, if you asked for one.
fn translation_ui(ui: &mut egui::Ui, text: &str, size: f32) {
    let Some(t) = TRANSLATED.with(|t| t.borrow().get(text).cloned()) else { return };
    match t {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Translating…").size(size - 1.5).color(tc().sub));
            });
        }
        Some(Ok(t)) => {
            ui.label(RichText::new("🌐 Translated").size(size - 2.5).color(tc().sub));
            emoji_label(ui, &t, size, tc().text.gamma_multiply(0.85), None);
        }
        Some(Err(e)) => {
            ui.label(RichText::new(format!("🌐 {e}")).size(size - 2.0).color(tc().sub));
        }
    }
}

/// A text box that shows emojis as pictures while you type.
fn emoji_edit(ui: &mut egui::Ui, text: &mut String, multiline: bool, size: f32, setup: impl FnOnce(egui::TextEdit<'_>) -> egui::TextEdit<'_>) -> egui::Response {
    let mut layouter = move |ui: &egui::Ui, text: &str, wrap: f32| {
        let (job, _) = emoji_job(text, size, tc().text, None, wrap);
        ui.fonts(|f| f.layout_job(job))
    };
    let edit = if multiline { egui::TextEdit::multiline(text) } else { egui::TextEdit::singleline(text) };
    let out = setup(edit).font(FontId::proportional(size)).layouter(&mut layouter).show(ui);
    let (_, pics) = emoji_job(out.galley.text(), size, tc().text, None, f32::INFINITY);
    paint_job_emojis(&ui.painter().with_clip_rect(out.response.rect.intersect(ui.clip_rect())), &out.galley, out.galley_pos, &pics, size);
    out.response
}

/// A round send button with an arrow.
fn send_button(ui: &mut egui::Ui, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(34.0, 30.0), if enabled { Sense::click() } else { Sense::hover() });
    let fill = if !enabled { tc().sub.gamma_multiply(0.35) } else if resp.hovered() { tc().link.gamma_multiply(0.85) } else { tc().link };
    ui.painter().rect_filled(rect, rr(15), fill);
    let c = rect.center();
    let pts = vec![egui::pos2(c.x - 6.0, c.y - 7.0), egui::pos2(c.x + 8.0, c.y), egui::pos2(c.x - 6.0, c.y + 7.0), egui::pos2(c.x - 3.0, c.y)];
    ui.painter().add(egui::Shape::convex_polygon(pts, tc().bg, egui::Stroke::NONE));
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Send")
    } else {
        resp
    }
}

/// A 😀 button that opens YouTube's emoji picker. Picked emojis are added to `text`.
/// `chan` = the channel's own emojis (live chat), shown first.
fn emoji_picker(ui: &mut egui::Ui, salt: &str, text: &mut String, chan: &[EmojiItem], chan_name: &str) -> bool {
    let id = egui::Id::new(("emoji_picker", salt));
    let (rect, btn) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    if btn.hovered() {
        ui.painter().circle_filled(rect.center(), 14.0, tc().text.gamma_multiply(0.12));
    }
    match EMOJI.lock().unwrap().uni.get("😀").cloned() {
        Some(u) => paint_emoji(ui.painter(), &u, Rect::from_center_size(rect.center(), Vec2::splat(20.0))),
        None => {
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, "😀", FontId::proportional(17.0), tc().sub);
        }
    }
    let btn = btn.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Emoji");
    if btn.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    // Hidden test option: RUSTYTUBE_EMOJI_PICKER=<salt> opens this picker once.
    if std::env::var("RUSTYTUBE_EMOJI_PICKER").is_ok_and(|v| v == salt) && !ui.data(|d| d.get_temp::<bool>(id.with("test")).unwrap_or(false)) && ui.input(|i| i.time) > 12.0 {
        ui.data_mut(|d| d.insert_temp(id.with("test"), true));
        ui.memory_mut(|m| m.open_popup(id));
    }
    let mut picked: Option<String> = None;
    egui::popup_above_or_below_widget(ui, id, &btn, egui::AboveOrBelow::Above, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
        ui.set_width(352.0);
        let (mut q, mut cat): (String, usize) = ui.data(|d| d.get_temp(id.with("state")).unwrap_or_default());
        ui.add(egui::TextEdit::singleline(&mut q).hint_text("🔍  Search emojis").desired_width(f32::INFINITY).margin(Margin::symmetric(8, 5)));
        let book = EMOJI_BOOK.lock().unwrap().clone();
        let Some(book) = book else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Loading emojis…").color(tc().sub));
            });
            return;
        };
        let mut tabs: Vec<(&str, &[EmojiItem])> = Vec::new();
        if !chan.is_empty() {
            tabs.push((chan_name, chan));
        }
        tabs.push(("YouTube", &book.glob));
        for c in &book.cats {
            tabs.push((&c.title, &c.items));
        }
        cat = cat.min(tabs.len() - 1);
        let query = q.trim().to_lowercase();
        if query.is_empty() {
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                for (i, (name, _)) in tabs.iter().enumerate() {
                    if ui.selectable_label(i == cat, RichText::new(*name).size(12.5)).clicked() {
                        cat = i;
                    }
                }
            });
        }
        ui.separator();
        let items: Vec<&EmojiItem> = if query.is_empty() {
            tabs[cat].1.iter().collect()
        } else {
            tabs.iter().flat_map(|t| t.1.iter()).filter(|e| e.t.to_lowercase().contains(&query) || e.e.to_lowercase().contains(&query)).take(450).collect()
        };
        if items.is_empty() {
            ui.label(RichText::new("No emojis found.").color(tc().sub));
        }
        let (per, cell) = (10usize, 34.0);
        let rows = items.len().div_ceil(per);
        egui::ScrollArea::vertical().max_height(260.0).id_salt(id.with(("scroll", cat, query.is_empty()))).show_rows(ui, cell, rows, |ui, range| {
            for r in range {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.0;
                    for e in &items[r * per..((r + 1) * per).min(items.len())] {
                        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(cell), Sense::click());
                        if resp.hovered() {
                            ui.painter().rect_filled(rect, rr(6), tc().text.gamma_multiply(0.12));
                        }
                        paint_emoji(ui.painter(), &e.u, rect.shrink(5.0));
                        let tip = if e.e.starts_with(':') { e.e.clone() } else { e.t.clone() };
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip).clicked() {
                            picked = Some(e.e.clone());
                        }
                    }
                });
            }
        });
        ui.data_mut(|d| d.insert_temp(id.with("state"), (q, cat)));
    });
    let Some(e) = picked else { return false };
    if e.starts_with(':') && !text.is_empty() && !text.ends_with(' ') {
        text.push(' ');
    }
    text.push_str(&e);
    if e.starts_with(':') {
        text.push(' ');
    }
    true
}

/// Things you can do to a comment (handled after drawing).
enum CommentAct {
    Like(String, bool),     // comment id, like?
    SendReply(String),      // comment id being replied to
    LoadReplies(String),    // top-level comment id
    MoreReplies(String),    // top-level comment id
    LoadMore,               // next page of comments
    Channel(String, String), // open the author's channel (link, name)
}

/// Draw one comment with its Like / Reply buttons, reply box and replies.
fn comment_ui(ui: &mut egui::Ui, c: &mut Comment, top: Option<&str>, thumbs: &mut Thumbs, now: f64, signed: bool, acts: &mut Vec<CommentAct>) {
    let is_reply = top.is_some();
    let size = if is_reply { 26.0 } else { 40.0 };
    ui.horizontal_top(|ui| {
        let pic = round_photo(ui, thumbs, &c.photo, &c.author, size, now);
        if !c.channel.is_empty() && pic.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Go to {}'s channel", c.author)).clicked() {
            acts.push(CommentAct::Channel(c.channel.clone(), c.author.clone()));
        }
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.horizontal(|ui| {
                let mut author = RichText::new(&c.author).size(13.0).strong();
                author = if c.creator { author.color(tc().bg).background_color(Color32::from_gray(160)) } else { author.color(tc().text) };
                let name = ui.add(egui::Label::new(author).sense(Sense::click()));
                if !c.channel.is_empty() && name.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    acts.push(CommentAct::Channel(c.channel.clone(), c.author.clone()));
                }
                ui.label(RichText::new(&c.time).size(12.5).color(tc().sub));
            });
            emoji_label(ui, &c.text, 14.0, tc().text, None);
            // Hidden test option: RUSTYTUBE_TRANSLATE_FIRST translates the first comment shown.
            if std::env::var_os("RUSTYTUBE_TRANSLATE_FIRST").is_some() && !QUEUE_TEST_TRANSLATED.swap(true, Ordering::Relaxed) {
                translate(&c.text);
            }
            translation_ui(ui, &c.text, 14.0);

            // Toolbar: 👍 count, Reply
            ui.horizontal(|ui| {
                let count = if c.liked { &c.likes_liked } else { &c.likes };
                let can_like = signed && !c.busy && if c.liked { c.unlike_action.is_some() } else { c.like_action.is_some() };
                let color = if c.liked { tc().link } else { tc().sub };
                let like = egui::Button::new(RichText::new(format!("👍 {count}")).size(12.5).color(color)).frame(false);
                let r = ui.add_enabled(can_like, like);
                let r = if signed { r.on_hover_text(if c.liked { "Unlike" } else { "Like" }) } else { r.on_disabled_hover_text("Sign in to like comments") };
                if r.clicked() {
                    acts.push(CommentAct::Like(c.id.clone(), !c.liked));
                }
                if c.busy {
                    ui.spinner();
                }
                let tr = is_translated(&c.text);
                if ui.add(egui::Button::new(RichText::new(if tr { "Hide translation" } else { "Translate" }).size(12.5).color(tc().sub)).frame(false)).clicked() {
                    if tr {
                        forget_translation(&c.text);
                    } else {
                        translate(&c.text);
                    }
                }
                if signed && c.reply_params.is_some() {
                    if ui.add(egui::Button::new(RichText::new("Reply").size(12.5).color(tc().text)).frame(false)).clicked() {
                        c.reply_open = !c.reply_open;
                        if c.reply_open && is_reply && c.reply_text.is_empty() {
                            c.reply_text = format!("{} ", c.author);
                        }
                    }
                }
            });

            // Reply box
            if c.reply_open {
                let w = ui.available_width().min(700.0);
                emoji_edit(ui, &mut c.reply_text, true, 14.0, |e| e.hint_text("Add a reply…").desired_rows(1).desired_width(w).margin(Margin::symmetric(10, 6)));
                ui.horizontal(|ui| {
                    if c.busy {
                        ui.spinner();
                        ui.label(RichText::new("Posting…").color(tc().sub));
                    } else {
                        emoji_picker(ui, &format!("reply-{}", c.id), &mut c.reply_text, &[], "");
                        let ok = !c.reply_text.trim().is_empty();
                        let send = egui::Button::new(RichText::new(" Reply ").color(tc().bg)).fill(tc().link);
                        if ui.add_enabled(ok, send).clicked() {
                            acts.push(CommentAct::SendReply(c.id.clone()));
                        }
                        if ui.button(" Cancel ").clicked() {
                            c.reply_open = false;
                            c.reply_text.clear();
                        }
                    }
                });
            }

            // Replies (top-level comments only)
            if !is_reply && (c.replies_token.is_some() || !c.replies.is_empty()) {
                let label = if c.replies_open {
                    "⏶ Hide replies".to_string()
                } else if c.replies_count.is_empty() {
                    "⏷ Replies".to_string()
                } else {
                    format!("⏷ {} replies", c.replies_count)
                };
                ui.horizontal(|ui| {
                    let link = egui::Button::new(RichText::new(label).size(13.0).color(tc().link)).frame(false);
                    if ui.add(link).clicked() {
                        c.replies_open = !c.replies_open;
                        if c.replies_open && c.replies.is_empty() && !c.replies_loading {
                            acts.push(CommentAct::LoadReplies(c.id.clone()));
                        }
                    }
                    if c.replies_loading {
                        ui.spinner();
                    }
                });
                if c.replies_open {
                    let top_id = c.id.clone();
                    for r in c.replies.iter_mut() {
                        if is_blocked(&r.channel, "") {
                            continue;
                        }
                        comment_ui(ui, r, Some(&top_id), thumbs, now, signed, acts);
                    }
                    if c.more_replies.is_some() && !c.replies_loading {
                        let more = egui::Button::new(RichText::new("↩ Show more replies").size(13.0).color(tc().link)).frame(false);
                        if ui.add(more).clicked() {
                            acts.push(CommentAct::MoreReplies(top_id));
                        }
                    }
                }
            }
        });
    });
    ui.add_space(if is_reply { 8.0 } else { 14.0 });
}

// ---------- Channel pages ----------

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ChanTab {
    Videos,
    Shorts,
    Live,
    Playlists,
    Posts,
}

impl ChanTab {
    const ALL: [ChanTab; 5] = [ChanTab::Videos, ChanTab::Shorts, ChanTab::Live, ChanTab::Playlists, ChanTab::Posts];
    fn path(self) -> &'static str {
        match self {
            ChanTab::Videos => "videos",
            ChanTab::Shorts => "shorts",
            ChanTab::Live => "streams",
            ChanTab::Playlists => "playlists",
            ChanTab::Posts => "posts",
        }
    }
    fn label(self) -> &'static str {
        match self {
            ChanTab::Videos => "Videos",
            ChanTab::Shorts => "Shorts",
            ChanTab::Live => "Live",
            ChanTab::Playlists => "Playlists",
            ChanTab::Posts => "Posts",
        }
    }
}

#[derive(Clone, Default)]
struct ChannelInfo {
    id: String, // UC...
    name: String,
    handle: String,
    subs: Option<u64>,
    description: String,
    avatar: String,
    banner: String,
}

/// The channel page that is open.
struct ChannelView {
    url: String,  // https://www.youtube.com/@name or /channel/UC...
    name: String, // known before the info loads
    tab: ChanTab,
    info: Option<Result<ChannelInfo, String>>,
    feeds: HashMap<ChanTab, Feed>,
    subscribed: Option<bool>, // None = unknown / signed out
    sub_busy: bool,
    sub_confirm: bool,
    show_about: bool,
    back: Page,
    posts: Option<Result<Vec<Post>, String>>,
    posts_more: Option<String>,
    posts_loading: bool,
}

/// A channel's post (text, pictures, a poll or a video).
#[derive(Clone)]
struct Post {
    author: String,
    photo: String,
    text: String,
    time: String,
    likes: String,
    images: Vec<String>,
    poll: Option<(String, Vec<(String, String, Option<f64>)>)>, // total votes, (choice, percent, share)
    video: Option<Video>,
}

fn parse_posts(v: &serde_json::Value) -> Vec<Post> {
    v["posts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            let s = |k: &str| p[k].as_str().unwrap_or_default().to_string();
            Post {
                author: s("author"),
                photo: s("photo"),
                text: s("text"),
                time: s("time"),
                likes: s("likes"),
                images: p["images"].as_array().into_iter().flatten().filter_map(|i| i.as_str().map(String::from)).collect(),
                poll: p["poll"].as_object().map(|pl| {
                    let choices = pl.get("choices").and_then(|c| c.as_array()).into_iter().flatten();
                    (
                        pl.get("total").and_then(|t| t.as_str()).unwrap_or_default().to_string(),
                        choices.map(|c| (c["text"].as_str().unwrap_or_default().to_string(), c["pct"].as_str().unwrap_or_default().to_string(), c["ratio"].as_f64())).collect(),
                    )
                }),
                video: p["video"]["id"].as_str().map(|id| Video {
                    id: id.to_string(),
                    title: p["video"]["title"].as_str().unwrap_or_default().to_string(),
                    channel: p["video"]["channel"].as_str().unwrap_or_default().to_string(),
                    channel_url: String::new(),
                    duration: None,
                    views: None,
                    short: false,
                    file: String::new(),
                    live: false,
                }),
            }
        })
        .collect()
}

/// A list of channel posts. Returns a video to open, or `Some(None)` to load more.
fn posts_ui(ui: &mut egui::Ui, posts: &[Post], more: bool, loading: bool, thumbs: &mut Thumbs, now: f64) -> Option<Option<Video>> {
    let mut act = None;
    let width = ui.available_width().min(720.0);
    for p in posts {
        egui::Frame::default().fill(tc().raised).corner_radius(rr(12)).inner_margin(Margin::same(14)).show(ui, |ui| {
            ui.set_width(width - 28.0);
            ui.horizontal(|ui| {
                round_photo(ui, thumbs, &p.photo, &p.author, 36.0, now);
                ui.vertical(|ui| {
                    ui.label(RichText::new(&p.author).strong().color(tc().text));
                    ui.label(RichText::new(&p.time).size(12.5).color(tc().sub));
                });
            });
            ui.add_space(6.0);
            if !p.text.is_empty() {
                emoji_label(ui, &p.text, 14.5, tc().text, None);
                translation_ui(ui, &p.text, 14.0);
            }
            // Pictures: one big, or a row of smaller ones.
            if !p.images.is_empty() {
                ui.add_space(6.0);
                let one = p.images.len() == 1;
                let side = if one { (width - 28.0).min(460.0) } else { ((width - 28.0 - 8.0 * 3.0) / 4.0).min(170.0) };
                ui.horizontal_wrapped(|ui| {
                    for u in p.images.iter().take(if one { 1 } else { 8 }) {
                        let key = format!("post:{u}");
                        let tex = thumbs.get_urls(key.clone(), vec![u.clone()], 640, 640, now);
                        let size = thumbs.size_of(&key).map_or(Vec2::splat(side), |[w, h]| {
                            let w = w.max(1) as f32;
                            Vec2::new(side, side * h as f32 / w)
                        });
                        let (r, resp) = ui.allocate_exact_size(size, Sense::click());
                        match tex {
                            Some(id) => {
                                fade_image(thumbs, ui, id, r, now).corner_radius(rr(8)).paint_at(ui, r);
                            }
                            None => {
                                ui.painter().rect_filled(r, rr(8), tc().text.gamma_multiply(0.08));
                            }
                        }
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Open the full picture in your browser").clicked() {
                            let big = u.split("=s").next().unwrap_or(u).to_string() + "=s2048";
                            os::open(big);
                        }
                    }
                });
            }
            // Poll
            if let Some((total, choices)) = &p.poll {
                ui.add_space(6.0);
                for (text, pct, ratio) in choices {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(width - 28.0, 34.0), Sense::hover());
                    ui.painter().rect_stroke(r, rr(8), egui::Stroke::new(1.0_f32, tc().sub.gamma_multiply(0.5)), egui::StrokeKind::Inside);
                    if let Some(f) = ratio {
                        let fill = Rect::from_min_size(r.min, Vec2::new(r.width() * *f as f32, r.height()));
                        ui.painter().rect_filled(fill, rr(8), tc().accent.gamma_multiply(0.25));
                    }
                    let (job, pics) = emoji_job(text, 14.0, tc().text, None, f32::INFINITY);
                    let g = ui.fonts(|f| f.layout_job(job));
                    let at = r.left_center() + Vec2::new(12.0, -g.size().y / 2.0);
                    ui.painter().galley(at, g.clone(), tc().text);
                    paint_job_emojis(ui.painter(), &g, at, &pics, 14.0);
                    if !pct.is_empty() {
                        ui.painter().text(r.right_center() - Vec2::new(12.0, 0.0), Align2::RIGHT_CENTER, pct, FontId::proportional(13.0), tc().sub);
                    }
                    ui.add_space(4.0);
                }
                if !total.is_empty() {
                    ui.label(RichText::new(total).size(12.5).color(tc().sub));
                }
            }
            // A shared video
            if let Some(v) = &p.video {
                ui.add_space(6.0);
                let (r, resp) = ui.allocate_exact_size(Vec2::new(width - 28.0, 100.0), Sense::click());
                let pic = Rect::from_min_size(r.min, Vec2::new(178.0, 100.0));
                match thumbs.get(v, false, now) {
                    Some(id) => {
                        fade_image(thumbs, ui, id, pic, now).corner_radius(rr(8)).paint_at(ui, pic);
                    }
                    None => {
                        ui.painter().rect_filled(pic, rr(8), tc().text.gamma_multiply(0.08));
                    }
                }
                let galley = ui.painter().layout(v.title.clone(), FontId::proportional(14.5), tc().text, r.width() - 196.0);
                ui.painter().galley(egui::pos2(pic.right() + 14.0, r.top() + 6.0), galley, tc().text);
                ui.painter().text(egui::pos2(pic.right() + 14.0, r.bottom() - 10.0), Align2::LEFT_BOTTOM, &v.channel, FontId::proportional(12.5), tc().sub);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    act = Some(Some(v.clone()));
                }
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if !p.likes.is_empty() {
                    ui.label(RichText::new(format!("👍 {}", p.likes)).size(12.5).color(tc().sub));
                }
                if !p.text.is_empty() {
                    let tr = is_translated(&p.text);
                    if ui.add(egui::Button::new(RichText::new(if tr { "Hide translation" } else { "Translate" }).size(12.5).color(tc().sub)).frame(false)).clicked() {
                        if tr {
                            forget_translation(&p.text);
                        } else {
                            translate(&p.text);
                        }
                    }
                }
            });
        });
        ui.add_space(10.0);
    }
    if loading {
        ui.spinner();
    } else if more && ui.button("  Show more posts  ").clicked() {
        act = Some(None);
    }
    act
}

/// Normalise a channel link ("/@x/videos" etc. -> "https://www.youtube.com/@x").
fn channel_base(url: &str) -> String {
    let mut u = url.trim_end_matches('/').to_string();
    for t in ["/videos", "/shorts", "/streams", "/featured", "/playlists"] {
        if let Some(x) = u.strip_suffix(t) {
            u = x.to_string();
        }
    }
    if u.starts_with('/') {
        u = format!("https://www.youtube.com{u}");
    }
    u
}

/// A channel's details and one tab of its videos.
fn fetch_channel(url: &str, tab: ChanTab) -> Result<(ChannelInfo, Vec<Video>, Vec<Playlist>), String> {
    let out = os::tool("yt-dlp")
        .args(["-J", "--flat-playlist", "--no-warnings", "--ignore-errors", "--playlist-end", "60"])
        .arg(format!("{}/{}", channel_base(url), tab.path()))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run yt-dlp: {e}"))?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err.lines().filter(|l| l.contains("ERROR")).last().unwrap_or("Couldn't load this channel.");
        if line.contains("does not have a") {
            "This channel has nothing here.".to_string()
        } else {
            line.trim_start_matches("ERROR: ").to_string()
        }
    })?;
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    // Pictures: the square one is the profile photo, the very wide one the banner.
    let (mut avatar, mut banner) = (String::new(), String::new());
    let mut best_banner = 0i64;
    for t in v["thumbnails"].as_array().into_iter().flatten() {
        let (w, h) = (t["width"].as_i64().unwrap_or(0), t["height"].as_i64().unwrap_or(0));
        let u = t["url"].as_str().unwrap_or_default().to_string();
        match t["id"].as_str() {
            Some("avatar_uncropped") if avatar.is_empty() => avatar = u,
            _ if w > 0 && w == h => avatar = u,
            // A banner about 1700 px wide is plenty.
            _ if h > 0 && w > h * 3 && (w - 1707).abs() < (best_banner - 1707).abs() => {
                best_banner = w;
                banner = u;
            }
            _ => {}
        }
    }
    let name = if s("channel").is_empty() { s("uploader") } else { s("channel") };
    let info = ChannelInfo {
        id: s("channel_id"),
        handle: s("uploader_id"),
        subs: v["channel_follower_count"].as_u64(),
        description: s("description"),
        avatar,
        banner,
        name: name.clone(),
    };
    let source = Source { target: String::new(), limit: 60, channel: name, channel_url: channel_base(url) };
    let mut videos: Vec<Video> = v["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| parse_entry(&e.to_string(), &source))
        .collect();
    if tab == ChanTab::Shorts {
        videos.iter_mut().for_each(|v| v.short = true);
    }
    let lists = v["entries"].as_array().into_iter().flatten().filter_map(Playlist::from_json).collect();
    Ok((info, videos, lists))
}

/// The red Subscribe / grey Subscribed button (with "Unsubscribe?" check).
/// Returns Some(true/false) when you ask to subscribe / unsubscribe.
fn subscribe_button(ui: &mut egui::Ui, signed: bool, busy: bool, subscribed: Option<bool>, confirm: &mut bool, loading: bool) -> Option<bool> {
    let size = Vec2::new(0.0, 36.0);
    let st = ui.ctx().animate_bool_with_time(ui.id().with("sub-anim"), subscribed == Some(true) && !*confirm, 0.25);
    let red = Color32::from_rgb(204, 0, 0).lerp_to_gamma(tc().raised, st);
    let red_button = |t: &str| egui::Button::new(RichText::new(t).size(15.0).color(Color32::WHITE)).fill(red).min_size(size);
    let mut result = None;
    if !signed {
        ui.add_enabled(false, red_button("  Subscribe  ")).on_disabled_hover_text("Sign in to subscribe");
    } else if busy || loading {
        ui.spinner();
    } else if let Some(subbed) = subscribed {
        if !subbed {
            if ui.add(red_button("  Subscribe  ")).on_hover_text("Subscribe to this channel").clicked() {
                result = Some(true);
            }
        } else if *confirm {
            ui.label(RichText::new("Unsubscribe?").color(tc().text));
            if ui.add(red_button(" Unsubscribe ")).clicked() {
                result = Some(false);
            }
            if ui.add(egui::Button::new(RichText::new(" Cancel ").size(15.0)).min_size(size)).clicked() {
                *confirm = false;
            }
        } else {
            let b = egui::Button::new(RichText::new("  🔔 Subscribed  ").size(15.0).color(tc().text)).fill(red).min_size(size);
            if ui.add(b).on_hover_text("Click to unsubscribe").clicked() {
                *confirm = true;
            }
        }
    }
    result
}

// ---------- Playlists ----------

/// A playlist as shown in a grid.
#[derive(Clone, Default)]
struct Playlist {
    id: String,
    title: String,
    thumb: String,
    owner: String,
}

impl Playlist {
    fn from_json(v: &serde_json::Value) -> Option<Playlist> {
        let url = v["url"].as_str().unwrap_or_default();
        if !url.contains("list=") {
            return None;
        }
        let id = v["id"].as_str().filter(|s| !s.is_empty())?.to_string();
        let thumbs = v["thumbnails"].as_array().cloned().unwrap_or_default();
        // A medium-sized picture is plenty for a card.
        let thumb = thumbs
            .iter()
            .find(|t| t["width"].as_u64().is_some_and(|w| w >= 320))
            .or(thumbs.last())
            .and_then(|t| t["url"].as_str())
            .unwrap_or_default()
            .to_string();
        let owner = v["channel"].as_str().or(v["uploader"].as_str()).unwrap_or_default();
        let owner = if matches!(owner, "View full playlist" | "Playlist") { "" } else { owner };
        Some(Playlist { id, title: v["title"].as_str().unwrap_or("(no title)").to_string(), thumb, owner: owner.to_string() })
    }
}

/// Playlists from a page like your library or a channel's Playlists tab.
fn fetch_playlists(target: &str, cookies: Option<&str>) -> Result<Vec<Playlist>, String> {
    let mut cmd = os::tool("yt-dlp");
    cmd.args(["--flat-playlist", "--dump-json", "--no-warnings", "--ignore-errors", "--playlist-end", "100"]);
    if let Some(f) = cookies {
        cmd.args(["--cookies", f]);
    }
    let out = cmd.arg(target).stdin(Stdio::null()).output().map_err(|e| format!("Could not run yt-dlp: {e}"))?;
    let lists: Vec<Playlist> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| Playlist::from_json(&v))
        .collect();
    if lists.is_empty() && !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err.lines().filter(|l| l.contains("ERROR")).last().unwrap_or("Couldn't load playlists.");
        return Err(line.trim_start_matches("ERROR: ").to_string());
    }
    Ok(lists)
}

#[derive(Clone, Default)]
struct PlaylistInfo {
    title: String,
    owner: String,
    owner_url: String,
    count: Option<u64>,
    description: String,
}

/// A playlist's details and videos. Uses your login (if signed in) so private playlists work.
fn fetch_playlist(id: &str) -> Result<(PlaylistInfo, Vec<Video>), String> {
    let cookies = COOKIES.lock().unwrap().clone();
    let mut cmd = os::tool("yt-dlp");
    cmd.args(["-J", "--flat-playlist", "--no-warnings", "--ignore-errors", "--playlist-end", "300"]);
    if let Some(f) = &cookies {
        cmd.args(["--cookies", f]);
    }
    let out = cmd
        .arg(format!("https://www.youtube.com/playlist?list={id}"))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run yt-dlp: {e}"))?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| {
        let err = String::from_utf8_lossy(&out.stderr);
        err.lines().filter(|l| l.contains("ERROR")).last().unwrap_or("Couldn't load this playlist.").trim_start_matches("ERROR: ").to_string()
    })?;
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let info = PlaylistInfo {
        title: s("title"),
        owner: if s("channel").is_empty() { s("uploader") } else { s("channel") },
        owner_url: if s("uploader_url").is_empty() { s("channel_url") } else { s("uploader_url") },
        count: v["playlist_count"].as_u64(),
        description: s("description"),
    };
    let source = Source { target: String::new(), limit: 300, channel: String::new(), channel_url: String::new() };
    let videos = v["entries"].as_array().into_iter().flatten().filter_map(|e| parse_entry(&e.to_string(), &source)).collect();
    Ok((info, videos))
}

/// The playlist page that is open.
struct PlaylistView {
    id: String,
    title: String,
    info: Option<PlaylistInfo>,
    feed: Feed,
    show_about: bool,
    back: Page,
}

/// One playlist in the "Save to…" box.
#[derive(Clone)]
struct SaveOption {
    id: String,
    title: String,
    privacy: String,
    saved: bool,
    add: Option<String>,
    remove: Option<String>,
    busy: bool,
}

/// The "Save to…" box for a video.
struct SaveDialog {
    video: String,
    options: Option<Result<Vec<SaveOption>, String>>,
    new_name: String,
    new_privacy: &'static str,
    creating: bool,
    show_new: bool,
    error: String,
}

fn fetch_save_options(cookies: &str, video: &str) -> Result<Vec<SaveOption>, String> {
    let v = run_helper(Some(cookies), "save_options", video, "", None)?;
    Ok(v["playlists"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| SaveOption {
            id: p["id"].as_str().unwrap_or_default().to_string(),
            title: p["title"].as_str().unwrap_or_default().to_string(),
            privacy: p["privacy"].as_str().unwrap_or_default().to_string(),
            saved: p["saved"].as_bool().unwrap_or(false),
            add: p["add"].as_str().map(String::from),
            remove: p["remove"].as_str().map(String::from),
            busy: false,
        })
        .collect())
}

/// A grid of playlist cards. Returns the clicked index.
fn playlist_grid(ui: &mut egui::Ui, lists: &[Playlist], thumbs: &mut Thumbs, now: f64) -> Option<usize> {
    let gap = 16.0;
    let avail = (ui.available_width() - 16.0).max(100.0);
    let cols = ((avail + gap) / (290.0 + gap)).floor().max(1.0) as usize;
    let w = (avail - gap * (cols as f32 - 1.0)) / cols as f32;
    let th = w * 9.0 / 16.0;
    let card_h = th + 82.0;
    let rows = lists.len().div_ceil(cols);
    let mut clicked = None;
    ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, card_h + 24.0, rows, |ui, range| {
        // Hidden test option: RUSTYTUBE_AUTOSCROLL=1 scrolls by itself (to measure smoothness).
        if std::env::var_os("RUSTYTUBE_AUTOSCROLL").is_some() {
            let t = ui.input(|i| i.time);
            let down = std::env::var("RUSTYTUBE_AUTOSCROLL").as_deref() == Ok("down");
            ui.scroll_with_delta(Vec2::new(0.0, if down || (t / 6.0) as i64 % 2 == 0 { -40.0 } else { 9.0 }));
            ui.ctx().request_repaint();
        }
        for row in range {
            ui.allocate_ui_with_layout(Vec2::new(avail, card_h + 24.0), Layout::left_to_right(Align::TOP), |ui| {
                ui.add_space(6.0);
                for (j, p) in lists[row * cols..].iter().take(cols).enumerate() {
                    ui.allocate_ui_with_layout(Vec2::new(w, card_h), Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(0.0, 4.0);
                        let card_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(w, card_h));
                        let resp = ui.interact(card_rect, ui.id().with(("pl", &p.id)), Sense::click());
                        let hover = ui.ctx().animate_bool_with_time(resp.id.with("hover"), resp.hovered(), 0.15);
                        if hover > 0.0 {
                            ui.painter().rect_filled(card_rect.expand(6.0), rr(14), tc().hover.gamma_multiply(hover));
                        }
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, th), Sense::hover());
                        // A second card peeking out behind, like a stack.
                        ui.painter().rect_filled(rect.shrink2(Vec2::new(12.0, 0.0)).translate(Vec2::new(0.0, -5.0)), rr(10), Color32::from_gray(70));
                        let tex = if p.thumb.is_empty() { None } else { thumbs.get_urls(format!("pl:{}", p.thumb), vec![p.thumb.clone()], 480, 270, now) };
                        match tex {
                            Some(id) => {
                                fade_image(thumbs, ui, id, rect, now).corner_radius(rr(12)).paint_at(ui, rect);
                            }
                            None => {
                                ui.painter().rect_filled(rect, rr(12), tc().raised);
                            }
                        }
                        let painter = ui.painter();
                        let galley = painter.layout_no_wrap("☰ Playlist".into(), FontId::proportional(12.0), Color32::WHITE);
                        let pad = Vec2::new(6.0, 3.0);
                        let corner = rect.right_bottom() - Vec2::new(8.0, 8.0);
                        let badge = Rect::from_min_max(corner - galley.size() - pad * 2.0, corner);
                        painter.rect_filled(badge, rr(4), Color32::from_black_alpha(210));
                        painter.galley(badge.min + pad, galley, Color32::WHITE);
                        ui.add_space(10.0);
                        ui.add(egui::Label::new(RichText::new(&p.title).size(15.0).color(tc().text)).truncate());
                        let sub = if p.owner.is_empty() { "View full playlist".to_string() } else { p.owner.clone() };
                        ui.add(egui::Label::new(RichText::new(sub).size(13.0).color(tc().sub)).truncate());
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            clicked = Some(row * cols + j);
                        }
                    });
                }
            });
        }
    });
    clicked
}

// ---------- Downloads ----------
//
// Downloads use yt-dlp, which fetches the same video and sound streams the player uses
// (no YouTube Premium needed), and ffmpeg, which joins them into one file.
// Videos go to ~/Videos/RustyTube, audio to ~/Music/RustyTube.

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum DlKind {
    Video(u32), // max height; 0 = best available
    Audio,
}

impl DlKind {
    fn label(self) -> String {
        match self {
            DlKind::Video(0) => "Video • best quality".into(),
            DlKind::Video(h) => format!("Video • {h}p"),
            DlKind::Audio => if cfg!(target_os = "android") { "Audio • M4A" } else { "Audio • MP3" }.into(),
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
enum DlState {
    Queued,
    Running,
    Done(String), // file path
    Failed(String),
    Cancelled,
}

#[derive(Clone, Serialize, Deserialize)]
struct Download {
    id: u64,
    video: Video,
    kind: DlKind,
    state: DlState,
    #[serde(skip)]
    progress: f32,
    #[serde(skip)]
    detail: String, // "2.1 MiB/s • 0:12 left"
    #[serde(skip)]
    pid: Option<u32>,
}

/// Run by the Downloads page to talk to a running download.
enum DlUpdate {
    Started(u32),
    Progress(f32, String),
    Finished(Result<String, String>),
}

fn user_dir(kind: &str, fallback: &str) -> PathBuf {
    os::user_dir(kind, fallback)
}

fn download_dir(kind: DlKind) -> PathBuf {
    match kind {
        DlKind::Audio => user_dir("MUSIC", "Music").join("RustyTube"),
        DlKind::Video(_) => user_dir("VIDEOS", "Videos").join("RustyTube"),
    }
}

fn downloads_path() -> PathBuf {
    history_path().with_file_name("downloads.json")
}

fn load_downloads() -> Vec<Download> {
    let list: Vec<Download> =
        std::fs::read_to_string(downloads_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    // Only finished downloads whose file still exists are worth showing again.
    list.into_iter().filter(|d| matches!(&d.state, DlState::Done(p) if std::path::Path::new(p).exists())).collect()
}

fn save_downloads(list: &[Download]) {
    let done: Vec<&Download> = list.iter().filter(|d| matches!(d.state, DlState::Done(_))).collect();
    if let Ok(s) = serde_json::to_string_pretty(&done) {
        let _ = std::fs::write(downloads_path(), s);
    }
}

/// "12:34" from yt-dlp's eta / speed strings (which may say "Unknown" or "NA").
fn clean(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty() && !s.contains("NA") && !s.contains("Unknown")).then(|| s.to_string())
}

/// Download one video (runs on a background thread). `send` gets progress updates.
fn run_download(v: &Video, kind: DlKind, cookies: Option<String>, send: impl Fn(DlUpdate)) {
    let dir = download_dir(kind);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        send(DlUpdate::Finished(Err(format!("Couldn't create {}: {e}", dir.display()))));
        return;
    }
    let mut cmd = os::tool("yt-dlp");
    cmd.args(["--newline", "--no-playlist", "--no-warnings", "--no-mtime", "--embed-metadata"])
        .args(["--progress-template", "download:RTPROG %(progress._percent_str)s|%(progress._speed_str)s|%(progress._eta_str)s"])
        .args(["--print", "after_move:RTFILE %(filepath)s"])
        .arg("-P")
        .arg(&dir)
        .args(["-o", "%(title).150B [%(id)s].%(ext)s"]);
    match kind {
        // Best: whatever looks best. Fixed sizes: prefer H.264, which plays on anything.
        DlKind::Video(0) => cmd.args(["-f", "bv*+ba/b", "-S", "res,ext:mp4:m4a", "--merge-output-format", "mp4"]),
        DlKind::Video(h) => cmd.args(["-f", "bv*+ba/b", "-S", &format!("res:{h},vcodec:h264,ext:mp4:m4a"), "--merge-output-format", "mp4"]),
        // Meta Quest: M4A (its FFmpeg has no MP3 encoder; YouTube's M4A sound is kept as it is).
        DlKind::Audio if cfg!(target_os = "android") => cmd.args(["-f", "ba[ext=m4a]/ba/b", "-x", "--audio-format", "m4a", "--embed-thumbnail"]),
        DlKind::Audio => cmd.args(["-f", "ba/b", "-x", "--audio-format", "mp3", "--audio-quality", "0", "--embed-thumbnail"]),
    };
    if let Some(f) = cookies {
        cmd.args(["--cookies", &f]); // so age-restricted videos work too
    }
    cmd.arg(v.url()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            send(DlUpdate::Finished(Err(format!("Could not run yt-dlp: {e}"))));
            return;
        }
    };
    send(DlUpdate::Started(child.id()));
    // Collect error lines on another thread so the pipe never fills up.
    let stderr = child.stderr.take().unwrap();
    let errs = thread::spawn(move || {
        use std::io::BufRead;
        std::io::BufReader::new(stderr).lines().map_while(Result::ok).filter(|l| l.contains("ERROR")).collect::<Vec<_>>()
    });
    let mut file = None;
    let mut part = 0; // video and sound download one after the other
    let streams = if matches!(kind, DlKind::Video(_)) { 2.0 } else { 1.0 };
    let mut last = 0.0f32;
    {
        use std::io::BufRead;
        let stdout = child.stdout.take().unwrap();
        for line in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(rest) = line.strip_prefix("RTPROG ") {
                let mut it = rest.split('|');
                let pct: f32 = it.next().unwrap_or("").trim().trim_end_matches('%').parse().unwrap_or(0.0);
                if pct < last - 50.0 {
                    part += 1; // started the next stream
                }
                last = pct;
                let overall = ((part as f32).min(streams - 1.0) + pct / 100.0) / streams;
                let speed = it.next().and_then(clean);
                let eta = it.next().and_then(clean);
                let mut detail = Vec::new();
                if let Some(s) = speed {
                    detail.push(s);
                }
                if let Some(e) = eta {
                    detail.push(format!("{e} left"));
                }
                send(DlUpdate::Progress(overall.clamp(0.0, 1.0), detail.join("  •  ")));
            } else if let Some(f) = line.strip_prefix("RTFILE ") {
                file = Some(f.to_string());
            }
        }
    }
    let status = child.wait();
    let errs = errs.join().unwrap_or_default();
    let r = match (file, status) {
        (Some(f), Ok(s)) if s.success() => Ok(f),
        _ => Err(errs.last().map(|e| e.trim_start_matches("ERROR: ").to_string()).unwrap_or_else(|| "The download stopped.".into())),
    };
    send(DlUpdate::Finished(r));
}

/// The "⬇ Download" menu. Returns the chosen kind.
fn download_menu(ui: &mut egui::Ui, text: &str) -> Option<DlKind> {
    let mut pick = None;
    ui.scope(|ui| {
    ui.spacing_mut().button_padding = Vec2::new(12.0, 8.5); // as tall as the other buttons
    ui.menu_button(RichText::new(text).size(15.0).color(tc().text), |ui| {
        ui.spacing_mut().button_padding = Vec2::new(8.0, 5.0);
        ui.set_min_width(210.0);
        ui.label(RichText::new("Video (MP4)").color(tc().sub).size(12.5));
        for (h, label) in [(0, "🎬  Best quality"), (1080, "🎬  1080p"), (720, "🎬  720p"), (480, "🎬  480p"), (360, "🎬  360p (small)")] {
            if ui.button(label).clicked() {
                pick = Some(DlKind::Video(h));
                ui.close_menu();
            }
        }
        ui.separator();
        ui.label(RichText::new("Sound only").color(tc().sub).size(12.5));
        if ui.button(if cfg!(target_os = "android") { "🎵  Audio (M4A)" } else { "🎵  Audio (MP3)" }).clicked() {
            pick = Some(DlKind::Audio);
            ui.close_menu();
        }
    });
    });
    pick
}

// ---------- Logo ----------
//
// RustyTube's logo: a gear (a nod to Rust's logo) in rust orange fading to red,
// with a dark centre and a white play button. It's drawn here in code, so the same
// picture is used for the top bar, the window icon and the app menu icon.

const LOGO_TEETH: usize = 32; // lots of small teeth, like Rust's gear
const LOGO_INNER: f32 = 0.60; // inside edge of the ring
const LOGO_CORE: f32 = 0.465; // the dark centre that doesn't spin (the gear's inner points reach here)

/// Which part of the logo a point (x, y in -1..1, y down) is in.
#[derive(Clone, Copy, PartialEq)]
enum LogoPart {
    Empty,
    Gear,
    Hole,
    Play,
}

fn logo_part(x: f32, y: f32) -> LogoPart {
    use std::f32::consts::{FRAC_PI_2, TAU};
    let r = (x * x + y * y).sqrt();
    // Play button: a triangle pointing right, nudged right so it looks centred.
    let (px, py) = (x + 0.04, y);
    if (-0.19..=0.30).contains(&px) && py.abs() <= 0.30 * (0.30 - px) / 0.49 {
        return LogoPart::Play;
    }
    // Split an angle into (along, across) a spoke when there are `n` spokes, one pointing up.
    let spoke = |n: usize| {
        let step = TAU / n as f32;
        let a = y.atan2(x) + FRAC_PI_2;
        let d = a - (a / step).round() * step;
        (r * d.cos(), (r * d.sin()).abs())
    };
    // Five little points on the inside of the ring, each with a round hole.
    let (u, v) = spoke(5);
    let bolt = (u - LOGO_INNER) * (u - LOGO_INNER) + v * v < 0.043 * 0.043;
    if bolt {
        return LogoPart::Hole;
    }
    if (LOGO_CORE..=LOGO_INNER + 0.02).contains(&u) {
        let t = (u - LOGO_CORE) / (LOGO_INNER - LOGO_CORE);
        if v <= 0.012 + (0.12 - 0.012) * t.min(1.0) {
            return LogoPart::Gear;
        }
    }
    if r < LOGO_INNER {
        return LogoPart::Hole;
    }
    // The ring
    if r <= 0.845 {
        return LogoPart::Gear;
    }
    // Teeth: short, slightly narrowing, with flat tops.
    let (u, v) = spoke(LOGO_TEETH);
    if (0.80..=0.96).contains(&u) {
        let t = (u - 0.80) / 0.16;
        if v <= 0.062 + (0.040 - 0.062) * t {
            return LogoPart::Gear;
        }
    }
    LogoPart::Empty
}

/// Gear colour: from `a` at the top left (normally rust orange) to `b` at the bottom right (red).
fn logo_gear_color(x: f32, y: f32, a: Color32, b: Color32) -> [f32; 3] {
    let t = ((x + y) * 0.5 * 0.5 + 0.5).clamp(0.0, 1.0);
    let (a, b) = ([a.r() as f32, a.g() as f32, a.b() as f32], [b.r() as f32, b.g() as f32, b.b() as f32]);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Which layers of the logo to draw.
#[derive(Clone, Copy, PartialEq)]
enum LogoLayer {
    All,
    Ring,   // just the gear (it spins)
    Center, // just the dark centre and play button
}

/// The logo as an RGBA image (size × size).
fn logo_rgba(size: u32, layer: LogoLayer) -> Vec<u8> {
    logo_rgba_with(size, layer, &usertheme::LogoLook::default())
}

/// The logo in a theme's colours.
fn logo_rgba_with(size: u32, layer: LogoLayer, look: &usertheme::LogoLook) -> Vec<u8> {
    let f = |c: Color32| [c.r() as f32, c.g() as f32, c.b() as f32];
    let (hole, play) = (f(look.center), f(look.play));
    const SS: u32 = 4; // 4×4 samples per pixel for smooth edges
    let mut out = vec![0u8; (size * size * 4) as usize];
    for py in 0..size {
        for px in 0..size {
            let mut acc = [0.0f32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = ((px * SS + sx) as f32 + 0.5) / (size * SS) as f32 * 2.0 - 1.0;
                    let y = ((py * SS + sy) as f32 + 0.5) / (size * SS) as f32 * 2.0 - 1.0;
                    let part = logo_part(x * 1.02, y * 1.02);
                    let core = ((x * x + y * y).sqrt() * 1.02) < LOGO_CORE;
                    // The spinning layer has everything outside the core (the dark gaps and holes too).
                    let skip = match layer {
                        LogoLayer::All => false,
                        LogoLayer::Ring => core,
                        LogoLayer::Center => !core,
                    };
                    if skip {
                        continue;
                    }
                    let c = match part {
                        LogoPart::Empty => continue,
                        LogoPart::Gear => logo_gear_color(x, y, look.gear, look.gear2),
                        LogoPart::Hole => hole,
                        LogoPart::Play => play,
                    };
                    acc[0] += c[0];
                    acc[1] += c[1];
                    acc[2] += c[2];
                    acc[3] += 255.0;
                }
            }
            let n = (SS * SS) as f32;
            let i = ((py * size + px) * 4) as usize;
            let alpha = acc[3] / n;
            // Store premultiplied-free colour (average over covered samples).
            let covered = acc[3] / 255.0;
            for k in 0..3 {
                out[i + k] = if covered > 0.0 { (acc[k] / covered) as u8 } else { 0 };
            }
            out[i + 3] = alpha as u8;
        }
    }
    out
}

/// The logo for the window / taskbar.
fn logo_icon() -> egui::IconData {
    egui::IconData { rgba: logo_rgba(128, LogoLayer::All), width: 128, height: 128 }
}

/// Textures for the top-bar logo: (gear ring, centre with the play button).
struct LogoTex {
    ring: egui::TextureHandle,
    center: egui::TextureHandle,
    /// A theme's own logo picture, shown instead of the gear.
    picture: Option<egui::TextureHandle>,
}

impl LogoTex {
    fn new(ctx: &egui::Context) -> Self {
        Self::with(ctx, &usertheme::LogoLook::default())
    }

    fn with(ctx: &egui::Context, look: &usertheme::LogoLook) -> Self {
        // Drawn at 2× the size it's shown, so it stays sharp on high-DPI screens.
        let make = |name: &str, layer: LogoLayer| {
            ctx.load_texture(name, ColorImage::from_rgba_unmultiplied([96, 96], &logo_rgba_with(96, layer, look)), egui::TextureOptions::LINEAR)
        };
        let picture = look.picture.as_ref().and_then(|p| load_picture(ctx, p, "logo-picture"));
        LogoTex { ring: make("logo-ring", LogoLayer::Ring), center: make("logo-center", LogoLayer::Center), picture }
    }

    /// Draw the logo in `rect`. `spin` = how far the gear has turned (radians).
    fn paint(&self, ui: &egui::Ui, rect: Rect, spin: f32) {
        if let Some(p) = &self.picture {
            egui::Image::from_texture(egui::load::SizedTexture::new(p.id(), rect.size())).corner_radius(rr(4)).rotate(spin, Vec2::splat(0.5)).paint_at(ui, rect);
            return;
        }
        egui::Image::from_texture(egui::load::SizedTexture::new(self.ring.id(), rect.size()))
            .rotate(spin, Vec2::splat(0.5))
            .paint_at(ui, rect);
        egui::Image::from_texture(egui::load::SizedTexture::new(self.center.id(), rect.size())).paint_at(ui, rect);
    }
}

/// The Settings button: put a RustyTube shortcut on the desktop.
fn make_desktop_shortcut() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // Linux: use the installed icon if there is one, or else save the logo next to the settings.
    let mut icon = None;
    if cfg!(not(windows)) {
        let installed = ["/usr/share/icons/hicolor/256x256/apps/rustytube.png", "/usr/local/share/icons/hicolor/256x256/apps/rustytube.png"]
            .iter()
            .map(PathBuf::from)
            .chain([os::data_base().join("icons/hicolor/256x256/apps/rustytube.png")])
            .any(|p| p.exists());
        if !installed {
            let p = data_dir().join("rustytube.png");
            let img = image::RgbaImage::from_raw(256, 256, logo_rgba(256, LogoLayer::All)).ok_or("bad image")?;
            std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
            img.save(&p).map_err(|e| e.to_string())?;
            icon = Some(p);
        }
    }
    os::make_desktop_shortcut(&exe, icon.as_deref())
}

/// Write the logo as PNG icons for the app menu: DIR/<size>x<size>/apps/rustytube.png
fn write_icons(dir: &str) -> Result<(), String> {
    for size in [16u32, 22, 24, 32, 48, 64, 128, 256, 512, 1024] {
        let path = PathBuf::from(dir).join(format!("{size}x{size}/apps"));
        std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
        let img = image::RgbaImage::from_raw(size, size, logo_rgba(size, LogoLayer::All)).ok_or("bad image")?;
        img.save(path.join("rustytube.png")).map_err(|e| e.to_string())?;
    }
    Ok(())
}

// ---------- Player controls ----------

/// Player buttons that need the whole app to handle them.
enum PlayerAct {
    Fullscreen,
    PopOut,
    Pip,
    Quality(u32),
    Subs(String),
    Sponsor(bool),
    Seek(f64),
    Toast, // the button on the message (Undo / Start over)
    Volume(f64),
    Ambient(bool),
    Screenshot,
    AutoplayNow,
    AutoplayCancel,
    LiveSeek(f64), // go this many seconds behind live (0 = live)
}

/// Where you are in a live stream: rewinding reloads it from earlier (YouTube keeps the last hour).
struct LiveTrack {
    id: String,
    behind0: f64,      // how far behind live it was loaded
    wall: f64,         // when it started playing
    pos0: Option<f64>, // the player's position then
    opts_set: bool,    // the player's "start earlier" setting still needs clearing
}

const LIVE_WINDOW: f64 = 3600.0;

const VIDEO_FORMAT: &str = "bestvideo[height<=?1080][vcodec!^=av01]+bestaudio/best";

/// Draw the video in `rect` with YouTube-style controls on top.
/// `cover` is shown instead of the video (for audio-only playback).
fn player_view(ui: &mut egui::Ui, p: &mut Player, rect: Rect, cover: Option<TextureId>, ex: &Extras) -> Option<PlayerAct> {
    let mut act = None;
    let ppp = ui.ctx().pixels_per_point();
    p.want_size = [(rect.width() * ppp) as i32, (rect.height() * ppp) as i32];
    if ex.ambient && !ex.pip && cover.is_none() && ui.ctx().screen_rect().width() > rect.width() + 40.0 {
        p.want_ambient = true;
        paint_ambient(ui, p.ambient_id, rect, if tc().light { 0.45 } else { 0.7 });
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, rr(12), Color32::BLACK);
    let full_uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    match cover {
        Some(id) => {
            egui::Image::from_texture(egui::load::SizedTexture::new(id, rect.size())).corner_radius(rr(12)).paint_at(ui, rect);
        }
        None => {
            painter.image(p.texture_id, rect, full_uv, Color32::WHITE);
        }
    }

    let id = ui.id().with("player");
    ui.ctx().data_mut(|d| d.remove::<f64>(egui::Id::new("seek_hover")));
    let resp = ui.interact(rect, id, Sense::click());
    let paused = p.get_flag("pause").unwrap_or(false);
    let muted = p.get_flag("mute").unwrap_or(false);
    let pos = p.get_f64("time-pos");
    let dur = p.get_f64("duration");
    let buffering = p.get_flag("paused-for-cache").unwrap_or(false) || (pos.is_none() && !p.ended);
    if buffering {
        let r = Rect::from_center_size(rect.center(), Vec2::splat(44.0));
        ui.new_child(egui::UiBuilder::new().max_rect(r)).put(r, egui::Spinner::new().size(44.0).color(Color32::WHITE));
    }
    if resp.double_clicked() {
        act = Some(PlayerAct::Fullscreen);
    } else if resp.clicked() {
        p.command(&["cycle", "pause"]);
    }

    // The ⚙ settings pop-up.
    let menu_id = id.with("menu");
    // Hidden test option: RUSTYTUBE_SHOW_CONTROLS=1 (or =menu) keeps the controls (and menu) showing.
    let test_show = std::env::var("RUSTYTUBE_SHOW_CONTROLS").ok();
    let mut menu_open = ui.ctx().data(|d| d.get_temp::<bool>(menu_id)).unwrap_or(test_show.as_deref() == Some("menu")) && !ex.pip;

    // Controls fade in when the mouse is over the video, or when paused.
    let show = ui.ctx().animate_bool_with_time(id.with("controls"), ui.rect_contains_pointer(rect) || paused || menu_open || test_show.is_some(), 0.2);
    let mut painter = painter;
    painter.multiply_opacity(show);
    if show > 0.0 {
        let bar = Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 58.0), rect.right_bottom());
        painter.rect_filled(bar, rr4(0, 0, 12, 12), Color32::from_black_alpha(160));

        // Seek bar (a live stream's: the last hour)
        let live_window = if ex.media.live_window > 0.0 { ex.media.live_window } else { LIVE_WINDOW };
        if let Some(behind) = ex.live_behind.filter(|_| live_window >= 60.0) {
            let track = Rect::from_min_max(egui::pos2(rect.left() + 14.0, bar.top() + 8.0), egui::pos2(rect.right() - 14.0, bar.top() + 12.0));
            let seek = ui.interact(track.expand2(Vec2::new(0.0, 7.0)), id.with("seek"), Sense::click_and_drag());
            let grow = if seek.hovered() || seek.dragged() { 1.5 } else { 0.0 };
            let track = track.expand2(Vec2::new(0.0, grow));
            let behind_at = |x: f32| ((1.0 - ((x - track.left()) / track.width()).clamp(0.0, 1.0)) as f64 * (live_window - 10.0)).max(0.0);
            let drag_x = seek.interact_pointer_pos().filter(|_| seek.dragged()).map(|p| p.x);
            let x = drag_x.unwrap_or(track.left() + track.width() * (1.0 - (behind / (live_window - 10.0)).clamp(0.0, 1.0) as f32));
            painter.rect_filled(track, rr(2), Color32::from_white_alpha(60));
            painter.rect_filled(Rect::from_min_max(track.min, egui::pos2(x, track.bottom())), rr(2), rgb(230, 30, 30));
            if let Some(hp) = seek.hover_pos().or(drag_x.map(|x| egui::pos2(x, track.center().y))) {
                let b = behind_at(hp.x);
                let label = if b < 20.0 { "Live".to_string() } else { format!("−{}", fmt_duration(b as u64)) };
                let galley = painter.layout_no_wrap(label, FontId::proportional(13.0), Color32::WHITE);
                let size = galley.size() + Vec2::new(14.0, 8.0);
                let cx = hp.x.clamp(rect.left() + size.x / 2.0 + 6.0, rect.right() - size.x / 2.0 - 6.0);
                let tip = Rect::from_center_size(egui::pos2(cx, track.top() - 10.0 - size.y / 2.0), size);
                painter.rect_filled(tip, rr(6), Color32::from_black_alpha(220));
                painter.galley(tip.min + Vec2::new(7.0, 4.0), galley, Color32::WHITE);
            }
            if seek.hovered() || seek.dragged() {
                painter.circle_filled(egui::pos2(x, track.center().y), 7.0, rgb(230, 30, 30));
            }
            // Reloading takes a moment, so it happens when you let go.
            if let Some(p) = seek.interact_pointer_pos().filter(|_| seek.clicked() || seek.drag_stopped()) {
                let b = behind_at(p.x);
                act = Some(PlayerAct::LiveSeek(if b < 20.0 { 0.0 } else { b }));
            }
        } else if ex.live_behind.is_some() {
            // This stream can't be rewound: no seek bar.
        } else {
        let track = Rect::from_min_max(egui::pos2(rect.left() + 14.0, bar.top() + 8.0), egui::pos2(rect.right() - 14.0, bar.top() + 12.0));
        let seek = ui.interact(track.expand2(Vec2::new(0.0, 7.0)), id.with("seek"), Sense::click_and_drag());
        let frac = match (pos, dur) {
            (Some(a), Some(b)) if b > 0.0 => (a / b).clamp(0.0, 1.0) as f32,
            _ => 0.0,
        };
        let cached = match (p.get_f64("demuxer-cache-time"), dur) {
            (Some(a), Some(b)) if b > 0.0 => (a / b).clamp(0.0, 1.0) as f32,
            _ => 0.0,
        };
        let grow = if seek.hovered() || seek.dragged() { 1.5 } else { 0.0 };
        let track = track.expand2(Vec2::new(0.0, grow));
        painter.rect_filled(track, rr(2), Color32::from_white_alpha(60));
        painter.rect_filled(Rect::from_min_max(track.min, egui::pos2(track.left() + track.width() * cached, track.bottom())), rr(2), Color32::from_white_alpha(110));
        let x = track.left() + track.width() * frac;
        painter.rect_filled(Rect::from_min_max(track.min, egui::pos2(x, track.bottom())), rr(2), tc().accent);
        if let Some(d) = dur.filter(|d| *d > 0.0) {
            let at = |t: f64| track.left() + track.width() * (t / d).clamp(0.0, 1.0) as f32;
            // SponsorBlock parts (green = sponsor, yellow = self-promotion, purple = reminders).
            for sg in &ex.segments {
                let (a, b) = (at(sg.start), at(sg.end));
                painter.rect_filled(Rect::from_min_max(egui::pos2(a, track.top()), egui::pos2(b.max(a + 2.0), track.bottom())), 0.0, segment_color(&sg.cat).gamma_multiply(0.9));
            }
            // Chapters: small gaps in the bar.
            for c in ex.media.chapters.iter().filter(|c| c.start > 0.5) {
                let cx = at(c.start);
                painter.rect_filled(Rect::from_min_max(egui::pos2(cx - 1.0, track.top() - 1.0), egui::pos2(cx + 1.0, track.bottom() + 1.0)), 0.0, Color32::from_black_alpha(230));
            }
            // Pointing at the bar shows the time (and chapter) there, with a preview picture.
            // Hidden test option: RUSTYTUBE_SEEK_HOVER=0.5 acts like pointing halfway along the bar.
            let test_hover = std::env::var("RUSTYTUBE_SEEK_HOVER").ok().and_then(|f| f.parse::<f32>().ok()).map(|f| egui::pos2(track.left() + track.width() * f, track.center().y));
            if let Some(hp) = seek.hover_pos().or(test_hover) {
                let t = ((hp.x - track.left()) / track.width()).clamp(0.0, 1.0) as f64 * d;
                ui.ctx().data_mut(|dd| dd.insert_temp(egui::Id::new("seek_hover"), t));
                let mut label = fmt_duration(t as u64);
                if let Some(c) = chapter_at(&ex.media.chapters, t) {
                    label = format!("{}\n{label}", c.title);
                }
                let galley = painter.layout(label, FontId::proportional(13.0), Color32::WHITE, 260.0);
                let size = galley.size() + Vec2::new(14.0, 8.0);
                let cx = hp.x.clamp(rect.left() + size.x / 2.0 + 6.0, rect.right() - size.x / 2.0 - 6.0);
                let tip = Rect::from_center_size(egui::pos2(cx, track.top() - 10.0 - size.y / 2.0), size);
                painter.rect_filled(tip, rr(6), Color32::from_black_alpha(220));
                painter.galley(tip.min + Vec2::new(7.0, 4.0), galley, Color32::WHITE);
                if let Some((tex, uv)) = ex.preview.filter(|_| !ex.pip && rect.height() > 200.0) {
                    let size = Vec2::new(176.0, 99.0);
                    let px = hp.x.clamp(rect.left() + size.x / 2.0 + 6.0, rect.right() - size.x / 2.0 - 6.0);
                    let pic = Rect::from_center_size(egui::pos2(px, tip.top() - 6.0 - size.y / 2.0), size);
                    painter.rect_filled(pic.expand(2.0), rr(8), Color32::WHITE);
                    painter.image(tex, pic, uv, Color32::WHITE);
                }
            }
        }
        if seek.hovered() || seek.dragged() {
            painter.circle_filled(egui::pos2(x, track.center().y), 7.0, tc().accent);
        }
        if let (Some(pointer), Some(d)) = (seek.interact_pointer_pos(), dur) {
            if seek.clicked() || seek.dragged() {
                let f = ((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0) as f64;
                let how = if seek.dragged() { "absolute+keyframes" } else { "absolute" };
                p.command(&["seek", &format!("{:.2}", f * d), how]);
            }
        }
        }

        // Buttons
        let y = bar.top() + 37.0;
        let button = |ui: &mut egui::Ui, x: f32, text: &str, tip: &str| {
            let r = Rect::from_center_size(egui::pos2(x, y), Vec2::new(36.0, 30.0));
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r));
            c.multiply_opacity(show);
            c.put(r, egui::Button::new(RichText::new(text).size(19.0).color(Color32::WHITE)).frame(false))
                .on_hover_text(tip)
                .clicked()
        };
        if button(ui, rect.left() + 30.0, if paused { "▶" } else { "⏸" }, "Play / pause (Space)") {
            p.command(&["cycle", "pause"]);
        }
        if button(ui, rect.left() + 66.0, if muted { "🔇" } else { "🔊" }, "Mute (M)") {
            p.command(&["cycle", "mute"]);
        }
        // Volume slider (drag, click, or scroll over it).
        let vol = if muted { 0.0 } else { p.get_f64("volume").unwrap_or(100.0) };
        let vbox = Rect::from_min_size(egui::pos2(rect.left() + 88.0, y - 11.0), Vec2::new(72.0, 22.0));
        let vresp = ui.interact(vbox, id.with("volume"), Sense::click_and_drag()).on_hover_text("Volume");
        let vtrack = Rect::from_center_size(vbox.center(), Vec2::new(64.0, 4.0));
        painter.rect_filled(vtrack, rr(2), Color32::from_white_alpha(70));
        let vx = vtrack.left() + vtrack.width() * (vol / 100.0).clamp(0.0, 1.0) as f32;
        painter.rect_filled(Rect::from_min_max(vtrack.min, egui::pos2(vx, vtrack.bottom())), rr(2), Color32::WHITE);
        painter.circle_filled(egui::pos2(vx, vtrack.center().y), if vresp.hovered() || vresp.dragged() { 6.0 } else { 4.5 }, Color32::WHITE);
        let mut new_vol = None;
        if let Some(pp) = vresp.interact_pointer_pos().filter(|_| vresp.dragged() || vresp.clicked()) {
            new_vol = Some(((pp.x - vtrack.left()) / vtrack.width()).clamp(0.0, 1.0) as f64 * 100.0);
        }
        let wheel = if vresp.hovered() { ui.input(|i| i.raw_scroll_delta.y) } else { 0.0 };
        if wheel != 0.0 {
            new_vol = Some((vol + if wheel > 0.0 { 5.0 } else { -5.0 }).clamp(0.0, 100.0));
        }
        if let Some(v) = new_vol {
            p.set("volume", &format!("{v:.0}"));
            if muted {
                p.set("mute", "no");
            }
            if !vresp.dragged() {
                act = Some(PlayerAct::Volume(v));
            }
        }
        if vresp.drag_stopped() {
            act = Some(PlayerAct::Volume(p.get_f64("volume").unwrap_or(100.0)));
        }
        let mut time = format!("{} / {}", fmt_duration(pos.unwrap_or(0.0) as u64), dur.map(|d| fmt_duration(d as u64)).unwrap_or_else(|| "--:--".into()));
        let speed = p.get_f64("speed").unwrap_or(1.0);
        if (speed - 1.0).abs() > 0.01 {
            time += &format!("   {speed}×");
        }
        if let Some(c) = pos.and_then(|t| chapter_at(&ex.media.chapters, t)).filter(|_| !ex.pip && rect.width() > 600.0) {
            let title: String = c.title.chars().take(((rect.width() - 540.0) / 8.0).max(0.0) as usize).collect();
            time += &format!("   •   {title}");
        }
        if let Some(behind) = ex.live_behind {
            // ● LIVE, or how far behind you are with a button back to live.
            let at_live = behind < 20.0;
            let x0 = rect.left() + 170.0;
            painter.circle_filled(egui::pos2(x0 + 5.0, y), 4.5, if at_live { rgb(255, 30, 30) } else { Color32::from_gray(160) });
            let label = if at_live { "LIVE".to_string() } else { format!("GO LIVE     −{}", fmt_duration(behind as u64)) };
            let r = painter.text(egui::pos2(x0 + 16.0, y), Align2::LEFT_CENTER, label, FontId::proportional(13.5), Color32::WHITE);
            if !at_live {
                let hit = r.union(Rect::from_center_size(egui::pos2(x0 + 5.0, y), Vec2::splat(12.0))).expand(4.0);
                if ui.interact(hit, id.with("golive"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Jump to live").clicked() {
                    act = Some(PlayerAct::LiveSeek(0.0));
                }
            }
        } else {
            painter.text(egui::pos2(rect.left() + 170.0, y), Align2::LEFT_CENTER, time, FontId::proportional(13.5), Color32::WHITE);
        }
        if !ex.pip {
            if button(ui, rect.right() - 30.0, "⛶", "Full screen (F)") {
                act = Some(PlayerAct::Fullscreen);
            }
            if button(ui, rect.right() - 68.0, "📤", "Open in a separate mpv window") {
                act = Some(PlayerAct::PopOut);
            }
            if button(ui, rect.right() - 106.0, "◱", "Picture-in-picture: a small video window that stays on top (I)") {
                act = Some(PlayerAct::Pip);
            }
            if button(ui, rect.right() - 144.0, "⚙", "Settings: speed, quality, subtitles") {
                menu_open = !menu_open;
            }
            if cover.is_none() && button(ui, rect.right() - 182.0, "📷", "Save a screenshot to Pictures/RustyTube") {
                act = Some(PlayerAct::Screenshot);
            }
        }
    }
    if let Some((title, left)) = ex.up_next.as_ref().filter(|_| !ex.pip && rect.height() > 160.0) {
        let card = Rect::from_center_size(rect.center(), Vec2::new((rect.width() - 40.0).min(420.0), 150.0));
        let p2 = ui.painter_at(rect);
        p2.rect_filled(rect, rr(12), Color32::from_black_alpha(150));
        p2.rect_filled(card, rr(14), Color32::from_black_alpha(220));
        p2.text(card.left_top() + Vec2::new(20.0, 18.0), Align2::LEFT_TOP, format!("Up next in {}", left.ceil() as u32), FontId::proportional(14.0), Color32::from_gray(190));
        let galley = p2.layout(title.clone(), FontId::proportional(17.0), Color32::WHITE, card.width() - 40.0);
        let galley_h = galley.size().y.min(46.0);
        p2.with_clip_rect(Rect::from_min_size(card.left_top() + Vec2::new(20.0, 42.0), Vec2::new(card.width() - 40.0, galley_h))).galley(card.left_top() + Vec2::new(20.0, 42.0), galley, Color32::WHITE);
        // A bar that empties as the countdown runs out.
        let bar = Rect::from_min_size(egui::pos2(card.left() + 20.0, card.top() + 94.0), Vec2::new(card.width() - 40.0, 3.0));
        p2.rect_filled(bar, rr(1), Color32::from_white_alpha(50));
        p2.rect_filled(Rect::from_min_size(bar.min, Vec2::new(bar.width() * (*left / 8.0).clamp(0.0, 1.0) as f32, 3.0)), rr(1), tc().accent);
        let row = Rect::from_min_size(egui::pos2(card.left() + 20.0, card.bottom() - 46.0), Vec2::new(card.width() - 40.0, 34.0));
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(Layout::left_to_right(Align::Center)));
        if c.add(egui::Button::new(RichText::new("  Cancel  ").size(15.0).color(Color32::WHITE)).fill(Color32::from_white_alpha(30))).clicked() {
            act = Some(PlayerAct::AutoplayCancel);
        }
        if c.add(egui::Button::new(RichText::new("  ▶ Play now  ").size(15.0).color(Color32::WHITE)).fill(tc().accent)).clicked() {
            act = Some(PlayerAct::AutoplayNow);
        }
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }
    if menu_open {
        let gear = Rect::from_center_size(egui::pos2(rect.right() - 144.0, rect.bottom() - 21.0), Vec2::new(36.0, 30.0));
        let (a, area) = player_menu(ui, p, ex, egui::pos2(rect.right() - 12.0, rect.bottom() - 62.0), id.with("menu_area"));
        if a.is_some() {
            act = a;
        }
        // Clicking anywhere else closes it.
        let outside = ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|q| !area.contains(q) && !gear.contains(q)));
        if outside || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            menu_open = false;
        }
    }
    ui.ctx().data_mut(|d| d.insert_temp(menu_id, menu_open));

    // A short message in the corner ("Skipped sponsor  Undo").
    if let Some((text, button)) = &ex.toast {
        let r = Rect::from_min_size(rect.min + Vec2::new(14.0, 14.0), Vec2::new((rect.width() - 28.0).max(60.0), 40.0));
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Min)));
        egui::Frame::default().fill(Color32::from_black_alpha(210)).corner_radius(rr(8)).inner_margin(Margin::symmetric(10, 6)).show(&mut c, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(text).color(Color32::WHITE).size(13.5));
                if let Some(b) = button {
                    if ui.add(egui::Button::new(RichText::new(*b).color(Color32::WHITE).size(13.0)).fill(Color32::from_gray(70))).clicked() {
                        act = Some(PlayerAct::Toast);
                    }
                }
            });
        });
    }
    act
}

// ---------- Chapters, subtitles and qualities of a video ----------

#[derive(Clone, Default)]
struct Chapter {
    start: f64,
    title: String,
}

#[derive(Clone)]
struct SubTrack {
    lang: String, // "en", "de", ...
    name: String, // "English (auto-generated)"
    url: String,
}

/// The transcript panel on the watch page.
struct Transcript {
    video: String,
    lang: String,
    lines: Option<Result<Vec<(f64, String)>, String>>, // (start time, words)
    search: String,
    last_cur: Option<usize>,
}

/// Download a caption track as a list of (start time, words).
fn fetch_transcript(url: &str) -> Result<Vec<(f64, String)>, String> {
    let url = if url.contains("fmt=") {
        url.split('&').map(|p| if p.starts_with("fmt=") { "fmt=json3" } else { p }).collect::<Vec<_>>().join("&")
    } else {
        format!("{url}&fmt=json3")
    };
    let text = ureq::get(&url).timeout(Duration::from_secs(15)).call().map_err(|e| e.to_string())?.into_string().map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|_| "YouTube sent something unexpected.".to_string())?;
    let mut lines: Vec<(f64, String)> = Vec::new();
    for e in v["events"].as_array().into_iter().flatten() {
        let Some(segs) = e["segs"].as_array() else { continue };
        let words: String = segs.iter().filter_map(|s| s["utf8"].as_str()).collect::<String>().replace('\n', " ");
        // Some captions have little formatting tags like <i>…</i>: leave those out.
        let mut plain = String::new();
        let mut in_tag = false;
        for ch in words.chars() {
            match ch {
                '<' => in_tag = true,
                '>' if in_tag => in_tag = false,
                _ if !in_tag => plain.push(ch),
                _ => {}
            }
        }
        let words = plain.replace("&amp;", "&").replace("&#39;", "'").replace("&quot;", "\"").split_whitespace().collect::<Vec<_>>().join(" ");
        if words.is_empty() {
            continue;
        }
        let t = e["tStartMs"].as_f64().unwrap_or(0.0) / 1000.0;
        // Automatic captions come in small pieces: join pieces that follow on quickly into lines.
        match lines.last_mut() {
            Some((t0, w)) if t - *t0 < 4.0 && w.len() + words.len() < 90 && !w.ends_with(['.', '?', '!']) => {
                w.push(' ');
                w.push_str(&words);
            }
            _ => lines.push((t, words)),
        }
    }
    if lines.is_empty() {
        return Err("This video's captions are empty.".into());
    }
    Ok(lines)
}

/// Which caption track to use for the transcript: yours if there is one, else the video's own.
fn pick_track(subs: &[SubTrack]) -> Option<&SubTrack> {
    let mine = my_language();
    let auto = |s: &&SubTrack| s.name.contains("auto-generated");
    subs.iter()
        .find(|s| s.lang.starts_with(&mine) && !auto(s))
        .or_else(|| subs.iter().find(|s| !auto(s)))
        .or_else(|| subs.iter().find(|s| s.lang.starts_with(&mine)))
        .or(subs.first())
}

// ---------- Clip maker ----------

struct Clip {
    video: String,
    start: f64,
    end: f64,
    gif: bool,
    busy: bool,
    result: Option<Result<PathBuf, String>>,
    preview: bool, // playing the clip: pause at its end
}

/// "1:02.5"
fn fmt_clip_time(t: f64) -> String {
    let t = t.max(0.0);
    let whole = t.floor() as u64;
    format!("{}.{}", fmt_duration(whole), ((t - whole as f64) * 10.0).round().min(9.0) as u64)
}

/// "1:02.5" / "62.5" / "1:00:02" -> seconds
fn parse_clip_time(s: &str) -> Option<f64> {
    let mut t = 0.0;
    for part in s.trim().split(':') {
        t = t * 60.0 + part.trim().parse::<f64>().ok()?;
    }
    Some(t)
}

/// Cut a piece of a video and save it as MP4 or GIF in Videos/RustyTube Clips.
fn make_clip(v: &Video, title: &str, start: f64, end: f64, gif: bool, cookies: Option<String>) -> Result<PathBuf, String> {
    let dir = user_dir("VIDEOS", "Videos").join("RustyTube Clips");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
    let safe: String = title.chars().map(|c| if c == '/' || c.is_control() { ' ' } else { c }).collect::<String>().trim().chars().take(80).collect();
    let safe = if safe.is_empty() { v.id.clone() } else { safe };
    let stamp = |t: f64| fmt_clip_time(t).replace(':', "-");
    let out = dir.join(format!("{safe} [{}–{}].{}", stamp(start), stamp(end), if gif { "gif" } else { "mp4" }));
    let tmp = dir.join(format!(".clip-{}-{}.mp4", std::process::id(), v.id));
    let _ = std::fs::remove_file(&tmp);
    let errors = |o: std::process::Output| -> String {
        let e = String::from_utf8_lossy(&o.stderr);
        e.lines().filter(|l| l.contains("ERROR") || l.contains("Error")).last().unwrap_or("it stopped with an error").trim().to_string()
    };
    // 1. The piece as MP4 (cut from your downloaded copy if you have one).
    if !v.file.is_empty() && std::path::Path::new(&v.file).exists() {
        let o = os::tool("ffmpeg")
            .args(["-y", "-v", "error", "-ss", &format!("{start:.2}"), "-to", &format!("{end:.2}"), "-i", &v.file])
            .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-c:a", "aac", "-movflags", "+faststart"])
            .arg(&tmp)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("Could not run ffmpeg: {e}"))?;
        if !o.status.success() {
            return Err(errors(o));
        }
    } else {
        let mut cmd = os::tool("yt-dlp");
        cmd.args(["--no-playlist", "--no-warnings", "--quiet", "--force-keyframes-at-cuts"])
            .args(["--download-sections", &format!("*{start:.2}-{end:.2}")])
            .args(["-f", "bv*+ba/b", "-S", if gif { "res:480,vcodec:h264,ext:mp4:m4a" } else { "res:1080,vcodec:h264,ext:mp4:m4a" }, "--merge-output-format", "mp4"])
            .arg("-o")
            .arg(&tmp);
        if let Some(f) = cookies {
            cmd.args(["--cookies", &f]);
        }
        let o = cmd.arg(v.url()).stdin(Stdio::null()).output().map_err(|e| format!("Could not run yt-dlp: {e}"))?;
        if !o.status.success() || !tmp.exists() {
            let _ = std::fs::remove_file(&tmp);
            return Err(errors(o));
        }
    }
    // 2. MP4: done. GIF: turn it into a GIF with a good colour palette.
    if gif {
        let o = os::tool("ffmpeg")
            .args(["-y", "-v", "error", "-i"])
            .arg(&tmp)
            .args(["-vf", "fps=15,scale='min(480,iw)':-2:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4", "-loop", "0"])
            .arg(&out)
            .stdin(Stdio::null())
            .output();
        let _ = std::fs::remove_file(&tmp);
        let o = o.map_err(|e| format!("Could not run ffmpeg: {e}"))?;
        if !o.status.success() {
            return Err(errors(o));
        }
    } else {
        std::fs::rename(&tmp, &out).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// YouTube's preview pictures for the seek bar: sheets of small frames.
#[derive(Clone)]
struct Storyboard {
    w: u32,
    h: u32,
    rows: u32,
    cols: u32,
    fps: f64, // frames per second of video
    urls: Vec<String>,
}

#[derive(Clone, Default)]
struct Media {
    storyboard: Option<Storyboard>,
    live: bool,
    chapters: Vec<Chapter>,
    subs: Vec<SubTrack>,
    heights: Vec<u32>, // video qualities you can pick
    live_piece: f64,   // a live stream: length of its pieces (seconds)
    live_window: f64,  // and how much of it YouTube keeps (seconds); 0 = unknown
}

/// A live stream's timing, from its playlist: (piece length, how far back you can go).
fn live_timing(v: &serde_json::Value) -> Option<(f64, f64)> {
    let url = v["formats"].as_array()?.iter().rev().find(|f| f["protocol"].as_str() == Some("m3u8_native") && f["vcodec"].as_str() != Some("none"))?["url"].as_str()?.to_string();
    let text = ureq::get(&url).timeout(Duration::from_secs(6)).call().ok()?.into_string().ok()?;
    let pieces: Vec<f64> = text.lines().filter_map(|l| l.strip_prefix("#EXTINF:")).filter_map(|l| l.trim_end_matches(',').split(',').next()?.parse().ok()).collect();
    if pieces.is_empty() {
        return None;
    }
    let total: f64 = pieces.iter().sum();
    Some((total / pieces.len() as f64, total))
}

/// Read chapters, subtitles and qualities from yt-dlp's video info.
fn parse_media(v: &serde_json::Value) -> Media {
    let chapters = v["chapters"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|c| Chapter {
                    start: c["start_time"].as_f64().unwrap_or(0.0),
                    title: c["title"].as_str().unwrap_or_default().to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    let vtt = |list: &serde_json::Value| -> Option<(String, String)> {
        let f = list.as_array()?.iter().find(|f| f["ext"] == "vtt")?;
        Some((f["url"].as_str()?.to_string(), f["name"].as_str().unwrap_or_default().to_string()))
    };
    let mut subs = Vec::new();
    // Subtitles the uploader added.
    if let Some(m) = v["subtitles"].as_object() {
        for (lang, list) in m {
            if lang == "live_chat" {
                continue;
            }
            if let Some((url, name)) = vtt(list) {
                subs.push(SubTrack { lang: lang.clone(), name: if name.is_empty() { lang.clone() } else { name }, url });
            }
        }
    }
    // YouTube's automatic captions: the original language, plus English if there's nothing else in English.
    if let Some(m) = v["automatic_captions"].as_object() {
        for (lang, list) in m {
            let base = lang.trim_end_matches("-orig");
            if !lang.ends_with("-orig") || subs.iter().any(|s| s.lang == base) {
                continue;
            }
            if let Some((url, name)) = vtt(list) {
                let name = name.trim_end_matches(" (Original)").to_string();
                subs.push(SubTrack { lang: base.to_string(), name: format!("{name} (auto-generated)"), url });
            }
        }
        if !subs.iter().any(|s| s.lang.starts_with("en")) {
            if let Some((url, _)) = m.get("en").and_then(vtt) {
                subs.push(SubTrack { lang: "en".into(), name: "English (auto-translated)".into(), url });
            }
        }
    }
    let mut heights: Vec<u32> = v["formats"]
        .as_array()
        .map(|a| a.iter().filter_map(|f| f["height"].as_u64()).map(|h| h as u32).filter(|h| [144, 240, 360, 480, 720, 1080, 1440, 2160].contains(h)).collect())
        .unwrap_or_default();
    heights.sort_unstable_by(|a, b| b.cmp(a));
    heights.dedup();
    let boards: Vec<&serde_json::Value> = v["formats"].as_array().map(|a| a.iter().filter(|f| f["format_note"].as_str() == Some("storyboard")).collect()).unwrap_or_default();
    let width = |f: &serde_json::Value| f["width"].as_u64().unwrap_or(0);
    let pick = boards.iter().copied().filter(|f| (120..=200).contains(&width(f))).max_by_key(|f| width(f)).or_else(|| boards.iter().copied().filter(|f| width(f) <= 320).max_by_key(|f| width(f)));
    let storyboard = pick.and_then(|f| {
        Some(Storyboard {
            w: f["width"].as_u64()? as u32,
            h: f["height"].as_u64()? as u32,
            rows: f["rows"].as_u64()? as u32,
            cols: f["columns"].as_u64()? as u32,
            fps: f["fps"].as_f64().filter(|x| *x > 0.0)?,
            urls: f["fragments"].as_array()?.iter().filter_map(|x| x["url"].as_str().map(String::from)).collect(),
        })
    }).filter(|s| !s.urls.is_empty() && s.rows > 0 && s.cols > 0);
    Media { storyboard, live: v["is_live"].as_bool() == Some(true), chapters, subs, heights, live_piece: 0.0, live_window: 0.0 }
}

/// mpv's format choice for a quality (0 = automatic, up to 1080p).
fn video_format(q: u32) -> String {
    if q == 0 {
        VIDEO_FORMAT.to_string()
    } else {
        format!("bestvideo[height<=?{q}][vcodec!^=av01]+bestaudio/best[height<=?{q}]/best")
    }
}

/// The chapter playing at `t`.
fn chapter_at(chapters: &[Chapter], t: f64) -> Option<&Chapter> {
    chapters.iter().rev().find(|c| t >= c.start)
}

// ---------- SponsorBlock ----------

#[derive(Clone)]
struct Segment {
    start: f64,
    end: f64,
    cat: String,
}

fn segment_name(cat: &str) -> &'static str {
    match cat {
        "sponsor" => "sponsor",
        "selfpromo" => "self-promotion",
        "interaction" => "“like and subscribe” reminder",
        _ => "segment",
    }
}

fn segment_color(cat: &str) -> Color32 {
    match cat {
        "sponsor" => Color32::from_rgb(0, 212, 0),
        "selfpromo" => Color32::from_rgb(255, 255, 0),
        _ => Color32::from_rgb(204, 0, 255),
    }
}

/// SHA-256 (used so SponsorBlock never learns exactly which video you watch).
fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

/// Sponsor, self-promotion and "like and subscribe" parts of a video, from SponsorBlock.
/// Only the first 4 characters of a scrambled (hashed) video ID are sent, so the service
/// can't tell which video you're watching; we pick ours out of the answer here.
fn fetch_segments(id: &str) -> Vec<Segment> {
    let hash = sha256_hex(id.as_bytes());
    let url = format!(
        "https://sponsor.ajay.app/api/skipSegments/{}?categories=%5B%22sponsor%22%2C%22selfpromo%22%2C%22interaction%22%5D",
        &hash[..4]
    );
    let Ok(resp) = ureq::get(&url).timeout(Duration::from_secs(8)).call() else { return Vec::new() };
    let Some(v) = resp.into_string().ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else { return Vec::new() };
    let mut out = Vec::new();
    for video in v.as_array().into_iter().flatten().filter(|x| x["videoID"] == id) {
        for s in video["segments"].as_array().into_iter().flatten() {
            if s["actionType"].as_str().is_some_and(|a| a != "skip") {
                continue;
            }
            let (Some(a), Some(b)) = (s["segment"][0].as_f64(), s["segment"][1].as_f64()) else { continue };
            if b - a >= 1.0 {
                out.push(Segment { start: a, end: b, cat: s["category"].as_str().unwrap_or_default().to_string() });
            }
        }
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

// ---------- Where you stopped in each video ----------

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Spot {
    pos: f64,
    dur: f64,
    at: u64, // when (seconds since 1970), to forget the oldest
}

fn positions_path() -> PathBuf {
    history_path().with_file_name("positions.json")
}

fn load_positions() -> HashMap<String, Spot> {
    std::fs::read_to_string(positions_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_positions(p: &mut HashMap<String, Spot>) {
    if p.len() > 600 {
        let mut list: Vec<(String, u64)> = p.iter().map(|(k, s)| (k.clone(), s.at)).collect();
        list.sort_by_key(|x| std::cmp::Reverse(x.1));
        for (k, _) in list.into_iter().skip(500) {
            p.remove(&k);
        }
    }
    if let Ok(s) = serde_json::to_string(p) {
        let _ = std::fs::write(positions_path(), s);
    }
}

thread_local! {
    /// How much of each video you've watched (0..1), for the red bar on thumbnails.
    static WATCHED: std::cell::RefCell<HashMap<String, f32>> = std::cell::RefCell::new(HashMap::new());
}

fn watched_fraction(id: &str) -> Option<f32> {
    WATCHED.with(|w| w.borrow().get(id).copied())
}

fn set_watched(id: &str, s: &Spot) {
    if s.dur > 0.0 {
        let f = (s.pos / s.dur).clamp(0.0, 1.0) as f32;
        WATCHED.with(|w| w.borrow_mut().insert(id.to_string(), f));
    }
}

fn seconds_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Should this video start where you left it? (Not near the start or end.)
fn resume_from(s: &Spot) -> Option<f64> {
    (s.dur > 90.0 && s.pos > 15.0 && s.pos < s.dur - 25.0).then_some(s.pos - 2.0)
}

// ---------- Search filters ----------

#[derive(Clone, Copy, Default, PartialEq)]
struct SearchFilter {
    date: u8, // 0 any, 1 last hour, 2 today, 3 this week, 4 this month, 5 this year
    kind: u8, // 0 any, 1 videos, 2 channels, 3 playlists
    dur: u8,  // 0 any, 1 under 4 min, 2 4–20 min, 3 over 20 min
    sort: u8, // 0 relevance, 1 upload date, 2 view count, 3 rating
}

const DATE_NAMES: [&str; 6] = ["Any time", "Last hour", "Today", "This week", "This month", "This year"];
const KIND_NAMES: [&str; 4] = ["Everything", "Videos", "Channels", "Playlists"];
const DUR_NAMES: [&str; 4] = ["Any length", "Under 4 minutes", "4–20 minutes", "Over 20 minutes"];
const SORT_NAMES: [&str; 4] = ["Relevance", "Upload date", "View count", "Rating"];

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// The YouTube search page address for a search with filters.
fn search_url(q: &str, f: &SearchFilter) -> String {
    // YouTube keeps filters in a tiny "protobuf" message in the `sp` parameter.
    let mut inner = Vec::new();
    if f.date > 0 {
        inner.extend([0x08, f.date]);
    }
    if f.kind > 0 {
        inner.extend([0x10, f.kind]);
    }
    if f.dur > 0 {
        inner.extend([0x18, [0, 1, 3, 2][f.dur as usize]]);
    }
    let mut sp = Vec::new();
    if f.sort > 0 {
        sp.extend([0x08, [0, 2, 3, 1][f.sort as usize]]);
    }
    if !inner.is_empty() {
        sp.extend([0x12, inner.len() as u8]);
        sp.extend(inner);
    }
    let mut url = format!("https://www.youtube.com/results?search_query={}", url_encode(q));
    if !sp.is_empty() {
        url += &format!("&sp={}", url_encode(&base64(&sp)));
    }
    url
}

/// A channel in search results.
#[derive(Clone)]
struct ChannelHit {
    name: String,
    url: String,
    photo: String,
    subs: Option<u64>,
}

fn fetch_channel_hits(url: &str) -> Result<Vec<ChannelHit>, String> {
    let out = os::tool("yt-dlp")
        .args(["--flat-playlist", "--dump-json", "--no-warnings", "--ignore-errors", "--playlist-end", "24"])
        .arg(url)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run yt-dlp: {e}"))?;
    let hits: Vec<ChannelHit> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["id"].as_str().is_some_and(|i| i.starts_with("UC")))
        .map(|v| {
            let mut photo = v["thumbnails"].as_array().and_then(|a| a.last()).and_then(|t| t["url"].as_str()).unwrap_or_default().to_string();
            if photo.starts_with("//") {
                photo = format!("https:{photo}");
            }
            ChannelHit {
                name: v["title"].as_str().or(v["channel"].as_str()).unwrap_or_default().to_string(),
                url: v["url"].as_str().unwrap_or_default().to_string(),
                photo,
                subs: v["channel_follower_count"].as_u64(),
            }
        })
        .collect();
    if hits.is_empty() && !out.status.success() {
        return Err("Couldn't search for channels.".into());
    }
    Ok(hits)
}

/// A drop-down filter button. Returns true if the choice changed.
fn filter_menu(ui: &mut egui::Ui, value: &mut u8, names: &[&str]) -> bool {
    let mut changed = false;
    let text = format!("{}  ⏷", names[*value as usize]);
    let active = *value > 0;
    let label = RichText::new(text).color(if active { tc().accent } else { tc().text });
    ui.menu_button(label, |ui| {
        for (i, n) in names.iter().enumerate() {
            if ui.selectable_label(*value as usize == i, *n).clicked() {
                *value = i as u8;
                changed = true;
                ui.close_menu();
            }
        }
    });
    changed
}

// ---------- New-upload alerts ----------

/// Turn upload alerts on (starts the small background checker, and starts it at login) or off.
fn set_alerts(on: bool) {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("rustytube"));
    os::set_login_item(on, &exe);
    if on {
        let mut c = Command::new(&exe);
        c.arg("--alerts");
        let _ = os::spawn_detached(c);
    }
    // When turned off, the checker notices the setting and stops by itself.
}

fn alerts_pid_running() -> bool {
    let Ok(pid) = std::fs::read_to_string(history_path().with_file_name("alerts.pid")) else { return false };
    let pid = pid.trim();
    pid != std::process::id().to_string()
        && os::pid_running_with(pid, "--alerts")
}

/// Show a desktop notification for a new video; clicking "Watch" opens it in RustyTube.
fn alert(title: String, body: String, open: Option<String>) {
    thread::spawn(move || {
        if os::notify(&title, &body, Some("Watch")) {
            let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("rustytube"));
            let mut c = Command::new(exe);
            match &open {
                Some(id) => c.args(["--open", id]),
                None => c.args(["--page", "subs"]),
            };
            let _ = os::spawn_detached(c);
        }
    });
}

/// One check for new uploads. Returns how many were new.
fn alerts_check() -> usize {
    let (config, _) = Config::load();
    let Some(acc) = config.current() else { return 0 };
    let Ok(vids) = fetch_as(&src(":ytsubs".into(), 20), Some(&acc.cookie_file)) else { return 0 };
    let seen_path = history_path().with_file_name("alerts_seen.json");
    let old: Option<Vec<String>> = std::fs::read_to_string(&seen_path).ok().and_then(|s| serde_json::from_str(&s).ok());
    let first_time = old.is_none();
    let mut seen = old.unwrap_or_default();
    let new: Vec<&Video> = vids.iter().filter(|v| !seen.contains(&v.id)).collect();
    if !first_time {
        if new.len() > 3 {
            alert(format!("{} new videos", new.len()), "From channels you subscribe to".into(), None);
        } else {
            for v in &new {
                let who = if v.channel.is_empty() { "A channel you subscribe to".to_string() } else { v.channel.clone() };
                alert(format!("{who} uploaded"), v.title.clone(), Some(v.id.clone()));
            }
        }
    }
    let n = new.len();
    let mut ids: Vec<String> = vids.into_iter().map(|v| v.id).collect();
    ids.extend(seen.drain(..));
    let mut uniq = std::collections::HashSet::new();
    ids.retain(|i| uniq.insert(i.clone()));
    ids.truncate(400);
    let _ = std::fs::write(seen_path, serde_json::to_string(&ids).unwrap_or_default());
    if first_time { 0 } else { n }
}

/// `rustytube --alerts`: check for new uploads every 15 minutes while alerts are on.
fn alerts_loop() {
    if alerts_pid_running() {
        return; // already running
    }
    let pid_file = history_path().with_file_name("alerts.pid");
    let _ = std::fs::write(&pid_file, std::process::id().to_string());
    thread::sleep(Duration::from_secs(20)); // let the desktop and network start first
    loop {
        if !Config::load().0.alerts {
            break;
        }
        alerts_check();
        // Sleep 15 minutes, but notice quickly if alerts are switched off.
        for _ in 0..15 {
            thread::sleep(Duration::from_secs(60));
            if !Config::load().0.alerts {
                break;
            }
        }
    }
    let _ = std::fs::remove_file(pid_file);
}

/// Picture-in-picture on KDE: keep the window above others and move it to the bottom-right corner.
/// (Wayland doesn't let apps do this themselves, so we ask KDE's window manager with a tiny script.)
fn kde_keep_above(on: bool, size: Vec2) {
    if !std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().contains("KDE") {
        return;
    }
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(400)); // let the title bar go first
        let place = if on {
            format!(
                "const a = workspace.clientArea(KWin.MaximizeArea, w); \
                 w.frameGeometry = {{x: a.x + a.width - {w} - 24, y: a.y + a.height - {h} - 24, width: {w}, height: {h}}};",
                w = size.x,
                h = size.y
            )
        } else {
            String::new()
        };
        let script = format!(
            "for (const w of workspace.windowList()) {{ if (w.resourceClass == \"rustytube\" && w.pid == {pid}) {{ w.keepAbove = {on}; {place} }} }}",
            pid = std::process::id()
        );
        let path = history_path().with_file_name("pip.js");
        if std::fs::write(&path, script).is_err() {
            return;
        }
        let q = |args: &[&str]| Command::new("qdbus6").args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok();
        q(&["org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting.unloadScript", "rustytube-pip"]);
        if let Some(out) = q(&["org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting.loadScript", &path.to_string_lossy(), "rustytube-pip"]) {
            let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !id.is_empty() && id != "-1" {
                q(&["org.kde.KWin", &format!("/Scripting/Script{id}"), "org.kde.kwin.Script.run"]);
                thread::sleep(Duration::from_millis(300));
            }
        }
        q(&["org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting.unloadScript", "rustytube-pip"]);
        let _ = std::fs::remove_file(path);
    });
}

// ---------- Extra info the player draws ----------

/// Everything `player_view` needs besides mpv itself.
#[derive(Clone, Default)]
struct Extras {
    media: Media,
    segments: Vec<Segment>,
    quality: u32,
    sub: String,
    sponsor: bool,
    toast: Option<(String, Option<&'static str>)>, // message, button
    pip: bool,
    local: bool, // playing a downloaded file
    ambient: bool,
    preview: Option<(TextureId, Rect)>, // seek-bar preview picture (texture, part of it)
    up_next: Option<(String, f64)>,      // autoplay countdown: title, seconds left
    live_behind: Option<f64>,            // a live stream: how many seconds behind live you are
}

/// The settings pop-up on the player (⚙): speed, quality, subtitles, SponsorBlock.
fn player_menu(ui: &mut egui::Ui, p: &Player, x: &Extras, anchor: egui::Pos2, id: egui::Id) -> (Option<PlayerAct>, Rect) {
    let mut act = None;
    let white = |s: &str| RichText::new(s).color(Color32::WHITE).size(13.5);
    let head = |s: &str| RichText::new(s).color(Color32::from_gray(170)).size(12.5);
    let speed = p.get_f64("speed").unwrap_or(1.0);
    let r = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .pivot(Align2::RIGHT_BOTTOM)
        .fixed_pos(anchor)
        .show(ui.ctx(), |ui| {
            egui::Frame::default()
                .fill(Color32::from_rgba_unmultiplied(20, 20, 20, 238))
                .corner_radius(rr(12))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_max_width(330.0);
                    ui.style_mut().visuals.selection.bg_fill = Color32::from_gray(90);
                    ui.style_mut().visuals.widgets.hovered.weak_bg_fill = Color32::from_gray(60);
                    ui.label(head("Playback speed"));
                    ui.horizontal_wrapped(|ui| {
                        for s in [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0] {
                            let t = if s == 1.0 { "Normal".to_string() } else { format!("{s}×") };
                            if ui.selectable_label((speed - s).abs() < 0.01, white(&t)).clicked() {
                                p.set("speed", &s.to_string());
                            }
                        }
                    });
                    if !x.media.heights.is_empty() && !x.local {
                        ui.add_space(6.0);
                        ui.label(head("Quality"));
                        ui.horizontal_wrapped(|ui| {
                            if ui.selectable_label(x.quality == 0, white("Auto")).on_hover_text("Up to 1080p").clicked() {
                                act = Some(PlayerAct::Quality(0));
                            }
                            for h in &x.media.heights {
                                if ui.selectable_label(x.quality == *h, white(&format!("{h}p"))).clicked() {
                                    act = Some(PlayerAct::Quality(*h));
                                }
                            }
                        });
                    }
                    if !x.media.subs.is_empty() && !x.local {
                        ui.add_space(6.0);
                        ui.label(head("Subtitles (C)"));
                        if ui.selectable_label(x.sub.is_empty(), white("Off")).clicked() {
                            act = Some(PlayerAct::Subs(String::new()));
                        }
                        for s in &x.media.subs {
                            if ui.selectable_label(x.sub == s.lang, white(&s.name)).clicked() {
                                act = Some(PlayerAct::Subs(s.lang.clone()));
                            }
                        }
                    }
                    if !x.pip {
                        ui.add_space(6.0);
                        let mut amb = x.ambient;
                        if ui.checkbox(&mut amb, white("Ambient mode")).on_hover_text("A soft glow around the video in its own colours.").changed() {
                            act = Some(PlayerAct::Ambient(amb));
                        }
                    }
                    if !x.local {
                        let mut on = x.sponsor;
                        if ui.checkbox(&mut on, white("Skip sponsors (SponsorBlock)")).on_hover_text("Skips sponsor segments, self-promotion and “like and subscribe” reminders.").changed() {
                            act = Some(PlayerAct::Sponsor(on));
                        }
                    }
                });
        });
    (act, r.response.rect)
}

// ---------- Live chat (for live streams) ----------

#[derive(Clone, Default)]
struct ChatMsg {
    id: String,
    author: String,
    channel: String, // the author's channel id
    text: String,
    kind: String,      // text, paid (Super Chat), sticker (Super Sticker), member, gift
    role: String,      // owner, mod, member, verified or ""
    badge: String,     // member badge picture
    badge_tip: String, // e.g. "Member (2 years)"
    amount: String,    // "$9.99" or the membership line
    color: u32,        // Super Chat colours (ARGB)
    head: u32,
    fg: u32,
    sticker: String,
    t: Option<u64>, // chat replay: when in the video (ms)
    mention: bool,  // mentions you
}

fn parse_chat_msg(m: &serde_json::Value) -> ChatMsg {
    let s = |k: &str| m[k].as_str().unwrap_or_default().to_string();
    let n = |k: &str| m[k].as_u64().unwrap_or(0) as u32;
    ChatMsg {
        id: s("id"),
        author: s("author"),
        channel: s("channel"),
        text: s("text"),
        kind: if m["kind"].is_string() { s("kind") } else { "text".into() },
        role: s("role"),
        badge: s("badge"),
        badge_tip: s("badge_tip"),
        amount: s("amount"),
        color: n("color"),
        head: n("head"),
        fg: n("fg"),
        sticker: s("sticker"),
        t: m["t"].as_u64(),
        mention: false,
    }
}

/// A YouTube colour number (ARGB) as a colour.
fn argb_color(n: u32, fallback: Color32) -> Color32 {
    if n == 0 {
        return fallback;
    }
    Color32::from_rgba_unmultiplied((n >> 16) as u8, (n >> 8) as u8, n as u8, (n >> 24) as u8)
}

struct Chat {
    video: String,
    msgs: std::collections::VecDeque<ChatMsg>,
    error: Option<String>,
    pid: Option<u32>,
    got_any: bool,
    // Typing in the chat
    send: Option<(String, String, usize)>, // (YouTube's send params, hint text, longest message)
    restricted: Option<String>,             // why you can't chat (e.g. subscribers only)
    emoji_ids: HashMap<String, String>,     // ":shortcut:" -> YouTube's emoji id (to send them)
    chan_emojis: Vec<EmojiItem>,            // the channel's own emojis, for the picker
    draft: String,
    sending: bool,
    send_error: Option<String>,
    // Mentions of you, and Super Chats pinned at the top for a while
    me: Vec<String>,
    pinned: Vec<(ChatMsg, f64)>, // message, until when
    // Chat replay (past streams)
    replay: bool,
    stdin: Option<std::process::ChildStdin>,
    later: std::collections::VecDeque<ChatMsg>, // fetched, shown when the video gets there
    from_ms: u64,
    end_ms: u64,
    done: bool,
    waiting: bool,
    last_ms: u64,
}

impl Chat {
    /// Ask the replay helper for something ("seek <ms>" or "more").
    fn ask(&mut self, cmd: &str) {
        use std::io::Write;
        if let Some(i) = self.stdin.as_mut() {
            if writeln!(i, "{cmd}").and_then(|_| i.flush()).is_ok() {
                self.waiting = true;
            }
        }
    }
}

enum ChatAct {
    Send(String),
    PopOut,
    PopIn,
}

/// Play a short sound (mentions).
fn ping_sound() {
    thread::spawn(os::ping_sound);
}

/// One chat message: name (with colours and badges), text, Super Chat cards.
/// Is this chat message from someone you blocked?
fn chat_blocked(m: &ChatMsg) -> bool {
    !m.channel.is_empty() && is_blocked(&format!("https://www.youtube.com/channel/{}", m.channel), "")
}

fn chat_line(ui: &mut egui::Ui, m: &ChatMsg) {
    let (name_color, name_bg) = match m.role.as_str() {
        "owner" => (Color32::BLACK, rgb(255, 214, 0)),
        "mod" => (rgb(94, 132, 241), Color32::TRANSPARENT),
        "member" => (rgb(43, 166, 64), Color32::TRANSPARENT),
        _ => (tc().sub, Color32::TRANSPARENT),
    };
    let icon = match m.role.as_str() {
        "mod" => " 🔧",
        "verified" => " ✔",
        _ => "",
    };
    let name = format!("{}{icon}", if m.role == "owner" { format!(" {} ", m.author) } else { m.author.clone() });
    let tag = NameTag { name: &name, color: name_color, bg: name_bg, badge: &m.badge };
    let resp = match m.kind.as_str() {
        "paid" | "sticker" | "member" => {
            let (fill, head, fg) = match m.kind.as_str() {
                "member" => (rgb(15, 157, 88), rgb(11, 128, 67), Color32::WHITE),
                _ => (argb_color(m.color, rgb(30, 136, 229)), argb_color(m.head, rgb(21, 101, 192)), argb_color(m.fg, Color32::WHITE)),
            };
            let fg = Color32::from_rgb(fg.r(), fg.g(), fg.b());
            let r = egui::Frame::default().fill(fill).corner_radius(rr(8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::Frame::default().fill(head).corner_radius(rr(8)).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&m.author).size(13.0).color(fg.gamma_multiply(0.8)));
                        ui.label(RichText::new(&m.amount).size(14.0).strong().color(fg));
                        if m.kind == "sticker" && !m.sticker.is_empty() {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
                            paint_emoji(ui.painter(), &m.sticker, r);
                        }
                    });
                });
                if !m.text.is_empty() {
                    egui::Frame::default().inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
                        emoji_label(ui, &m.text, 14.0, fg, None);
                    });
                }
            });
            ui.add_space(2.0);
            r.response.interact(Sense::click())
        }
        "gift" => ui.label(RichText::new(format!("🎁  {} {}", m.author, m.text)).size(13.0).color(tc().sub)).interact(Sense::click()),
        _ if m.mention => {
            egui::Frame::default()
                .fill(tc().accent.gamma_multiply(0.22))
                .corner_radius(rr(4))
                .inner_margin(Margin::symmetric(4, 2))
                .show(ui, |ui| emoji_label(ui, &m.text, 14.0, tc().text, Some(&tag)))
                .inner
        }
        _ => emoji_label(ui, &m.text, 14.0, tc().text, Some(&tag)),
    };
    let resp = if m.badge_tip.is_empty() { resp } else { resp.on_hover_text(&m.badge_tip) };
    if !m.text.is_empty() {
        resp.context_menu(|ui| {
            let tr = is_translated(&m.text);
            if ui.button(if tr { "Hide translation" } else { "🌐  Translate" }).clicked() {
                if tr {
                    forget_translation(&m.text);
                } else {
                    translate(&m.text);
                }
                ui.close_menu();
            }
            if ui.button("Copy text").clicked() {
                ui.ctx().copy_text(m.text.clone());
                ui.close_menu();
            }
            if !m.channel.is_empty() && ui.button(format!("⛔ Block {}", m.author)).clicked() {
                let link = format!("https://www.youtube.com/channel/{}", m.channel);
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("block_req"), (link, m.author.clone())));
                ui.close_menu();
            }
        });
        translation_ui(ui, &m.text, 13.5);
    }
}

/// The live chat (or chat replay) box: messages, pinned Super Chats and the typing box.
/// `window` = drawn in its own pop-out window.
fn chat_ui(ui: &mut egui::Ui, c: &mut Chat, signed: bool, chan_name: &str, window: bool, now: f64) -> Option<ChatAct> {
    let mut act = None;
    ui.horizontal(|ui| {
        ui.label(RichText::new(if c.replay { "💬  Chat replay" } else { "💬  Live chat" }).strong().color(tc().text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (label, tip) = if window { ("⬅  Back in the page", "Put the chat back under the video") } else { ("↗  Pop out", "Open the chat in its own window") };
            if ui.add(egui::Button::new(RichText::new(label).size(12.5).color(tc().sub)).frame(false)).on_hover_text(tip).clicked() {
                act = Some(if window { ChatAct::PopIn } else { ChatAct::PopOut });
            }
        });
    });
    // Super Chats stay pinned at the top for two minutes.
    c.pinned.retain(|(_, until)| *until > now);
    if !c.pinned.is_empty() {
        egui::ScrollArea::horizontal().id_salt("pinned").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
            ui.horizontal(|ui| {
                for (m, _) in c.pinned.iter().rev() {
                    let fill = if m.kind == "member" { rgb(15, 157, 88) } else { argb_color(m.head, rgb(21, 101, 192)) };
                    let text = format!("{}  {}", m.author.trim_start_matches('@'), m.amount);
                    let b = egui::Button::new(RichText::new(text).size(12.0).color(Color32::WHITE)).fill(fill).corner_radius(rr(12));
                    let tip = if m.text.is_empty() { m.amount.clone() } else { m.text.clone() };
                    ui.add(b).on_hover_text(tip);
                }
            });
        });
    }
    if let Some(e) = &c.error {
        ui.label(RichText::new(e).color(tc().sub));
    } else if !c.got_any {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(if c.replay { "Loading the chat replay…" } else { "Connecting to the chat…" }).color(tc().sub));
        });
    }
    let list_h = if window { (ui.available_height() - if c.replay { 10.0 } else { 70.0 }).max(120.0) } else { 280.0 };
    egui::ScrollArea::vertical().max_height(list_h).min_scrolled_height(list_h).stick_to_bottom(true).auto_shrink([false, !window]).id_salt("chat").show(ui, |ui| {
        ui.set_max_width(ui.available_width() - 12.0);
        for m in &c.msgs {
            chat_line(ui, m);
        }
    });
    if c.replay {
        return act;
    }
    // Typing in the chat
    ui.add_space(6.0);
    if !signed {
        ui.label(RichText::new("Sign in to chat.").size(13.0).color(tc().sub));
    } else if let Some(r) = &c.restricted {
        ui.label(RichText::new(format!("🔒  {r}")).size(13.0).color(tc().sub));
    } else if let Some((_, hint, max)) = c.send.clone() {
        ui.horizontal(|ui| {
            let w = ui.available_width() - 80.0;
            let te = emoji_edit(ui, &mut c.draft, false, 14.0, |e| e.hint_text(hint.as_str()).char_limit(max).desired_width(w).margin(Margin::symmetric(10, 6)).id_salt("chat_box"));
            emoji_picker(ui, if window { "chat-window" } else { "chat" }, &mut c.draft, &c.chan_emojis, chan_name);
            let enter = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if c.sending {
                ui.spinner();
            } else {
                let ok = !c.draft.trim().is_empty();
                let b = send_button(ui, ok);
                if ok && (b.clicked() || enter) {
                    act = Some(ChatAct::Send(c.draft.trim().to_string()));
                    te.request_focus();
                }
            }
        });
        if let Some(e) = &c.send_error {
            ui.label(RichText::new(format!("⚠ Couldn't send: {e}")).size(12.5).color(tc().error));
        }
    }
    act
}

/// Start reading a live stream's chat. The helper keeps running and prints new messages
/// every few seconds; we stop it (by its process id) when you leave the video.
fn start_chat(video: &str, cookies: Option<String>, replay: bool, tx: Sender<Msg>, ctx: egui::Context) -> Option<(u32, Option<std::process::ChildStdin>)> {
    // Only reads the chat; your login is used so YouTube says whether (and how) you can type in it.
    let req = serde_json::json!({ "mode": if replay { "chat_replay" } else { "chat" }, "cookies": cookies, "video": video }).to_string();
    let mut child = os::tool("python3")
        .args(["-I", "-c", HELPER, &req])
        .stdin(if replay { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let pid = child.id();
    let stdin = child.stdin.take();
    let out = child.stdout.take()?;
    let id = video.to_string();
    thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
            learn_emojis(&v["emojis"]);
            if v.get("send").is_some() || v.get("restricted").is_some() || v.get("emoji_ids").is_some() {
                let _ = tx.send(Msg::ChatInfo(id.clone(), v.clone()));
            }
            let msgs: Vec<ChatMsg> = v["messages"].as_array().into_iter().flatten().map(parse_chat_msg).collect();
            if v["ok"].as_bool() == Some(true) && v.get("seek").is_some() {
                let _ = tx.send(Msg::ChatReplay(id.clone(), msgs, v["seek"].as_u64(), v["done"].as_bool() == Some(true)));
                ctx.request_repaint();
                continue;
            }
            let r = if v["ok"].as_bool() == Some(true) {
                Ok(msgs)
            } else {
                Err(v["error"].as_str().unwrap_or("The chat stopped.").to_string())
            };
            let stop = r.is_err();
            if tx.send(Msg::Chat(id.clone(), r)).is_err() || stop {
                break;
            }
            ctx.request_repaint();
        }
        let _ = child.wait();
    });
    Some((pid, stdin))
}

// ---------- Search suggestions ----------

fn fetch_suggestions(q: &str) -> Vec<String> {
    let url = format!("https://suggestqueries.google.com/complete/search?client=firefox&ds=yt&oe=utf-8&q={}", url_encode(q));
    let Ok(r) = ureq::get(&url).timeout(Duration::from_secs(4)).call() else { return Vec::new() };
    let Some(v) = r.into_string().ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else { return Vec::new() };
    v[1].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).take(8).collect()
}

// ---------- Your stats ----------

#[derive(Default, Serialize, Deserialize)]
struct Stats {
    #[serde(default)]
    days: HashMap<i64, f64>, // day number -> seconds watched
    #[serde(default)]
    videos: HashMap<i64, u32>, // day number -> videos started
    #[serde(default)]
    channels: HashMap<String, f64>, // channel -> seconds watched
    #[serde(default)]
    shorts: HashMap<i64, u32>, // day number -> shorts watched (the doom scroll counter)
    #[serde(default)]
    shorts_secs: HashMap<i64, f64>, // day number -> seconds spent on shorts
}

/// A line about your scrolling: each short is about one phone screen (15 cm) of thumb travel.
fn doom_line(today: u32, all: u32, week_secs: f64) -> String {
    if all == 0 {
        return "No shorts yet. Every short you watch counts here.".into();
    }
    let metres = all as f64 * 0.15;
    let far = if metres >= 1000.0 {
        format!("{:.1} km", metres / 1000.0)
    } else {
        format!("{metres:.0} m")
    };
    let like = [(8848.0, "Mount Everest"), (828.0, "the Burj Khalifa"), (330.0, "the Eiffel Tower"), (93.0, "the Statue of Liberty"), (11.0, "a house")]
        .iter()
        .find(|(h, _)| metres >= *h)
        .map(|(h, name)| format!(" That's {:.1}× the height of {name}.", metres / h).replace(".0×", "×"))
        .unwrap_or_default();
    let pace = if today > 0 { format!(" {today} today.") } else { String::new() };
    let week = if week_secs >= 60.0 { format!(" {} on Shorts in the last 7 days.", fmt_watch(week_secs)) } else { String::new() };
    format!("You've scrolled past about {far} of shorts.{like}{pace}{week}")
}

fn stats_path() -> PathBuf {
    history_path().with_file_name("stats.json")
}

fn load_stats() -> Stats {
    std::fs::read_to_string(stats_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_stats(s: &Stats) {
    if let Ok(t) = serde_json::to_string(s) {
        let _ = std::fs::write(stats_path(), t);
    }
}

/// Your time zone's distance from UTC, in seconds (so days start at your midnight).
fn tz_offset() -> i64 {
    static OFF: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *OFF.get_or_init(os::tz_offset_secs)
}

fn today() -> i64 {
    (seconds_now() as i64 + tz_offset()).div_euclid(86400)
}

fn weekday(day: i64) -> &'static str {
    // Day 0 (1 Jan 1970) was a Thursday.
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][day.rem_euclid(7) as usize]
}

/// "2 h 5 min", "35 min", "less than a minute"
fn fmt_watch(secs: f64) -> String {
    let m = (secs / 60.0).round() as u64;
    match m {
        0 if secs > 0.0 => "under a minute".into(),
        0 => "0 min".into(),
        1..=59 => format!("{m} min"),
        _ => format!("{} h {} min", m / 60, m % 60),
    }
}

/// Short form for chart labels: "1h05", "35m".
fn fmt_watch_short(secs: f64) -> String {
    let m = (secs / 60.0).round() as u64;
    if m == 0 {
        return "<1m".into();
    }
    if m >= 60 {
        format!("{}h{:02}", m / 60, m % 60)
    } else {
        format!("{m}m")
    }
}

// ---------- Right-click menu on videos ----------

const CARD_PLAY_NEXT: u8 = 1;
const CARD_QUEUE: u8 = 2;
const CARD_HIDE: u8 = 3;
const CARD_HIDE_CHANNEL: u8 = 4;
const CARD_REMOVE_HISTORY: u8 = 5;
const CARD_BLOCK: u8 = 6;

fn card_menu(ui: &mut egui::Ui, v: &Video) {
    let pick = |ui: &mut egui::Ui, label: &str, act: u8| {
        if ui.button(label).clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("card_act"), (v.clone(), act)));
            ui.close_menu();
        }
    };
    pick(ui, "▶  Play next", CARD_PLAY_NEXT);
    pick(ui, "☰  Add to queue", CARD_QUEUE);
    ui.separator();
    pick(ui, "🚫  Not interested", CARD_HIDE);
    if !v.channel_url.is_empty() {
        pick(ui, &format!("🚫  Don't recommend {}", if v.channel.is_empty() { "this channel" } else { &v.channel }), CARD_HIDE_CHANNEL);
    }
    if !v.channel_url.is_empty() || !v.channel.is_empty() {
        pick(ui, &format!("⛔  Block {}", if v.channel.is_empty() { "this channel" } else { &v.channel }), CARD_BLOCK);
    }
    if ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::new("history_page"))).unwrap_or(false) {
        ui.separator();
        pick(ui, "🗑  Remove from history", CARD_REMOVE_HISTORY);
    }
}

// ---------- Ambient mode ----------

/// A soft glow around the video in its own colours: a tiny copy of the picture,
/// stretched out and fading away from the player's edges.
fn paint_ambient(ui: &egui::Ui, tex: TextureId, rect: Rect, strength: f32) {
    let spread = (rect.width() * 0.09).clamp(40.0, 110.0);
    let outer = rect.expand(spread);
    let mut mesh = egui::Mesh::with_texture(tex);
    let a = (255.0 * strength) as u8;
    let inner_col = Color32::from_rgba_premultiplied(a, a, a, a);
    let uv = [egui::pos2(0.0, 0.0), egui::pos2(1.0, 0.0), egui::pos2(1.0, 1.0), egui::pos2(0.0, 1.0)];
    let inner = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
    let out = [outer.left_top(), outer.right_top(), outer.right_bottom(), outer.left_bottom()];
    for i in 0..4 {
        mesh.vertices.push(egui::epaint::Vertex { pos: inner[i], uv: uv[i], color: inner_col });
    }
    for i in 0..4 {
        mesh.vertices.push(egui::epaint::Vertex { pos: out[i], uv: uv[i], color: Color32::TRANSPARENT });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    for i in 0..4u32 {
        let j = (i + 1) % 4;
        mesh.add_triangle(i, j, 4 + j);
        mesh.add_triangle(i, 4 + j, 4 + i);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

// ---------- KDE window tricks ----------

/// Run a tiny KDE (KWin) script on RustyTube's own window, called `w` in `body`.
/// Wayland doesn't let apps hide themselves from the taskbar or stay on top; KDE can.
fn kwin_script(body: &str) -> bool {
    if !std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().contains("KDE") {
        return false;
    }
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let name = format!("rustytube-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    let script = format!(
        "for (const w of workspace.windowList()) {{ if (w.resourceClass == \"rustytube\" && w.pid == {pid}) {{ {body} }} }}",
        pid = std::process::id()
    );
    let path = history_path().with_file_name(format!("{name}.js"));
    if std::fs::write(&path, script).is_err() {
        return false;
    }
    let q = |args: &[&str]| Command::new("qdbus6").args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok();
    let mut ok = false;
    if let Some(out) = q(&["org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting.loadScript", &path.to_string_lossy(), &name]) {
        let id = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !id.is_empty() && id != "-1" {
            q(&["org.kde.KWin", &format!("/Scripting/Script{id}"), "org.kde.kwin.Script.run"]);
            ok = true;
            thread::sleep(Duration::from_millis(250));
        }
    }
    q(&["org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting.unloadScript", &name]);
    let _ = std::fs::remove_file(path);
    ok
}

/// Hide the window into the tray (off the taskbar), or bring it back.
// ---------- Discord status ----------

/// What to show on Discord.
#[derive(Clone, PartialEq)]
struct Presence {
    id: String,
    title: String,
    channel: String,
    paused: bool,
    live: bool,
    start_ms: i64, // when the video "started", so Discord can show the time
    end_ms: i64,
}

/// How the Discord connection is going (shown in Settings).
static DISCORD_STATUS: Mutex<String> = Mutex::new(String::new());

fn unix_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Talks to the Discord app on this computer through its local socket.
struct DiscordIpc {
    sock: Box<dyn os::Duplex>,
}

impl DiscordIpc {
    fn connect(client_id: &str) -> Result<Self, String> {
        let sock = os::discord_connect().ok_or("Discord isn't running")?;
        let mut d = DiscordIpc { sock };
        d.send(0, &serde_json::json!({ "v": 1, "client_id": client_id }))?;
        let (op, reply) = d.recv()?;
        if op == 2 || reply["evt"].as_str() != Some("READY") {
            let msg = reply["message"].as_str().unwrap_or("Discord said no");
            return Err(if msg.contains("Client ID") { "Discord doesn't know that Application ID".into() } else { msg.to_string() });
        }
        Ok(d)
    }

    fn send(&mut self, op: u32, v: &serde_json::Value) -> Result<(), String> {
        use std::io::Write;
        let body = v.to_string();
        let mut buf = Vec::with_capacity(8 + body.len());
        buf.extend(op.to_le_bytes());
        buf.extend((body.len() as u32).to_le_bytes());
        buf.extend(body.as_bytes());
        self.sock.write_all(&buf).map_err(|e| e.to_string())
    }

    fn recv(&mut self) -> Result<(u32, serde_json::Value), String> {
        let mut head = [0u8; 8];
        self.sock.read_exact(&mut head).map_err(|e| e.to_string())?;
        let op = u32::from_le_bytes(head[0..4].try_into().unwrap());
        let len = u32::from_le_bytes(head[4..8].try_into().unwrap()) as usize;
        let mut body = vec![0u8; len.min(1 << 20)];
        self.sock.read_exact(&mut body).map_err(|e| e.to_string())?;
        Ok((op, serde_json::from_slice(&body).unwrap_or_default()))
    }

    fn set(&mut self, p: Option<&Presence>) -> Result<(), String> {
        let activity = p.map(|p| {
            let cut = |s: &str, n: usize| -> String { if s.chars().count() > n { s.chars().take(n - 1).collect::<String>() + "…" } else { s.to_string() } };
            let mut a = serde_json::json!({
                "type": 3, // "Watching"
                "details": cut(if p.title.is_empty() { "A YouTube video" } else { &p.title }, 128),
                "state": cut(&if p.paused { format!("⏸ Paused · {}", p.channel) } else if p.live { format!("🔴 Live · {}", p.channel) } else { format!("by {}", p.channel) }, 128),
                "assets": { "large_image": format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", p.id), "large_text": cut(&p.title, 128),
                    // The little logo in the corner: a Rich Presence picture named "rustytube" in your Discord app (shows nothing until it's uploaded).
                    "small_image": "rustytube", "small_text": "RustyTube" },
                "buttons": [{ "label": "Watch on YouTube", "url": format!("https://www.youtube.com/watch?v={}", p.id) }],
            });
            if !p.paused {
                a["timestamps"] = if p.end_ms > p.start_ms && !p.live { serde_json::json!({ "start": p.start_ms, "end": p.end_ms }) } else { serde_json::json!({ "start": p.start_ms }) };
            }
            a
        });
        let msg = serde_json::json!({ "cmd": "SET_ACTIVITY", "args": { "pid": std::process::id(), "activity": activity }, "nonce": unix_ms().to_string() });
        self.send(1, &msg)?;
        let (op, reply) = self.recv()?;
        if op == 2 || reply["evt"].as_str() == Some("ERROR") {
            return Err(reply["data"]["message"].as_str().unwrap_or("Discord didn't accept it").to_string());
        }
        Ok(())
    }
}

/// RustyTube's own Discord application (its name, logo and "rustytube" picture show in the status).
/// Everyone uses it, so nobody has to make their own. It's a public number, not a secret.
const DISCORD_APP_ID: &str = "1581401685346095106";

/// The Discord helper thread: send it what to show (`None` = nothing), with your Application ID.
fn start_discord() -> Sender<(String, Option<Presence>)> {
    let (tx, rx) = channel::<(String, Option<Presence>)>();
    thread::spawn(move || {
        let mut conn: Option<(String, DiscordIpc)> = None;
        let mut want: Option<(String, Option<Presence>)> = None;
        loop {
            // Wait for news (or retry a failed send every 20 s).
            match rx.recv_timeout(Duration::from_secs(20)) {
                Ok(w) => want = Some(w),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return,
            }
            while let Ok(w) = rx.try_recv() {
                want = Some(w); // only the newest matters
            }
            let Some((id, p)) = want.clone() else { continue };
            if id.is_empty() {
                conn = None; // turned off: closing the connection clears the status
                *DISCORD_STATUS.lock().unwrap() = String::new();
                want = None;
                continue;
            }
            if conn.as_ref().is_none_or(|(cid, _)| *cid != id) {
                match DiscordIpc::connect(&id) {
                    Ok(c) => conn = Some((id.clone(), c)),
                    Err(e) => {
                        *DISCORD_STATUS.lock().unwrap() = format!("⚠ {e}");
                        continue;
                    }
                }
            }
            let ok = conn.as_mut().map(|(_, c)| c.set(p.as_ref()));
            match ok {
                Some(Ok(())) => {
                    *DISCORD_STATUS.lock().unwrap() = "✔ Connected to Discord".into();
                    want = None;
                }
                Some(Err(e)) => {
                    *DISCORD_STATUS.lock().unwrap() = format!("⚠ {e}");
                    conn = None;
                }
                None => {}
            }
            thread::sleep(Duration::from_secs(4)); // Discord allows about one change every few seconds
        }
    });
    tx
}

// ---------- Watch together ----------

/// A Watch together room. Everyone's RustyTube sends small messages through a relay server
/// (ntfy.sh unless you pick another), so it works over the internet with no setup.
struct Together {
    code: String,
    me: String, // this RustyTube's random id
    name: String,
    server: String,
    members: HashMap<String, (String, f64)>, // id -> (name, last heard)
    stop: Arc<AtomicBool>,
    out: Sender<String>,
    connected: bool,
    said_hello: bool,
    applying_until: f64, // ignore our own player changes until then (they came from a friend)
    last: Option<(String, bool, f64, f64)>, // video, paused, position, when
    pending: bool,
    last_send: f64,
    last_beat: f64,
    want: Option<SyncTo>, // where a friend is: get there once this video has loaded
}

/// Where a friend is in a video (Watch together). Skipping takes a moment to buffer,
/// so we check again after each skip and aim a little ahead until we're within half a second.
#[derive(Clone)]
struct SyncTo {
    video: String,
    paused: bool,
    pos: f64,
    at_ms: i64,      // when they were at `pos`
    tries: u8,
    next_check: f64, // app time
    lead: f64,       // how far ahead to aim (learned from the last skip)
}

fn random_text(n: usize) -> String {
    use std::hash::{BuildHasher, Hasher};
    const A: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    let mut x = h.finish() | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            A[(x % A.len() as u64) as usize] as char
        })
        .collect()
}

impl Together {
    fn join(code: &str, name: &str, server: &str, tx: Sender<Msg>, ctx: egui::Context) -> Self {
        let code = code.trim().to_lowercase();
        let server = if server.trim().is_empty() { "https://ntfy.sh".to_string() } else { server.trim().trim_end_matches('/').to_string() };
        let topic = format!("{server}/rustytube-together-{code}");
        let stop = Arc::new(AtomicBool::new(false));
        // Listen for the room's messages.
        {
            let (stop, topic, code, ctx) = (stop.clone(), topic.clone(), code.clone(), ctx.clone());
            thread::spawn(move || {
                use std::io::BufRead;
                let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(90)).build();
                while !stop.load(Ordering::Relaxed) {
                    match agent.get(&format!("{topic}/json")).call() {
                        Ok(r) => {
                            for line in std::io::BufReader::new(r.into_reader()).lines().map_while(Result::ok) {
                                if stop.load(Ordering::Relaxed) {
                                    return;
                                }
                                let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
                                match v["event"].as_str() {
                                    Some("open") => {
                                        let _ = tx.send(Msg::TogetherOnline(code.clone(), true));
                                    }
                                    Some("message") => {
                                        if let Some(m) = v["message"].as_str().and_then(|m| serde_json::from_str(m).ok()) {
                                            let _ = tx.send(Msg::TogetherIn(code.clone(), m));
                                        }
                                    }
                                    _ => {}
                                }
                                ctx.request_repaint();
                            }
                        }
                        Err(_) => {}
                    }
                    let _ = tx.send(Msg::TogetherOnline(code.clone(), false));
                    ctx.request_repaint();
                    thread::sleep(Duration::from_secs(3));
                }
            });
        }
        // Send our messages.
        let (out, rx) = channel::<String>();
        {
            let topic = topic.clone();
            thread::spawn(move || {
                let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build();
                for body in rx {
                    for _ in 0..2 {
                        if agent.post(&topic).send_string(&body).is_ok() {
                            break;
                        }
                        thread::sleep(Duration::from_secs(2));
                    }
                }
            });
        }
        Together {
            code,
            me: random_text(12),
            name: if name.trim().is_empty() { "Someone".into() } else { name.trim().chars().take(24).collect() },
            server,
            members: HashMap::new(),
            stop,
            out,
            connected: false,
            said_hello: false,
            applying_until: 0.0,
            last: None,
            pending: false,
            last_send: f64::NEG_INFINITY,
            last_beat: 0.0,
            want: None,
        }
    }

    fn say(&self, kind: &str, state: Option<(&Video, &str, f64, bool)>) {
        let mut m = serde_json::json!({ "from": self.me, "name": self.name, "k": kind, "ts": unix_ms() });
        if let Some((v, title, pos, paused)) = state {
            m["v"] = v.id.clone().into();
            m["title"] = title.into();
            m["channel"] = v.channel.clone().into();
            m["pos"] = pos.into();
            m["paused"] = paused.into();
        }
        let _ = self.out.send(m.to_string());
    }
}

impl Drop for Together {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

// ---------- The notification bell ----------

/// One of YouTube's notifications (new uploads, live streams, replies…).
#[derive(Clone)]
struct Notif {
    id: u64,
    text: String,
    time: String,
    photo: String,
    thumb: String,
    video: Option<Video>,
    url: String,
    read: bool,
}

fn parse_notifs(v: &serde_json::Value) -> Vec<Notif> {
    v["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|n| {
            let s = |k: &str| n[k].as_str().unwrap_or_default().to_string();
            let text = s("text");
            Notif {
                id: s("id").parse().unwrap_or(0),
                time: s("time"),
                photo: s("photo"),
                thumb: s("thumb"),
                video: Some(s("video")).filter(|i| !i.is_empty()).map(|id| Video {
                    id,
                    title: text.split_once(": ").map_or(text.as_str(), |(_, t)| t).to_string(),
                    channel: text.split_once(" uploaded: ").or(text.split_once(" is live: ")).map(|(c, _)| c.to_string()).unwrap_or_default(),
                    channel_url: String::new(),
                    duration: None,
                    views: None,
                    short: n["short"].as_bool() == Some(true),
                    file: String::new(),
                    live: false,
                }),
                url: s("url"),
                read: n["read"].as_bool() == Some(true),
                text,
            }
        })
        .collect()
}

/// A bell drawn with shapes (so it looks the same in every theme), with the unread count on it.
fn bell_button(ui: &mut egui::Ui, unread: usize, open: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(36.0, 32.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Notifications");
    let p = ui.painter();
    if resp.hovered() || open {
        p.circle_filled(r.center(), 16.0, tc().hover);
    }
    let c = r.center() + Vec2::new(0.0, -1.0);
    let col = tc().text;
    let stroke = egui::Stroke::new(1.7_f32, col);
    // dome, sides and rim
    let mut pts = vec![];
    for i in 0..=12 {
        let a = std::f32::consts::PI * (1.0 + i as f32 / 12.0);
        pts.push(c + Vec2::new(5.5 * a.cos(), -3.0 + 5.5 * a.sin()));
    }
    let mut shape = vec![c + Vec2::new(-7.5, 6.0), c + Vec2::new(-5.5, 3.5)];
    shape.extend(pts);
    shape.extend([c + Vec2::new(5.5, 3.5), c + Vec2::new(7.5, 6.0)]);
    p.add(egui::Shape::closed_line(shape, stroke));
    p.circle_filled(c + Vec2::new(0.0, 8.6), 1.9, col); // clapper
    p.line_segment([c + Vec2::new(0.0, -10.2), c + Vec2::new(0.0, -8.6)], stroke);
    if unread > 0 {
        let label = if unread > 9 { "9+".to_string() } else { unread.to_string() };
        let galley = p.layout_no_wrap(label, FontId::proportional(10.5), Color32::WHITE);
        let w = (galley.size().x + 8.0).max(16.0);
        let badge = Rect::from_center_size(r.center() + Vec2::new(8.0, -8.0), Vec2::new(w, 15.0));
        p.rect_filled(badge, rr(8), rgb(204, 0, 0));
        p.galley(badge.center() - galley.size() / 2.0, galley, Color32::WHITE);
    }
    resp
}

// ---------- Go-live alerts ----------

static LIVE_ALERTS_OFF: AtomicBool = AtomicBool::new(false);

/// Every few minutes, check which channels you subscribe to are live, and show a notification for new ones.
/// Only one RustyTube (if several are open) does this, so you don't get the same alert twice.
fn start_live_alerts(tx: Sender<Msg>, ctx: egui::Context) {
    let test = std::env::var_os("RUSTYTUBE_ALERT_TEST").is_some(); // hidden test option: alert for one stream at once
    if std::env::var_os("RUSTYTUBE_MUTE").is_some() && !test {
        return; // test runs don't check
    }
    thread::spawn(move || {
        let lock_path = os::runtime_dir().join("rustytube-live-alerts.lock");
        let Ok(lock) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&lock_path) else { return };
        let mut known: Option<(String, HashSet<String>)> = None;
        thread::sleep(Duration::from_secs(if test { 5 } else { 30 }));
        loop {
            let ck = COOKIES.lock().unwrap().clone();
            let mine = lock.try_lock().is_ok() || test; // stays ours while this RustyTube runs
            if let (true, false, Some(ck)) = (mine, LIVE_ALERTS_OFF.load(Ordering::Relaxed), ck) {
                if let Ok(v) = run_helper(Some(&ck), "live", "", "", Some("subs")) {
                    let list = helper_videos(&v);
                    let ids: HashSet<String> = list.iter().map(|v| v.id.clone()).collect();
                    match &known {
                        Some((who, old)) if *who == ck => {
                            let new: Vec<Video> = list.into_iter().filter(|v| !old.contains(&v.id)).collect();
                            live_notify(new, &tx, &ctx);
                        }
                        // The first check only notes who's live already (no pile of alerts when RustyTube starts).
                        _ if test => live_notify(list.into_iter().take(1).collect(), &tx, &ctx),
                        _ => {}
                    }
                    known = Some((ck, ids));
                }
            }
            thread::sleep(Duration::from_secs(if test { 3600 } else { 180 }));
        }
    });
}

/// Desktop notifications for streams that just started. Clicking "Watch" opens it in RustyTube.
fn live_notify(new: Vec<Video>, tx: &Sender<Msg>, ctx: &egui::Context) {
    if new.is_empty() {
        return;
    }
    let notify = |title: String, body: String, open: Msg| {
        let (tx, ctx) = (tx.clone(), ctx.clone());
        thread::spawn(move || {
            if os::notify(&title, &body, Some("Watch")) {
                let _ = tx.send(open);
                tray_show_window(&ctx, true);
                ctx.request_repaint();
            }
        });
    };
    if new.len() > 3 {
        let names: Vec<String> = new.iter().map(|v| v.channel.clone()).take(5).collect();
        notify(format!("{} channels you follow went live", new.len()), names.join(", "), Msg::OpenLivePage);
    } else {
        for v in new {
            let who = if v.channel.is_empty() { "A channel you follow".to_string() } else { v.channel.clone() };
            notify(format!("🔴 {who} is live"), v.title.clone(), Msg::OpenLive(v));
        }
    }
}

fn tray_show_window(ctx: &egui::Context, show: bool) {
    // Windows: hide or show the window directly, because a hidden egui window stops running its own code.
    #[cfg(windows)]
    if win_show_window(show) {
        WINDOW_HIDDEN.store(!show, Ordering::Relaxed);
        ctx.request_repaint();
        return;
    }
    let body = if show {
        "w.skipTaskbar = false; w.skipSwitcher = false; w.skipPager = false; w.minimized = false; workspace.activeWindow = w;"
    } else {
        "w.minimized = true; w.skipTaskbar = true; w.skipSwitcher = true; w.skipPager = true;"
    };
    if !kwin_script(body) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(!show));
        if show {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }
    WINDOW_HIDDEN.store(!show, Ordering::Relaxed);
    ctx.request_repaint();
}

static WINDOW_HIDDEN: AtomicBool = AtomicBool::new(false);

/// Windows: the main window's handle (HWND), saved at start-up.
#[cfg(windows)]
static WIN_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Windows: hide the window (off the taskbar too) or bring it back to the front. False if there's no window handle.
#[cfg(windows)]
fn win_show_window(show: bool) -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
    }
    const SW_HIDE: i32 = 0;
    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;
    let hwnd = WIN_HWND.load(Ordering::Relaxed);
    if hwnd == 0 {
        return false;
    }
    unsafe {
        if show {
            ShowWindow(hwnd, SW_SHOW);
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
        } else {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
    true
}

/// The tray's "Quit": save and close (even from the tray, with the window hidden).
fn tray_quit(ctx: egui::Context) {
    QUITTING.store(true, Ordering::Relaxed);
    // A hidden window doesn't get to run, so bring it back for a moment: then it can save where you are and close.
    thread::spawn(move || {
        if WINDOW_HIDDEN.load(Ordering::Relaxed) {
            tray_show_window(&ctx, true);
            thread::sleep(Duration::from_millis(300));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        ctx.request_repaint();
        // If it still hasn't closed, end anyway.
        thread::sleep(Duration::from_secs(4));
        end_now(0);
    });
}

fn end_now(code: i32) -> ! {
    os::end_now(code)
}

// ---------- Only one RustyTube at a time ----------

/// Test copies (RUSTYTUBE_MUTE) don't take part, unless testing this (RUSTYTUBE_INSTANCE_TEST).
fn single_instance() -> bool {
    std::env::var_os("RUSTYTUBE_MUTE").is_none() || std::env::var_os("RUSTYTUBE_INSTANCE_TEST").is_some()
}

/// If RustyTube is already running, pass it `cmd` ("show", "open VIDEO_ID" or "page subs") and return true (then this one quits).
fn wake_running_copy(cmd: &str) -> bool {
    os::instance_send(cmd)
}

/// Listen for other RustyTubes starting up: they ask us to show our window instead of opening a second copy.
fn listen_for_copies(ctx: egui::Context, tx: Sender<Msg>) {
    os::instance_listen(move |line| {
        if let Some(id) = line.strip_prefix("open ").filter(|id| !id.is_empty() && id.len() < 40) {
            let v = Video { id: id.to_string(), title: String::new(), channel: String::new(), channel_url: String::new(), duration: None, views: None, short: false, file: String::new(), live: false };
            let _ = tx.send(Msg::OpenLive(v));
        } else if let Some(page) = line.strip_prefix("page ") {
            let _ = tx.send(Msg::GoPage(page.to_string()));
        }
        if !line.is_empty() {
            tray_show_window(&ctx, true);
        }
    });
}
static QUITTING: AtomicBool = AtomicBool::new(false);

// ---------- Tray icon (Linux; on Windows closing the window quits) ----------

#[cfg(target_os = "linux")]
type TrayHandle = ksni::blocking::Handle<RtTray>;
#[cfg(windows)]
type TrayHandle = WinTray;
#[cfg(not(any(target_os = "linux", windows)))]
type TrayHandle = ();

/// Windows: the tray icon next to the clock. Its clicks and menu are handled as they happen
/// (by Windows' message loop), so they work while the window is hidden too.
#[cfg(windows)]
struct WinTray {
    icon: tray_icon::TrayIcon,
}

#[cfg(windows)]
impl WinTray {
    fn new(ctx: egui::Context, tx: Sender<Msg>, remote: Arc<Mutex<Option<player::Remote>>>) -> Option<WinTray> {
        use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
        use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
        let show = MenuItem::new("Show RustyTube", true, None);
        let pause = MenuItem::new("Play / Pause", true, None);
        let next = MenuItem::new("Next in queue", true, None);
        let quit = MenuItem::new("Quit", true, None);
        let menu = Menu::new();
        menu.append_items(&[&show, &PredefinedMenuItem::separator(), &pause, &next, &PredefinedMenuItem::separator(), &quit]).ok()?;
        let (show_id, pause_id, next_id, quit_id) = (show.id().clone(), pause.id().clone(), next.id().clone(), quit.id().clone());
        let c = ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            if e.id == show_id {
                tray_show_window(&c, true);
            } else if e.id == pause_id {
                // Talks to the player directly, so it works while the window is hidden.
                if let Some(r) = remote.lock().unwrap().as_ref() {
                    r.command(&["cycle", "pause"]);
                }
            } else if e.id == next_id {
                let _ = tx.send(Msg::TrayNext);
                c.request_repaint();
            } else if e.id == quit_id {
                tray_quit(c.clone());
            }
        })));
        // Left-click on the icon: show or hide the window.
        let c = ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                tray_show_window(&c, WINDOW_HIDDEN.load(Ordering::Relaxed));
            }
        }));
        let size = 32;
        let icon = tray_icon::Icon::from_rgba(logo_rgba(size, LogoLayer::All), size, size).ok()?;
        let icon = match TrayIconBuilder::new().with_icon(icon).with_tooltip("RustyTube").with_menu(Box::new(menu)).with_menu_on_left_click(false).build() {
            Ok(i) => i,
            Err(e) => {
                eprintln!("tray icon: {e}");
                return None;
            }
        };
        Some(WinTray { icon })
    }
}

#[cfg(target_os = "linux")]
struct RtTray {
    ctx: egui::Context,
    tx: Sender<Msg>,
    remote: Arc<Mutex<Option<player::Remote>>>,
    playing: String, // title of what's playing
}

#[cfg(target_os = "linux")]
impl ksni::Tray for RtTray {
    fn id(&self) -> String {
        "rustytube".into()
    }
    fn title(&self) -> String {
        "RustyTube".into()
    }
    fn icon_name(&self) -> String {
        "rustytube".into()
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "RustyTube".into(),
            description: if self.playing.is_empty() { "Nothing playing".into() } else { format!("Playing: {}", self.playing) },
            ..Default::default()
        }
    }
    /// Clicking the icon shows or hides the window.
    fn activate(&mut self, _x: i32, _y: i32) {
        let ctx = self.ctx.clone();
        let show = WINDOW_HIDDEN.load(Ordering::Relaxed);
        thread::spawn(move || tray_show_window(&ctx, show));
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        let item = |label: &str, icon: &str, f: fn(&mut Self)| -> ksni::MenuItem<Self> {
            StandardItem { label: label.into(), icon_name: icon.into(), activate: Box::new(f), ..Default::default() }.into()
        };
        vec![
            item("Show RustyTube", "window", |t| {
                let ctx = t.ctx.clone();
                thread::spawn(move || tray_show_window(&ctx, true));
            }),
            ksni::MenuItem::Separator,
            item("Play / Pause", "media-playback-start", |t| {
                // Talks to the player directly, so it works even while the window is hidden.
                if let Some(r) = t.remote.lock().unwrap().as_ref() {
                    r.command(&["cycle", "pause"]);
                }
            }),
            item("Next in queue", "media-skip-forward", |t| {
                let _ = t.tx.send(Msg::TrayNext);
                t.ctx.request_repaint();
            }),
            ksni::MenuItem::Separator,
            item("Quit", "application-exit", |t| tray_quit(t.ctx.clone())),
        ]
    }
}

// ---------- App state ----------

/// Buttons in the theme picker's "Your themes" and "Community" parts.
enum ThemeAct {
    Create,
    Edit(String),
    Share(String),
    AskDelete(String),
    CancelDelete,
    Delete(String),
    OpenFolder,
    Refresh,
}

enum EditorAct {
    StartFrom(String),
    Save(bool), // true = and share on GitHub
    Cancel,
    Pick(&'static str), // "logo" or "background": open the file chooser
    Use(&'static str, PathBuf), // a picture dropped onto the window
}

#[derive(Clone, Copy, PartialEq)]
enum EditorTab {
    Colors,
    Background,
    Logo,
    Shape,
    Details,
}

/// Where RustyTube's own update is.
enum Upd {
    Idle,
    Checking,
    UpToDate,
    CheckFailed(String),
    Found(update::Release),
    Downloading(update::Release, Arc<AtomicU64>),
    Installing(update::Release),
    /// Installed; used once RustyTube starts again.
    Ready(update::Release),
    /// Downloaded; installs when RustyTube closes (Windows).
    OnExit(update::Release, PathBuf),
    Failed(update::Release, String, Option<PathBuf>),
}

/// The theme creator's state.
struct ThemeEditor {
    file: usertheme::ThemeFile, // its pictures are in usertheme::drafts_dir() until you save
    six: usertheme::Six,
    tab: EditorTab,
    path: Option<PathBuf>, // the file being edited (None = a new theme)
    before: String,        // the theme to go back to on Cancel
    share: Option<String>, // how to finish sharing on GitHub (after Share)
    message: Option<String>,
    picking: Option<&'static str>, // a picture is being chosen or prepared
    logo_picture: bool,            // "My own picture" is chosen for the logo
    size: f32,                     // the size slider (used once you let go of it)
}

impl ThemeEditor {
    fn new(theme: Option<usertheme::CustomTheme>, current: &str) -> Self {
        // Pictures you picked but never saved are thrown away.
        let _ = std::fs::remove_dir_all(usertheme::drafts_dir());
        let (file, path) = match theme {
            Some(t) => (usertheme::to_draft(&t), Some(t.path)),
            None => {
                // A new theme starts from the theme you have now.
                let mut f = match usertheme::get(current) {
                    Some(t) => {
                        let mut f = usertheme::to_draft(&t);
                        (f.name, f.author, f.description) = (String::new(), String::new(), String::new());
                        f
                    }
                    None => {
                        let mut f = usertheme::ThemeFile::blank();
                        f.style = if theme_palette(current).light { "light" } else { "dark" }.into();
                        if let Some(t) = THEMES.iter().find(|t| t.name == current && t.group == ThemeGroup::Animated) {
                            f.background.kind = "animation".into();
                            f.animation = t.name.into();
                        }
                        f.set_six(&Self::colors_of(current));
                        f
                    }
                };
                f.normalize();
                (f, None)
            }
        };
        let six = file.six().unwrap_or_else(|| Self::colors_of("Dark"));
        let (logo_picture, size) = (!file.logo.image.is_empty(), file.size);
        ThemeEditor { file, six, tab: EditorTab::Colors, path, before: current.to_string(), share: None, message: None, picking: None, logo_picture, size }
    }

    /// The six editable colours of any theme.
    fn colors_of(name: &str) -> usertheme::Six {
        if let Some(s) = usertheme::get(name).and_then(|t| t.file.six()) {
            return s;
        }
        let p = theme_palette(name);
        let solid = |c: Color32| Color32::from_rgb(c.r(), c.g(), c.b());
        let surface = if p.raised.a() == 255 { p.raised } else { solid(p.window) };
        [solid(p.bg), surface, p.text, p.sub, p.accent, p.link]
    }
}

/// How to finish sharing a theme, and open what's needed (GitHub, and the folder with the files).
fn start_sharing(t: &usertheme::CustomTheme) -> Result<String, String> {
    match usertheme::share(t)? {
        usertheme::Share::Page(url) => {
            os::open(url);
            Ok("Your browser opened GitHub with the theme filled in. Sign in (a free GitHub account), press \
                \"Commit changes…\", then \"Propose changes\" and \"Create pull request\". Once it's checked and \
                approved, it appears under Community for everyone."
                .into())
        }
        usertheme::Share::Upload { page, folder, files } => {
            os::open(&folder);
            os::open(page);
            Ok(format!(
                "Your theme has pictures, so it's shared as {files} files. A folder with them opened, and so did GitHub's \
                 upload page. Sign in (a free GitHub account), drag all {files} files from the folder onto the page, then \
                 press \"Propose changes\" and \"Create pull request\". Once it's checked and approved, it appears \
                 under Community for everyone."
            ))
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Page {
    Home,
    Shorts,
    Gaming,
    Live,
    Subs,
    Liked,
    Later,
    History,
    Search,
    Watch,
    Channel,
    Playlists,
    Playlist,
    Downloads,
    Offline,
    Stats,
    Movies,
}

const ALL_PAGES: [Page; 10] = [Page::Home, Page::Shorts, Page::Gaming, Page::Live, Page::Subs, Page::Liked, Page::Later, Page::History, Page::Search, Page::Playlists];

#[derive(Default)]
struct Feed {
    videos: Vec<Video>,
    lists: Vec<Playlist>, // for playlist pages
    loading: bool,
    loaded: bool,
    error: Option<String>,
    // For You keeps going: YouTube's key for the next page, and how loading more is going.
    more: Option<String>,
    more_loading: bool,
    more_pages: u32,
    more_fails: u32, // tries in a row that found nothing new
    more_local: u32, // batches made without YouTube's key (after its feed runs out)
}

impl Feed {
    fn set(&mut self, r: Result<Vec<Video>, String>) {
        self.loading = false;
        self.loaded = true;
        match r {
            Ok(v) => {
                self.videos = v;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }
}

enum Msg {
    Feed(Page, u64, Result<Vec<Video>, String>),
    /// New live chat messages for a video (or why it stopped).
    Chat(String, Result<Vec<ChatMsg>, String>),
    ChatReplay(String, Vec<ChatMsg>, Option<u64>, bool), // video, messages, where they start (after a seek), no more
    Translated(String, Result<String, String>),
    OpenLive(Video),
    GoPage(String), // "subs" or "live" (from another RustyTube that was started)
    TogetherIn(String, serde_json::Value), // room, a message from someone in it
    TogetherOnline(String, bool),
    BlockResolved(String, String, String), // link, id, @handle link
    Transcript(String, String, Result<Vec<(f64, String)>, String>), // video, language, lines
    ClipDone(String, Result<PathBuf, String>), // video, saved file
    Notifs(String, Result<(Vec<Notif>, Option<String>), String>, bool), // account, list and more token, adding to the list
    OpenLivePage,
    ChannelPosts(String, Result<(Vec<Post>, Option<String>), String>, bool), // channel, posts and more token, adding to the list
    ChatInfo(String, serde_json::Value),
    ChatSent(String, Result<(), String>),
    /// Search suggestions for what you typed.
    Suggest(String, Vec<String>),
    /// "Next in queue" from the tray icon.
    TrayNext,
    /// SponsorBlock parts of a video.
    Sponsor(String, Vec<Segment>),
    /// Chapters/subtitles/qualities of a video playing without its watch page.
    Media(String, Media),
    /// Channels found by a search: (generation, result).
    ChannelHits(u64, Result<Vec<ChannelHit>, String>),
    /// Refreshed name/photo for the account with this login file.
    Account(String, Result<Info, String>),
    /// The sign-in window finished.
    SignedIn(Result<Account, String>),
    /// Comments for a video (`true` = an extra page to add to the end).
    Comments(String, Result<CommentPage, String>, bool),
    GamingChips(Vec<String>),
    LiveFollowing(Vec<String>),
    LiveVideos(String, u32, Result<Vec<Video>, String>), // chip, how many asked for, streams
    MovieVideos(String, u32, Result<Vec<Video>, String>), // chip, how many asked for, movies
    GameVideos(String, u32, Result<Vec<Video>, String>), // game, how many asked for, videos
    /// More For You (page, generation, (videos, next page key), true = only the first page's key).
    FeedMore(Page, u64, Result<(Vec<Video>, Option<String>), String>, bool),
    /// Estimated dislikes for a video (Return YouTube Dislike).
    Dislikes(String, Option<u64>),
    /// Removing a video from your YouTube history finished.
    HistoryRemoved(String, Result<(), String>),
    /// What we found out about yt-dlp's version.
    YtDlp(Result<YtDlpInfo, String>),
    /// Replies for a comment: (video, comment id, replies).
    Replies(String, String, Result<CommentPage, String>),
    /// A comment was liked/unliked: (video, comment id, now liked?).
    CommentLiked(String, String, Result<bool, String>),
    /// A reply was posted: (video, replied-to id, top-level comment id, result, text).
    Replied(String, String, String, Result<(), String>, String),
    Details(String, Result<Details, String>),
    /// (video, (liked, subscribed to its channel)).
    LikeStatus(String, Result<(bool, Option<bool>), String>),
    /// A channel tab loaded: (channel link, tab, result).
    ChannelFeed(String, ChanTab, Result<(ChannelInfo, Vec<Video>, Vec<Playlist>), String>),
    /// Your playlists (page, generation, result).
    Lists(Page, u64, Result<Vec<Playlist>, String>),
    /// A playlist page loaded: (playlist id, result).
    PlaylistLoaded(String, Result<(PlaylistInfo, Vec<Video>), String>),
    /// The "Save to…" list for a video.
    SaveOptions(String, Result<Vec<SaveOption>, String>),
    /// A video was added to / removed from a playlist: (video, playlist, now saved?).
    SaveEdited(String, String, Result<bool, String>),
    /// News from a download.
    Dl(u64, DlUpdate),
    /// A new playlist was made: (video, result).
    PlaylistCreated(String, Result<String, String>),
    /// Channel subscription known/changed: (channel link, subscribed?, was it a change?).
    ChannelSub(String, Result<Option<bool>, String>, bool),
    /// Subscribed / unsubscribed: (video, now subscribed?).
    Subscribed(String, Result<bool, String>),
    Liked(String, Result<bool, String>),
    /// Community themes finished downloading: how many there are.
    CommunityThemes(Result<usize, String>),
    /// Is there a newer RustyTube? (the answer, checked by hand)
    UpdateChecked(Result<Option<update::Release>, String>, bool),
    /// The update finished downloading: (installed now, or downloaded to install on close)
    UpdateDone(Result<Option<update::After>, String>, Option<PathBuf>),
    /// A picture for the theme creator is ready: ("logo" or "background", its file name in the drafts folder).
    ThemePicture(&'static str, Option<Result<String, String>>),
    Commented(String, Result<(), String>, String),
}

/// A short message shown on the player.
struct Toast {
    text: String,
    at: f64,
    button: Option<&'static str>,
    back_to: f64, // where the button jumps to
}

/// The subtitle track for a language you like ("en" also matches "en-GB").
fn pick_sub<'a>(subs: &'a [SubTrack], lang: &str) -> Option<&'a SubTrack> {
    let base = |l: &str| l.split('-').next().unwrap_or("").to_string();
    subs.iter().find(|t| t.lang == lang).or_else(|| subs.iter().find(|t| base(&t.lang) == base(lang)))
}

/// Things the account menu asks for (done after drawing it).
enum AccountAction {
    Switch(usize),
    SignOut,
    Remove(usize),
    OpenAdd,
}

struct App {
    page: Page,
    query: String,
    search_title: String,
    audio_only: bool,
    feeds: HashMap<Page, Feed>,
    gens: HashMap<Page, u64>, // ignore results from an older request
    history: History,
    config: Config,
    signin_open: bool,
    signin_busy: bool,
    signin_msg: String,
    // Getting the login from a PC (Meta Quest) / sending it to a Quest (PC). See link.rs.
    link_rx: Option<Receiver<link::Event>>,
    link_stop: Option<Sender<()>>,
    link_code: String,
    send_open: bool,
    send_addr: String,
    send_rx: Option<Receiver<Result<link::Sending, String>>>,
    send_wait: Option<link::Sending>,
    send_done: Option<Receiver<Result<(), String>>>,
    send_msg: String,
    account_warning: String,
    confirm_remove: Option<usize>, // account waiting for "are you sure?"
    watch: Option<Watch>,
    channel: Option<ChannelView>,
    playlist: Option<PlaylistView>,
    save: Option<SaveDialog>,
    downloads: Vec<Download>,
    next_dl: u64,
    logo: LogoTex,
    logo_spin: f32,
    view_key: String, // which page is showing (to animate changes)
    view_changed: f64,
    // Live chat, suggestions, queue, stats, settings, tray
    chat: Option<Chat>,
    chat_popped: bool, // the chat is in its own window
    live_track: Option<LiveTrack>,
    live_behind: Option<f64>,
    notifs: Vec<Notif>,
    notif_more: Option<String>,
    notif_loading: bool,
    notif_err: Option<String>,
    notif_for: String,    // the account the list belongs to
    notif_checked: f64,   // when it was last loaded
    notif_open: bool,
    notif_seen_before: u64, // newest seen before the bell was opened (newer ones get a dot)
    transcript: Option<Transcript>,
    clip: Option<Clip>,
    topbar_right_w: f32, // width of the top bar's right-hand buttons
    topbar_tiny: bool,   // the window is very narrow: leave out words in the top bar
    discord: Sender<(String, Option<Presence>)>,
    discord_sent: Option<(String, Option<Presence>)>,
    discord_at: f64,
    together: Option<Together>,
    together_open: bool,
    together_code: String, // the "join" box
    pinged_at: f64,    // last mention sound
    suggest: Vec<String>,
    suggest_for: String,
    suggest_at: f64,
    suggest_sel: Option<usize>,
    suggest_rect: Rect,
    queue_open: bool,
    snack: Option<(String, f64)>,
    stats: Stats,
    stats_tick: f64,
    settings_open: bool,
    tray: Option<TrayHandle>,
    remote: Arc<Mutex<Option<player::Remote>>>,
    tray_title: String,
    streams: Streams,
    preview: Option<(TextureId, Rect)>,
    autoplay: Option<(Video, f64)>, // next video and when it starts
    history_query: String,
    // Gaming page
    gaming_chips: Vec<String>,                // chip names on your YouTube home page
    gaming_game: Option<String>,              // the game picked ("All" = None)
    game_feeds: HashMap<String, GameFeed>,
    adding_game: Option<String>,              // the "+ Add game" box, while open
    // Live page
    live_following: Vec<String>,              // live videos from channels you subscribe to
    live_cat: Option<String>,                 // the chip picked ("For you" = None)
    live_feeds: HashMap<String, GameFeed>,
    movie_cat: String, // the Movies chip picked
    movie_feeds: HashMap<String, GameFeed>,
    ytdlp: Option<Result<YtDlpInfo, String>>,
    upd: Upd,
    /// When the preview player / the main player last went unused (0 = in use or not there).
    hp_idle_at: f64,
    player_idle_at: f64,
    /// For You is showing the list saved last time; `home_touched`: you've scrolled or pointed at it since.
    home_cached: bool,
    home_touched: bool,
    /// A video that stopped before its end: (video id, reloads so far, when the last one was).
    revive: Option<(String, u32, f64)>,
    /// Reloading a video that stopped early: don't count it again or treat it as having ended.
    reviving_until: f64,
    upd_kind: update::Kind,
    upd_banner: bool,
    upd_notes: bool,
    ytdlp_checking: bool,
    next_ready_for: Option<String>,
    hover: (String, f64),
    // Player extras
    media_cache: HashMap<String, Media>,
    segments: HashMap<String, Vec<Segment>>,
    skipped: Vec<usize>, // SponsorBlock parts already skipped in...
    skip_for: String,    // ...this video
    toast: Option<Toast>,
    positions: HashMap<String, Spot>,
    pos_tick: f64,
    pos_saved: f64,
    loaded_seen: u64,
    subs_for: String, // video we've turned subtitles on for
    next_start: Option<f64>,
    pip: Option<(Vec2, bool)>, // picture-in-picture: (old window size, was maximized)
    pip_resize: Option<(Vec2, f64)>, // resize the window to this, at this time
    pip_test_back: f64,
    search_filter: SearchFilter,
    channel_hits: Vec<ChannelHit>,
    offline_music: bool,
    // Themes
    themes_open: bool,
    theme_editor: Option<ThemeEditor>,
    look: usertheme::Look,      // what's on screen now (besides colours)
    look_want: usertheme::Look, // what the theme (or the creator) wants
    bg_picture: Option<(PathBuf, egui::TextureHandle)>,
    shortcut_on_desktop: bool, // checked when Settings opens
    shortcut_error: Option<String>,
    community: Option<Result<usize, String>>, // Community themes: how many, or why they didn't load
    community_loading: bool,
    theme_confirm_delete: Option<String>,
    pal_from: Palette, // blending from this...
    pal_to: Palette,   // ...to this
    pal_switch: f64,   // since this time
    anim: Anim,
    anim_from: Anim,
    prev_page: Page,
    comment_text: String,
    comment_busy: bool,
    // Built-in player
    player: Option<Player>,
    player_error: Option<String>,
    // Hover previews: a second, small player for the video you're pointing at.
    hp: Option<Player>,
    hp_id: String,   // the video it's playing ("" = none)
    hp_want: String, // the video you're pointing at
    hp_since: f64,   // since when
    hp_muted: bool,
    hp_loaded: u64,    // the player's load count when the preview started
    hp_retried: bool,  // looked the link up again after it failed
    hp_ends: u64,      // the player's stop count when the preview started
    bg_at: f64,        // when the videos on screen were last queued for looking up
    scrolled_at: f64,  // when you last scrolled
    display: NativeDisplay,
    pending_play: Option<Video>,
    now_playing: Option<Video>,
    playing_audio_only: bool,
    queue: Vec<Video>, // shorts or a playlist, in order, for next/previous
    queue_pos: usize,
    queue_name: Option<String>, // Some(playlist name) = playing a playlist (plays on by itself)
    auto_done: Option<String>,  // the video we already moved on from
    fullscreen: bool,
    egui_ctx: egui::Context,
    thumbs: Thumbs,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    status: String,
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        let (tx, rx) = channel();
        let (config, dropped_old) = Config::load();
        *BLOCKED.lock().unwrap() = config.blocked.clone();
        LIVE_ALERTS_OFF.store(config.live_alerts_off, Ordering::Relaxed);
        usertheme::load(); // your themes and downloaded Community themes
        let theme = if config.theme.is_empty() { "Dark".to_string() } else { config.theme.clone() };
        let pal = theme_palette(&theme);
        PAL.with(|p| p.set(pal));
        CLASSIC.with(|c| c.set(theme == "Classic YouTube"));
        setup_style(&cc.egui_ctx, &pal);
        *COOKIES.lock().unwrap() = config.current().map(|a| a.cookie_file.clone());
        let mut app = App {
            page: Page::Home,
            query: String::new(),
            search_title: String::new(),
            audio_only: false,
            feeds: ALL_PAGES.iter().map(|p| (*p, Feed::default())).collect(),
            gens: HashMap::new(),
            history: History::load(),
            config,
            signin_open: false,
            signin_busy: false,
            signin_msg: String::new(),
            link_rx: None,
            link_stop: None,
            link_code: String::new(),
            send_open: false,
            send_addr: String::new(),
            send_rx: None,
            send_wait: None,
            send_done: None,
            send_msg: String::new(),
            account_warning: String::new(),
            confirm_remove: None,
            watch: None,
            channel: None,
            playlist: None,
            save: None,
            downloads: load_downloads(),
            next_dl: 1,
            logo: LogoTex::new(&cc.egui_ctx),
            logo_spin: 0.0,
            view_key: String::new(),
            view_changed: 0.0,
            chat: None,
            chat_popped: std::env::var_os("RUSTYTUBE_CHAT_POPOUT").is_some(), // hidden test option
            live_track: None,
            live_behind: None,
            notifs: Vec::new(),
            notif_more: None,
            notif_loading: false,
            notif_err: None,
            notif_for: String::new(),
            notif_checked: f64::NEG_INFINITY,
            notif_open: std::env::var_os("RUSTYTUBE_BELL").is_some(), // hidden test option
            notif_seen_before: u64::MAX,
            transcript: None,
            clip: None,
            topbar_right_w: 0.0,
            topbar_tiny: false,
            discord: start_discord(),
            discord_sent: None,
            discord_at: f64::NEG_INFINITY,
            together: None,
            together_open: false,
            together_code: String::new(),
            pinged_at: 0.0,
            suggest: Vec::new(),
            suggest_for: String::new(),
            suggest_at: 0.0,
            suggest_sel: None,
            suggest_rect: Rect::NOTHING,
            queue_open: false,
            snack: None,
            stats: load_stats(),
            stats_tick: 0.0,
            settings_open: false,
            tray: None,
            remote: Arc::new(Mutex::new(None)),
            tray_title: String::new(),
            streams: Streams::new(),
            preview: None,
            autoplay: None,
            history_query: String::new(),
            gaming_chips: Vec::new(),
            gaming_game: std::env::var("RUSTYTUBE_GAME").ok(), // hidden test option
            game_feeds: HashMap::new(),
            adding_game: None,
            live_following: Vec::new(),
            live_cat: std::env::var("RUSTYTUBE_LIVE").ok(), // hidden test option
            live_feeds: HashMap::new(),
            movie_cat: std::env::var("RUSTYTUBE_MOVIES").unwrap_or_else(|_| "Popular".into()), // hidden test option
            movie_feeds: HashMap::new(),
            ytdlp: None,
            ytdlp_checking: false,
            upd: Upd::Idle,
            hp_idle_at: 0.0,
            player_idle_at: 0.0,
            home_cached: false,
            home_touched: false,
            revive: None,
            reviving_until: 0.0,
            upd_kind: update::Kind::detect(),
            upd_banner: false,
            upd_notes: false,
            next_ready_for: None,
            hover: (String::new(), 0.0),
            media_cache: HashMap::new(),
            segments: HashMap::new(),
            skipped: Vec::new(),
            skip_for: String::new(),
            toast: None,
            positions: load_positions(),
            pos_tick: 0.0,
            pos_saved: 0.0,
            loaded_seen: 0,
            subs_for: String::new(),
            next_start: None,
            pip: None,
            pip_resize: None,
            pip_test_back: 0.0,
            search_filter: SearchFilter::default(),
            channel_hits: Vec::new(),
            offline_music: false,
            themes_open: false,
            theme_editor: None,
            look: usertheme::Look::default(),
            look_want: usertheme::look_of(&theme),
            bg_picture: None,
            shortcut_on_desktop: false,
            shortcut_error: None,
            community: None,
            community_loading: false,
            theme_confirm_delete: None,
            pal_from: pal,
            pal_to: pal,
            pal_switch: -10.0,
            anim: theme_anim(&theme),
            anim_from: theme_anim(&theme),
            prev_page: Page::Home,
            comment_text: String::new(),
            comment_busy: false,
            player: None,
            player_error: None,
            hp: None,
            hp_id: String::new(),
            hp_want: String::new(),
            hp_since: 0.0,
            hp_muted: true, // previews start muted
            hp_loaded: 0,
            hp_retried: false,
            hp_ends: 0,
            bg_at: 0.0,
            scrolled_at: 0.0,
            display: native_display(cc),
            pending_play: None,
            now_playing: None,
            playing_audio_only: false,
            queue: Vec::new(),
            queue_pos: 0,
            queue_name: None,
            auto_done: None,
            fullscreen: false,
            egui_ctx: cc.egui_ctx.clone(),
            thumbs: {
                let _ = TRANSLATE.set((Mutex::new(tx.clone()), cc.egui_ctx.clone()));
                if single_instance() {
                    listen_for_copies(cc.egui_ctx.clone(), tx.clone()); // test copies stay separate
                }
                start_live_alerts(tx.clone(), cc.egui_ctx.clone());
                EMOJI_IMGS.with(|t| *t.borrow_mut() = Some(Thumbs::with_max(&cc.egui_ctx, 900)));
                load_emoji_book(cc.egui_ctx.clone());
                Thumbs::new(&cc.egui_ctx)
            },
            tx,
            rx,
            status: String::new(),
        };
        // Show last time's For You straight away; the fresh one replaces it when it arrives.
        if let Some(videos) = load_for_you_cache(&app.config) {
            let done: HashMap<String, f32> = WATCHED.with(|w| w.borrow().clone());
            let feed = app.feeds.get_mut(&Page::Home).unwrap();
            feed.videos = videos.into_iter().filter(|v| !app.config.is_hidden(v) && done.get(&v.id).is_none_or(|f| *f < 0.9)).collect();
            feed.loaded = !feed.videos.is_empty();
            app.home_cached = feed.loaded;
        }
        app.load(Page::Home, &cc.egui_ctx);
        for (id, spot) in &app.positions {
            set_watched(id, spot);
        }
        // The tray icon (if the desktop has a tray). Without one, closing the window just quits.
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(RawWindowHandle::Win32(h)) = cc.window_handle().map(|h| h.as_raw()) {
                WIN_HWND.store(h.hwnd.get(), Ordering::Relaxed);
            }
            app.tray = WinTray::new(cc.egui_ctx.clone(), app.tx.clone(), app.remote.clone());
            if std::env::var_os("RUSTYTUBE_PROFILE").is_some() {
                eprintln!("PROFILE tray: {}, window handle: {}", if app.tray.is_some() { "made" } else { "FAILED" }, WIN_HWND.load(Ordering::Relaxed) != 0);
            }
        }
        #[cfg(target_os = "linux")]
        {
            use ksni::blocking::TrayMethods;
            let t = RtTray { ctx: cc.egui_ctx.clone(), tx: app.tx.clone(), remote: app.remote.clone(), playing: String::new() };
            app.tray = t.spawn().ok();
        }
        // Hidden test options: RUSTYTUBE_THEME=NAME uses that theme, RUSTYTUBE_THEMES=1 opens the picker.
        if let Ok(t) = std::env::var("RUSTYTUBE_THEME") {
            let p = theme_palette(&t);
            PAL.with(|c| c.set(p));
            CLASSIC.with(|c| c.set(t == "Classic YouTube"));
            setup_style(&cc.egui_ctx, &p);
            (app.pal_from, app.pal_to, app.anim, app.anim_from) = (p, p, theme_anim(&t), theme_anim(&t));
            app.look_want = usertheme::look_of(&t);
            app.config.theme = t;
        }
        app.themes_open = std::env::var_os("RUSTYTUBE_THEMES").is_some();
        // Hidden test options: RUSTYTUBE_SIGNIN=1 opens the sign-in window, RUSTYTUBE_SEND_LOGIN=1 "Send my login to my Quest".
        app.signin_open = std::env::var_os("RUSTYTUBE_SIGNIN").is_some();
        app.send_open = std::env::var_os("RUSTYTUBE_SEND_LOGIN").is_some();
        // (RUSTYTUBE_SEND_LOGIN=ADDRESS also connects there, and confirms the number 3 seconds later.)
        if let Some(a) = std::env::var("RUSTYTUBE_SEND_LOGIN").ok().filter(|a| a.contains('.')) {
            app.send_addr = a;
        }
        // Hidden test option: RUSTYTUBE_THEME_EDITOR=1 opens the theme creator.
        if std::env::var_os("RUSTYTUBE_THEME_EDITOR").is_some() {
            let current = if app.config.theme.is_empty() { "Dark".to_string() } else { app.config.theme.clone() };
            let mut ed = ThemeEditor::new(usertheme::get(&current).filter(|t| !t.community()), &current);
            // RUSTYTUBE_THEME_EDITOR=logo / background / shape / name opens that tab.
            ed.tab = match std::env::var("RUSTYTUBE_THEME_EDITOR").as_deref() {
                Ok("logo") => EditorTab::Logo,
                Ok("background") => EditorTab::Background,
                Ok("shape") => EditorTab::Shape,
                Ok("name") => EditorTab::Details,
                _ => EditorTab::Colors,
            };
            app.theme_editor = Some(ed);
        }
        // Hidden test option: RUSTYTUBE_PLAYLIST=ID opens that playlist's page on start.
        if let Ok(id) = std::env::var("RUSTYTUBE_PLAYLIST") {
            app.open_playlist(&id, "", &cc.egui_ctx);
        }
        // Hidden test option: RUSTYTUBE_SEARCH=words searches (RUSTYTUBE_SEARCH_KIND=2 for channels).
        if let Ok(q) = std::env::var("RUSTYTUBE_SEARCH") {
            app.query = q;
            app.start_search(&cc.egui_ctx);
            if let Some(k) = std::env::var("RUSTYTUBE_SEARCH_KIND").ok().and_then(|k| k.parse().ok()) {
                app.search_filter.kind = k;
                app.search_filter.sort = 2;
                app.load(Page::Search, &cc.egui_ctx);
            }
        }
        // Hidden test options: RUSTYTUBE_PAGE=playlists / downloads opens that page on start.
        match std::env::var("RUSTYTUBE_PAGE").as_deref() {
            Ok("playlists") => app.page = Page::Playlists,
            Ok("downloads") => app.page = Page::Downloads,
            Ok("offline") => app.page = Page::Offline,
            Ok("stats") => app.page = Page::Stats,
            Ok("subs") => app.page = Page::Subs,
            Ok("gaming") => app.page = Page::Gaming,
            Ok("live") => app.page = Page::Live,
            Ok("movies") => app.page = Page::Movies,
            Ok("shorts") => app.page = Page::Shorts,
            Ok("history") => app.page = Page::History,
            _ => {}
        }
        // Hidden test option: RUSTYTUBE_DOWNLOAD=VIDEO_ID downloads that video as 360p MP4 and MP3.
        if let Ok(id) = std::env::var("RUSTYTUBE_DOWNLOAD") {
            let v = Video { id, title: "Test download".into(), channel: String::new(), channel_url: String::new(), duration: None, views: None, short: false, file: String::new(), live: false };
            app.start_download(v.clone(), DlKind::Video(360), &cc.egui_ctx);
            app.start_download(v, DlKind::Audio, &cc.egui_ctx);
        }
        // Hidden test option: RUSTYTUBE_CHANNEL=URL opens that channel's page on start.
        // Hidden test option: RUSTYTUBE_BLOCK=channel link blocks it (not saved while testing).
        if let Ok(url) = std::env::var("RUSTYTUBE_BLOCK") {
            app.block_channel(&url, "Blocked for a test", &cc.egui_ctx);
        }
        // Hidden test option: RUSTYTUBE_TOGETHER=code joins that Watch together room (RUSTYTUBE_TOGETHER_NAME = nickname).
        if let Ok(code) = std::env::var("RUSTYTUBE_TOGETHER") {
            let name = std::env::var("RUSTYTUBE_TOGETHER_NAME").unwrap_or_default();
            app.together = Some(Together::join(&code, &name, "", app.tx.clone(), cc.egui_ctx.clone()));
            app.together_open = true;
        }
        if let Ok(url) = std::env::var("RUSTYTUBE_CHANNEL") {
            app.open_channel(&url, "", &cc.egui_ctx);
            // Hidden test option: RUSTYTUBE_CHANNEL_TAB=posts opens the Posts tab.
            if std::env::var("RUSTYTUBE_CHANNEL_TAB").is_ok_and(|t| t == "posts") {
                app.load_channel_tab(ChanTab::Posts, &cc.egui_ctx);
            }
        }
        // Hidden test option: RUSTYTUBE_OPEN=VIDEO_ID opens that video's watch page on start.
        if let Ok(id) = std::env::var("RUSTYTUBE_OPEN") {
            // Hidden test option: RUSTYTUBE_START=seconds starts the video there.
            app.next_start = std::env::var("RUSTYTUBE_START").ok().and_then(|t| t.parse().ok());
            let v = Video { id, title: String::new(), channel: String::new(), channel_url: String::new(), duration: None, views: None, short: false, file: String::new(), live: false };
            if std::env::var_os("RUSTYTUBE_AUTOPLAY").is_some() {
                app.play(&[v.clone()], 0);
            }
            app.open_watch(v, &cc.egui_ctx);
        }
        // Hidden test options: RUSTYTUBE_HISTORY_SEARCH=words, RUSTYTUBE_SETTINGS=1 (open the Settings window).
        if let Ok(q) = std::env::var("RUSTYTUBE_HISTORY_SEARCH") {
            app.history_query = q;
        }
        if std::env::var_os("RUSTYTUBE_SETTINGS").is_some() {
            app.settings_open = true;
            app.shortcut_on_desktop = os::desktop_shortcut_path().exists();
            app.check_ytdlp(&cc.egui_ctx);
        }
        // Once a day: is yt-dlp (what talks to YouTube) up to date?
        if app.config.ytdlp_checked != today().to_string() && std::env::var_os("RUSTYTUBE_MUTE").is_none() {
            app.check_ytdlp(&cc.egui_ctx);
        }
        // Once a day: is there a newer RustyTube? (Test copies only check a test server.)
        let test_server = std::env::var_os("RUSTYTUBE_UPDATE_API").is_some();
        if app.config.update_mode != "off"
            && (app.config.update_checked != today().to_string() || test_server)
            && (std::env::var_os("RUSTYTUBE_MUTE").is_none() || test_server)
        {
            app.check_update(&cc.egui_ctx, false);
        }
        if dropped_old {
            app.account_warning = "RustyTube now keeps its own Google login, so it can't clash with your browser. \
                                   Please sign in again (top right)."
                .into();
            app.config.save();
        }
        // Refresh the active account's name/photo (and notice if it got signed out).
        if let Some(a) = app.config.current().cloned() {
            app.refresh_account(a.cookie_file, &cc.egui_ctx);
        }
        app
    }

    fn signed_in(&self) -> bool {
        self.config.current().is_some()
    }

    /// Start loading a page in the background.
    fn load(&mut self, page: Page, ctx: &egui::Context) {
        if matches!(page, Page::Watch | Page::Channel | Page::Playlist | Page::Downloads | Page::Offline | Page::Stats | Page::Movies) {
            return;
        }
        let gen = {
            let g = self.gens.entry(page).or_insert(0);
            *g += 1;
            *g
        };
        // Channels from the For You feed (used to find shorts), in random order.
        let mut chans: Vec<(String, String)> = self.feeds[&Page::Home]
            .videos
            .iter()
            .filter(|v| !v.channel_url.is_empty())
            .map(|v| (v.channel.clone(), v.channel_url.clone()))
            .collect();
        shuffle(&mut chans);
        let feed = self.feeds.get_mut(&page).unwrap();
        feed.loading = true;
        feed.error = None;
        if page == Page::Search {
            feed.videos.clear();
            feed.lists.clear();
        }
        let filter = self.search_filter;
        let (tx, ctx, h, q, signed) =
            (self.tx.clone(), ctx.clone(), self.history.clone(), self.search_title.clone(), self.signed_in());
        let done: HashMap<String, f32> = WATCHED.with(|w| w.borrow().clone());
        thread::spawn(move || {
            if page == Page::Search && filter.kind >= 2 {
                let url = search_url(&q, &filter);
                if filter.kind == 2 {
                    let _ = tx.send(Msg::ChannelHits(gen, fetch_channel_hits(&url)));
                } else {
                    let _ = tx.send(Msg::Lists(page, gen, fetch_playlists(&url, None)));
                }
                ctx.request_repaint();
                return;
            }
            if page == Page::Playlists {
                let cookies = COOKIES.lock().unwrap().clone();
                let r = fetch_playlists("https://www.youtube.com/feed/playlists", cookies.as_deref());
                let _ = tx.send(Msg::Lists(page, gen, r));
                ctx.request_repaint();
                return;
            }
            let mut token = None;
            let t0 = std::time::Instant::now();
            let r = match page {
                Page::Home => build_for_you(&h, signed, &done).map(|(v, t)| {
                    token = t;
                    v
                }),
                Page::Shorts => build_shorts(&h, chans, &done),
                Page::Live => {
                    let ck = COOKIES.lock().unwrap().clone();
                    live_first(ck.as_deref()).map(|(v, following)| {
                        let _ = tx.send(Msg::LiveFollowing(following));
                        v
                    })
                }
                Page::Gaming => {
                    let ck = COOKIES.lock().unwrap().clone();
                    gaming_first(ck.as_deref(), &h).map(|(v, t, chips)| {
                        token = t;
                        let _ = tx.send(Msg::GamingChips(chips));
                        v.into_iter().filter(|v| done.get(&v.id).is_none_or(|f| *f < 0.9)).collect()
                    })
                }
                Page::Search if filter == SearchFilter::default() => fetch(&src(format!("ytsearch30:{q}"), 30)),
                Page::Search => fetch(&src(search_url(&q, &filter), 30)),
                Page::Subs => fetch(&src(":ytsubs".into(), 48)),
                Page::Liked => fetch(&src(":ytfav".into(), 60)),
                Page::Later => fetch(&src(":ytwatchlater".into(), 60)),
                Page::History => fetch(&src(":ythis".into(), 60)),
                Page::Watch | Page::Channel | Page::Playlist | Page::Playlists | Page::Downloads | Page::Offline | Page::Stats | Page::Movies => return,
            };
            plog(&format!("page {page:?} loaded in {:.1} s ({})", t0.elapsed().as_secs_f64(), r.as_ref().map_or_else(|e| format!("failed: {e}"), |v| format!("{} videos", v.len()))));
            let _ = tx.send(Msg::FeedMore(page, gen, Ok((Vec::new(), token)), true));
            let _ = tx.send(Msg::Feed(page, gen, r));
            ctx.request_repaint();
        });
    }

    /// You're near the end of For You or Gaming: load the next batch.
    fn load_more(&mut self, page: Page, ctx: &egui::Context) {
        let games: Vec<(String, String)> = self.gaming_games().into_iter().map(|g| (g.name, g.query)).collect();
        let gen = *self.gens.get(&page).unwrap_or(&0);
        let feed = self.feeds.get_mut(&page).unwrap();
        if feed.loading || feed.more_loading || !feed.loaded || feed.more_fails >= 3 {
            return;
        }
        feed.more_loading = true;
        let token = feed.more.clone();
        feed.more_pages += 1;
        let mut chans: Vec<(String, String)> = feed.videos.iter().filter(|v| !v.channel_url.is_empty()).map(|v| (v.channel.clone(), v.channel_url.clone())).collect();
        chans.sort();
        chans.dedup();
        shuffle(&mut chans);
        let n = feed.more_local;
        if token.is_none() {
            feed.more_local += 1;
        }
        let cookies = COOKIES.lock().unwrap().clone();
        let (tx, c, h) = (self.tx.clone(), ctx.clone(), self.history.clone());
        let done: HashMap<String, f32> = WATCHED.with(|w| w.borrow().clone());
        thread::spawn(move || {
            let r = match (token, cookies) {
                (Some(t), Some(ck)) => home_page(Some(&ck), Some(&t)),
                _ if page == Page::Gaming => local_gaming(n + 1, &games).map(|v| (v, None)),
                _ if page == Page::Live => local_live(n + 1, &games).map(|v| (v, None)),
                _ => local_more(&h, n, &done, chans).map(|v| (v, None)),
            };
            let _ = tx.send(Msg::FeedMore(page, gen, r, false));
            c.request_repaint();
        });
    }

    /// The game chips: games you added, then the games that come up most in your gaming feed, your history and
    /// your YouTube home page's chips.
    fn gaming_games(&self) -> Vec<GameChip> {
        let mut out: Vec<GameChip> = self
            .config
            .games
            .iter()
            .map(|g| GameChip { name: g.clone(), query: g.clone(), words: vec![g.to_lowercase()] })
            .collect();
        let mut counts = HashMap::new();
        // Only the first batch counts, so the chips don't jump around as more videos load.
        count_games(self.feeds[&Page::Gaming].videos.iter().take(90).map(|v| v.title.as_str()), 2, &mut counts);
        count_games(self.history.watched.iter().map(|v| v.title.as_str()), 1, &mut counts);
        count_games(self.gaming_chips.iter().map(String::as_str), 3, &mut counts);
        let mut top: Vec<(usize, usize)> = counts.into_iter().collect();
        top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        for (i, _) in top.into_iter().take(16) {
            let (name, query, words) = GAMES[i];
            if !out.iter().any(|g| g.name.eq_ignore_ascii_case(name)) {
                out.push(GameChip { name: name.into(), query: query.into(), words: words.iter().map(|w| w.to_string()).collect() });
            }
        }
        out
    }

    /// Ask YouTube for `n` videos about a game.
    fn load_game(&mut self, g: &GameChip, n: u32, ctx: &egui::Context) {
        let f = self.game_feeds.entry(g.name.clone()).or_default();
        f.loading = true;
        f.n = n;
        f.error = None;
        let (tx, c, name, query) = (self.tx.clone(), ctx.clone(), g.name.clone(), g.query.clone());
        thread::spawn(move || {
            let r = fetch(&src(format!("ytsearch{n}:{query}"), n));
            let _ = tx.send(Msg::GameVideos(name, n, r));
            c.request_repaint();
        });
    }

    /// The Gaming page's chip row. With a game picked, returns its videos: the ones in your gaming feed first,
    /// then more from YouTube.
    fn gaming_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> Option<Vec<Video>> {
        ui.label(RichText::new("   Gaming videos picked for you. Pick a game to see more of it.").size(13.0).color(tc().sub));
        ui.add_space(10.0);
        let mut games = self.gaming_games();
        // The game you picked always has its chip, even if it's no longer among the top ones.
        if let Some(g) = self.gaming_game.as_ref().filter(|g| !games.iter().any(|x| &x.name == *g)) {
            let chip = GAMES.iter().find(|x| x.0 == g).map(|(n, q, w)| GameChip { name: n.to_string(), query: q.to_string(), words: w.iter().map(|w| w.to_string()).collect() });
            games.insert(0, chip.unwrap_or_else(|| GameChip { name: g.clone(), query: g.clone(), words: vec![g.to_lowercase()] }));
        }
        let mut pick: Option<Option<String>> = None;
        let mut remove = None;
        let mut add = None;
        let row = egui::ScrollArea::horizontal().id_salt("game_chips").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
            wheel_sideways(ui);
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.spacing_mut().item_spacing.x = 10.0;
                if chip(ui, "All", self.gaming_game.is_none()).clicked() {
                    pick = Some(None);
                }
                for g in &games {
                    let r = chip(ui, &g.name, self.gaming_game.as_deref() == Some(g.name.as_str()));
                    if r.clicked() {
                        pick = Some(Some(g.name.clone()));
                    }
                    if self.config.games.contains(&g.name) {
                        r.context_menu(|ui| {
                            if ui.button("✖  Remove this game").clicked() {
                                remove = Some(g.name.clone());
                                ui.close_menu();
                            }
                        });
                    }
                }
                match self.adding_game.as_mut() {
                    Some(text) => {
                        let r = ui.add(egui::TextEdit::singleline(text).hint_text("Game name, then Enter").desired_width(190.0).margin(Margin::symmetric(10, 7)));
                        r.request_focus();
                        if r.lost_focus() {
                            add = Some(ui.input(|i| i.key_pressed(egui::Key::Enter)).then(|| text.trim().to_string()).filter(|t| !t.is_empty()));
                        }
                    }
                    None => {
                        if chip(ui, "+  Add game", false).on_hover_text("Add a game that isn't here").clicked() {
                            self.adding_game = Some(String::new());
                        }
                    }
                }
                ui.add_space(6.0);
            });
        });
        fade_row(ui, &row);
        ui.add_space(14.0);
        if let Some(a) = add {
            self.adding_game = None;
            if let Some(name) = a {
                if !self.config.games.iter().any(|g| g.eq_ignore_ascii_case(&name)) {
                    self.config.games.insert(0, name.clone());
                    self.config.save();
                }
                pick = Some(Some(name));
            }
        }
        if let Some(name) = remove {
            self.config.games.retain(|g| *g != name);
            self.config.save();
            if self.gaming_game.as_deref() == Some(name.as_str()) {
                pick = Some(None);
            }
        }
        if let Some(p) = pick {
            self.gaming_game = p;
        }
        let name = self.gaming_game.clone()?;
        let g = games.into_iter().find(|g| g.name == name).unwrap_or_else(|| GameChip { name: name.clone(), query: name.clone(), words: vec![name.to_lowercase()] });
        if !self.game_feeds.get(&name).is_some_and(|f| f.loading || f.n > 0) {
            self.load_game(&g, 40, ctx);
        }
        let mut seen = HashSet::new();
        let mut list: Vec<Video> = self.feeds[&Page::Gaming].videos.iter().filter(|v| g.matches(v)).cloned().collect();
        list.extend(self.game_feeds[&name].videos.iter().cloned());
        list.retain(|v| seen.insert(v.id.clone()));
        if list.is_empty() {
            let f = &self.game_feeds[&name];
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                if f.loading {
                    ui.spinner();
                    ui.label(RichText::new(format!("Finding {name} videos…")).color(tc().sub));
                } else if let Some(e) = &f.error {
                    ui.label(RichText::new(format!("⚠ {e}")).color(tc().error));
                } else {
                    ui.label(RichText::new(format!("No {name} videos found.")).color(tc().sub));
                }
            });
        }
        Some(list)
    }

    /// Ask YouTube for `n` live streams of one kind (a chip on the Live page).
    fn load_live(&mut self, name: &str, query: &str, n: u32, ctx: &egui::Context) {
        let f = self.live_feeds.entry(name.to_string()).or_default();
        f.loading = true;
        f.n = n;
        f.error = None;
        let (tx, c, name, query) = (self.tx.clone(), ctx.clone(), name.to_string(), query.to_string());
        thread::spawn(move || {
            let r = live_search(&query, n);
            let _ = tx.send(Msg::LiveVideos(name, n, r));
            c.request_repaint();
        });
    }

    /// The Live page's chips: For you, Following, kinds of stream, and games you watch.
    fn live_chips(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = LIVE_KINDS.iter().map(|(n, q)| (n.to_string(), q.to_string())).collect();
        for g in self.gaming_games().into_iter().take(5) {
            if !out.iter().any(|(n, _)| n.eq_ignore_ascii_case(&g.name)) {
                out.push((g.name, g.query));
            }
        }
        if let Some(c) = self.live_cat.as_ref().filter(|c| *c != "Following" && !out.iter().any(|(n, _)| n == *c)) {
            out.push((c.clone(), c.to_lowercase()));
        }
        out
    }

    /// The Live page's chip row. With a chip picked, returns its streams.
    fn live_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> Option<Vec<Video>> {
        let signed = self.signed_in();
        let sub = if signed { "   Live right now: channels you follow first, then picks for you." } else { "   Popular streams that are live right now." };
        ui.label(RichText::new(sub).size(13.0).color(tc().sub));
        ui.add_space(10.0);
        let chips = self.live_chips();
        let mut pick: Option<Option<String>> = None;
        let row = egui::ScrollArea::horizontal().id_salt("live_chips").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
            wheel_sideways(ui);
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.spacing_mut().item_spacing.x = 10.0;
                if chip(ui, "For you", self.live_cat.is_none()).clicked() {
                    pick = Some(None);
                }
                if signed {
                    let n = self.live_following.len();
                    let label = if n > 0 { format!("Following  ·  {n}") } else { "Following".to_string() };
                    if chip(ui, &label, self.live_cat.as_deref() == Some("Following")).on_hover_text("Channels you subscribe to that are live now").clicked() {
                        pick = Some(Some("Following".into()));
                    }
                }
                for (name, _) in &chips {
                    if chip(ui, name, self.live_cat.as_deref() == Some(name.as_str())).clicked() {
                        pick = Some(Some(name.clone()));
                    }
                }
                ui.add_space(6.0);
            });
        });
        fade_row(ui, &row);
        ui.add_space(14.0);
        if let Some(p) = pick {
            self.live_cat = p;
        }
        let cat = self.live_cat.clone()?;
        if cat == "Following" {
            let list: Vec<Video> = self.feeds[&Page::Live].videos.iter().filter(|v| self.live_following.contains(&v.id)).cloned().collect();
            if list.is_empty() && !self.feeds[&Page::Live].loading {
                ui.add_space(60.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("None of the channels you follow are live right now.").color(tc().sub));
                    ui.label(RichText::new("Press Refresh to check again.").size(12.5).color(tc().sub));
                });
            }
            return Some(list);
        }
        let query = chips.iter().find(|(n, _)| *n == cat).map_or(cat.to_lowercase(), |(_, q)| q.clone());
        if !self.live_feeds.get(&cat).is_some_and(|f| f.loading || f.n > 0) {
            self.load_live(&cat, &query, 30, ctx);
        }
        let f = &self.live_feeds[&cat];
        if f.videos.is_empty() {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                if f.loading {
                    ui.spinner();
                    ui.label(RichText::new(format!("Finding live {cat} streams…")).color(tc().sub));
                } else if let Some(e) = &f.error {
                    ui.label(RichText::new(format!("⚠ {e}")).color(tc().error));
                } else {
                    ui.label(RichText::new(format!("Nobody is live for {cat} right now.")).color(tc().sub));
                }
            });
        }
        Some(f.videos.clone())
    }

    /// Ask YouTube for `n` movies of one kind (a chip on the Movies page).
    fn load_movies(&mut self, name: &str, n: u32, ctx: &egui::Context) {
        let query = MOVIE_KINDS.iter().find(|(k, _)| *k == name).map_or(format!("{} full movie", name.to_lowercase()), |(_, q)| q.to_string());
        let f = self.movie_feeds.entry(name.to_string()).or_default();
        f.loading = true;
        f.n = n;
        f.error = None;
        let (tx, c, name) = (self.tx.clone(), ctx.clone(), name.to_string());
        thread::spawn(move || {
            let t0 = std::time::Instant::now();
            let r = movie_search(&query, n);
            plog(&format!("movies {name} loaded in {:.1} s ({} found)", t0.elapsed().as_secs_f64(), r.as_ref().map_or(0, |l| l.len())));
            let _ = tx.send(Msg::MovieVideos(name, n, r));
            c.request_repaint();
        });
    }

    /// The Movies page: a note, the chips, and the movies of the chip picked.
    fn movies_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> Vec<Video> {
        ui.label(RichText::new("   Full movies that are free to watch on YouTube.").size(13.0).color(tc().sub))
            .on_hover_text("Movies you rent or buy on YouTube are copy-protected, so RustyTube can't play them; these are uploaded free.");
        ui.add_space(10.0);
        let mut pick = None;
        let row = egui::ScrollArea::horizontal().id_salt("movie_chips").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
            wheel_sideways(ui);
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.spacing_mut().item_spacing.x = 10.0;
                for (name, _) in MOVIE_KINDS {
                    if chip(ui, name, self.movie_cat == *name).clicked() {
                        pick = Some(name.to_string());
                    }
                }
                ui.add_space(6.0);
            });
        });
        fade_row(ui, &row);
        ui.add_space(14.0);
        if let Some(p) = pick {
            self.movie_cat = p;
        }
        let cat = self.movie_cat.clone();
        if !self.movie_feeds.get(&cat).is_some_and(|f| f.loading || f.n > 0) {
            self.load_movies(&cat, 40, ctx);
        }
        let f = &self.movie_feeds[&cat];
        if f.videos.is_empty() {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                if f.loading {
                    ui.spinner();
                    ui.label(RichText::new(format!("Finding {} movies…", if cat == "Popular" { "popular" } else { &cat })).color(tc().sub));
                } else if let Some(e) = &f.error {
                    ui.label(RichText::new(format!("⚠ {e}")).color(tc().error));
                } else {
                    ui.label(RichText::new("No movies found. Press Refresh to try again.").color(tc().sub));
                }
            });
        }
        f.videos.clone()
    }

    /// Scrolled near the end of a kind of movie: ask for more.
    fn movie_more(&mut self, ctx: &egui::Context) {
        let cat = self.movie_cat.clone();
        let Some(f) = self.movie_feeds.get(&cat) else { return };
        if f.loading || f.done || f.n >= 300 {
            return;
        }
        let n = f.n + 40;
        self.load_movies(&cat, n, ctx);
    }

    /// Scrolled near the end of a kind of live stream: ask for more.
    fn live_more(&mut self, ctx: &egui::Context) {
        let Some(cat) = self.live_cat.clone().filter(|c| c != "Following") else { return };
        let Some(f) = self.live_feeds.get(&cat) else { return };
        if f.loading || f.done || f.n >= 240 {
            return;
        }
        let n = f.n + 30;
        let query = self.live_chips().into_iter().find(|(name, _)| *name == cat).map_or(cat.to_lowercase(), |(_, q)| q);
        self.load_live(&cat, &query, n, ctx);
    }

    /// Scrolled near the end of a game's videos: ask for more.
    fn game_more(&mut self, ctx: &egui::Context) {
        let Some(name) = self.gaming_game.clone() else { return };
        let Some(f) = self.game_feeds.get(&name) else { return };
        if f.loading || f.done || f.n >= 400 {
            return;
        }
        let n = f.n + 40;
        let g = self
            .gaming_games()
            .into_iter()
            .find(|g| g.name == name)
            .or_else(|| GAMES.iter().find(|x| x.0 == name).map(|(n, q, w)| GameChip { name: n.to_string(), query: q.to_string(), words: w.iter().map(|w| w.to_string()).collect() }))
            .unwrap_or(GameChip { name: name.clone(), query: name.clone(), words: vec![name.to_lowercase()] });
        self.load_game(&g, n, ctx);
    }

    /// After signing in or out, everything needs reloading.
    fn reset_feeds(&mut self, ctx: &egui::Context) {
        self.home_cached = false; // that list was the other account's
        self.game_feeds.clear();
        self.gaming_chips.clear();
        self.live_feeds.clear();
        self.live_following.clear();
        for p in ALL_PAGES {
            self.gens.entry(p).and_modify(|g| *g += 1); // drop any in-flight results
            self.feeds.insert(p, Feed::default());
        }
        if self.page != Page::Watch {
            self.page = Page::Home;
        }
        self.load(Page::Home, ctx);
    }

    /// Refresh an account's name/photo in the background (and notice if it got signed out).
    fn refresh_account(&mut self, file: String, ctx: &egui::Context) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let r = account_info(&file);
            let _ = tx.send(Msg::Account(file, r));
            ctx.request_repaint();
        });
    }

    fn account_checked(&mut self, file: String, r: Result<Info, String>) {
        let Some(i) = self.config.accounts.iter().position(|a| a.cookie_file == file) else { return };
        match r {
            Ok((name, handle, photo)) => {
                let a = &mut self.config.accounts[i];
                (a.name, a.handle, a.photo) = (name, handle, photo);
                self.config.save();
            }
            Err(e) => {
                if Some(i) == self.config.active {
                    self.account_warning = format!("{}: {e}", self.config.accounts[i].display_name());
                }
            }
        }
    }

    /// Open the temporary sign-in window (on a background thread) and wait for it.
    fn start_signin(&mut self, ctx: &egui::Context) {
        self.signin_busy = true;
        self.signin_msg = "Sign in to Google in the Firefox window that opened.".into();
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let _ = tx.send(Msg::SignedIn(sign_in_flow()));
            ctx.request_repaint();
        });
    }

    fn signin_finished(&mut self, r: Result<Account, String>, ctx: &egui::Context) {
        self.signin_busy = false;
        match r {
            Ok(a) => {
                self.signin_msg.clear();
                self.signin_open = false;
                // Signed in to an account RustyTube already had? Replace the old login.
                let same = self.config.accounts.iter().position(|x| {
                    (!a.handle.is_empty() && x.handle == a.handle) || (a.handle.is_empty() && !a.name.is_empty() && x.name == a.name)
                });
                let idx = match same {
                    Some(i) => {
                        let old = std::mem::replace(&mut self.config.accounts[i], a);
                        let _ = std::fs::remove_file(&old.cookie_file);
                        i
                    }
                    None => {
                        self.config.accounts.push(a);
                        self.config.accounts.len() - 1
                    }
                };
                self.switch_to(Some(idx), ctx);
            }
            Err(e) => self.signin_msg = e,
        }
    }

    /// Use account `idx` (or none = signed out) and reload everything.
    fn switch_to(&mut self, idx: Option<usize>, ctx: &egui::Context) {
        self.config.active = idx;
        self.config.save();
        *COOKIES.lock().unwrap() = self.config.current().map(|a| a.cookie_file.clone());
        self.account_warning.clear();
        self.reset_feeds(ctx);
    }

    fn start_search(&mut self, ctx: &egui::Context) {
        let q = self.query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.history.searches.retain(|s| s != &q);
        self.history.searches.insert(0, q.clone());
        self.history.searches.truncate(30);
        self.history.save();
        self.search_filter = SearchFilter::default(); // a new search starts without filters
        self.search_title = q;
        self.page = Page::Search;
        self.load(Page::Search, ctx);
    }

    /// Play `list[idx]` in the built-in player. For shorts, `list` becomes the up/down queue.
    /// Play `list[idx]` as part of a playlist: the rest plays on by itself.
    fn play_in_playlist(&mut self, list: &[Video], idx: usize, name: &str) {
        self.play(list, idx);
        self.queue = list.to_vec();
        self.queue_pos = idx;
        self.queue_name = Some(name.to_string());
    }

    fn play(&mut self, list: &[Video], idx: usize) {
        let v = list[idx].clone();
        self.queue_name = None;
        if v.short {
            self.queue = list.iter().filter(|s| s.short).cloned().collect();
            self.queue_pos = self.queue.iter().position(|s| s.id == v.id).unwrap_or(0);
        } else {
            self.queue.clear();
            self.queue_pos = 0;
        }
        // The player needs the window's OpenGL context, which we get at the start of the next frame.
        self.pending_play = Some(v.clone());
        self.egui_ctx.request_repaint();
        if !self.config.history_paused {
            self.history.watched.retain(|w| w.id != v.id);
            self.history.watched.insert(0, Video { file: String::new(), ..v });
            self.history.watched.truncate(200);
            self.history.save();
        }
    }

    /// Start `v` in the built-in player (creating the player the first time).
    fn start_playback(&mut self, frame: &mut eframe::Frame, v: Video) {
        self.remember_spot(); // where you were in the video that's playing now
        // Watching the preview of this video? Carry on from where it got to.
        let from_preview = if self.hp_id == v.id && !v.live { self.hp.as_ref().and_then(|p| p.get_f64("time-pos")).filter(|t| *t > 2.0) } else { None };
        self.stop_preview();
        if from_preview.is_some() && self.next_start.is_none() {
            self.next_start = from_preview;
        }
        if self.player.is_none() && self.player_error.is_none() {
            match Player::new(frame, &self.egui_ctx, &self.display) {
                Ok(p) => self.player = Some(p),
                Err(e) => self.player_error = Some(e),
            }
        }
        let Some(p) = &self.player else {
            let e = self.player_error.clone().unwrap_or_default();
            self.status = format!("The built-in player couldn't start ({e}), so the video opened in mpv instead.");
            let list = if v.short { self.queue.clone() } else { vec![v.clone()] };
            let i = list.iter().position(|x| x.id == v.id).unwrap_or(0);
            self.play_external(&list, i, None);
            return;
        };
        p.set("volume", &format!("{:.0}", self.config.volume.unwrap_or(100.0)));
        *self.remote.lock().unwrap() = Some(p.remote());
        let now = self.egui_ctx.input(|i| i.time);
        if now >= self.reviving_until {
            *self.stats.videos.entry(today()).or_insert(0) += 1;
            if v.short {
                *self.stats.shorts.entry(today()).or_insert(0) += 1;
            }
        }
        // Start where you left off last time (or where a chapter link asked).
        let asked = self.next_start.take();
        let resume = if v.short { None } else { self.positions.get(&v.id).and_then(resume_from) };
        let start = asked.or(resume);
        p.set("start", &start.map_or("none".to_string(), |t| format!("{t:.1}")));
        self.toast = match (asked, resume) {
            (None, Some(t)) => Some(Toast { text: format!("Continuing from {}", fmt_duration(t as u64)), at: now, button: Some("Start over"), back_to: 0.0 }),
            _ => None,
        };
        let format = if self.audio_only { "bestaudio/best".to_string() } else { video_format(self.config.quality) };
        let ready = if v.file.is_empty() { self.streams.get(&format!("{}|{format}", v.id)).filter(|s| !s.live) } else { None };
        p.command(&["change-list", "audio-files", "clr", ""]);
        if v.file.is_empty() && ready.is_none() {
            p.set("ytdl-format", &format);
            // Play as you (age-restricted videos work) and add it to your YouTube history.
            let mark = if self.config.history_paused { "" } else { ",mark-watched=" };
            let cookies = self.config.current().map(|a| format!("cookies={}{mark}", a.cookie_file)).unwrap_or_default();
            let testing = std::env::var_os("RUSTYTUBE_MUTE").is_some(); // tests don't touch your YouTube history
            p.set("ytdl-raw-options", if testing { "" } else { &cookies });
        }
        // Hidden test option: RUSTYTUBE_TEST_STOP=SECONDS makes the first play of a video stop there, like a
        // dropped connection (to test that it's loaded again from the same spot).
        let stop_at = std::env::var("RUSTYTUBE_TEST_STOP").ok().filter(|_| now >= self.reviving_until);
        p.set("end", stop_at.as_deref().unwrap_or("none"));
        // Shorts loop like on YouTube, except in a playlist, which moves on to the next video.
        p.set("loop-file", if v.short && self.queue_name.is_none() { "inf" } else { "no" });
        if std::env::var_os("RUSTYTUBE_MUTE").is_some() {
            p.set("mute", "yes"); // hidden test option
        }
        match &ready {
            Some(s) => {
                // Found earlier: play it straight away.
                p.set("force-media-title", &v.title);
                load_stream(p, s);
                if std::env::var_os("RUSTYTUBE_MUTE").is_none() && !self.config.history_paused {
                    if let Some(a) = self.config.current() {
                        mark_watched_later(&v.id, &a.cookie_file);
                    }
                }
            }
            None => {
                p.set("force-media-title", "");
                p.command(&["loadfile", &v.url(), "replace"]);
            }
        }
        if std::env::var_os("RUSTYTUBE_PROFILE").is_some() {
            *PLAY_T0.lock().unwrap() = Some((v.id.clone(), std::time::Instant::now()));
            eprintln!("PROFILE start {} {}", v.id, if ready.is_some() { "found early" } else { "looked up now" });
        }
        p.set("pause", "no");
        self.playing_audio_only = self.audio_only || is_audio_file(&v.file);
        if v.file.is_empty() {
            // SponsorBlock parts, and chapters/subtitles if the watch page isn't loading them.
            if !self.config.sponsorblock_off && !self.segments.contains_key(&v.id) {
                let (tx, c, id) = (self.tx.clone(), self.egui_ctx.clone(), v.id.clone());
                thread::spawn(move || {
                    let segs = fetch_segments(&id);
                    let _ = tx.send(Msg::Sponsor(id, segs));
                    c.request_repaint();
                });
            }
            let on_watch_page = self.watch.as_ref().is_some_and(|w| w.video.id == v.id);
            if !on_watch_page && !self.media_cache.contains_key(&v.id) {
                let (tx, c, id) = (self.tx.clone(), self.egui_ctx.clone(), v.id.clone());
                thread::spawn(move || {
                    if let Ok(d) = fetch_details(&id) {
                        let _ = tx.send(Msg::Media(id, d.media));
                        c.request_repaint();
                    }
                });
            }
        }
        self.next_ready_for = None; // the next video gets ready once this one is playing
        self.now_playing = Some(v);
    }

    fn autoplay_go(&mut self, next: Video, ctx: &egui::Context) {
        let follow = self.page == Page::Watch;
        self.play(&[next.clone()], 0);
        if follow {
            self.open_watch(next, ctx);
        }
    }

    /// The seek-bar preview picture for where the mouse points (one frame behind, which you can't see).
    fn update_preview(&mut self, ctx: &egui::Context) {
        self.preview = None;
        let Some(t) = ctx.data(|d| d.get_temp::<f64>(egui::Id::new("seek_hover"))) else { return };
        let Some(sb) = self.now_playing.as_ref().and_then(|v| self.media_cache.get(&v.id)).and_then(|m| m.storyboard.clone()) else { return };
        let per = (sb.rows * sb.cols) as usize;
        let n = (t * sb.fps).floor().max(0.0) as usize;
        let (sheet, cell) = if n / per < sb.urls.len() { (n / per, n % per) } else { (sb.urls.len() - 1, per - 1) };
        let url = sb.urls[sheet].clone();
        let key = format!("sb:{url}");
        let now = ctx.input(|i| i.time);
        let Some(tex) = self.thumbs.get_urls(key.clone(), vec![url], 0, 0, now) else { return };
        let Some([w, h]) = self.thumbs.size_of(&key) else { return };
        let (fw, fh) = (sb.w as f32 / w as f32, sb.h as f32 / h as f32);
        let rows_here = ((h as u32) / sb.h.max(1)).max(1) as usize;
        let (col, row) = (cell % sb.cols as usize, (cell / sb.cols as usize).min(rows_here - 1));
        let uv = Rect::from_min_size(egui::pos2(col as f32 * fw, row as f32 * fh), Vec2::new(fw.min(1.0), fh.min(1.0)));
        self.preview = Some((tex, uv));
    }

    fn stop_preview(&mut self) {
        if !self.hp_id.is_empty() {
            if let Some(p) = &self.hp {
                p.command(&["stop"]);
            }
            self.hp_id.clear();
        }
    }

    /// Play the video you're pointing at in its card (after a moment, once its stream is found).
    fn hover_preview(&mut self, frame: &mut eframe::Frame, hovered: Option<String>, scrolling: bool, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let size = ctx.data_mut(|d| {
            let got = d.get_temp::<[i32; 2]>(egui::Id::new("hp_size"));
            d.remove::<[i32; 2]>(egui::Id::new("hp_size"));
            d.remove::<(String, egui::TextureId, f32, bool, u64)>(egui::Id::new("hp_show"));
            got
        });
        if let Some(p) = self.hp.as_mut() {
            if let Some(sz) = size {
                p.want_size = sz;
            }
            p.update();
        }
        let toggled = ctx.data_mut(|d| {
            let got = d.get_temp::<bool>(egui::Id::new("hp_mute_toggle"));
            d.remove::<bool>(egui::Id::new("hp_mute_toggle"));
            got
        });
        let test_mute = std::env::var_os("RUSTYTUBE_MUTE").is_some();
        if toggled.is_some() {
            self.hp_muted = !self.hp_muted;
            if let Some(p) = &self.hp {
                p.set("mute", if self.hp_muted || test_mute { "yes" } else { "no" });
            }
        }
        let want = hovered.filter(|_| !self.config.hover_preview_off && !self.audio_only && self.player_error.is_none());
        if want.as_deref() != Some(self.hp_id.as_str()) {
            self.stop_preview();
        }
        let Some(id) = want else {
            self.hp_want.clear();
            return;
        };
        if id != self.hp_want {
            self.hp_want = id.clone();
            self.hp_since = now;
            self.hp_retried = false;
            self.prefetch_stream(&id); // straight away (it takes a few seconds)
        }
        if scrolling {
            self.hp_since = now; // wait until scrolling stops
        }
        if self.hp_id.is_empty() {
            if now - self.hp_since < 0.8 {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            let key = format!("{id}|{}", video_format(self.config.quality));
            let Some(s) = self.streams.get(&key) else {
                if self.streams.has_failed(&key) {
                    if !self.hp_retried {
                        // Couldn't find it: try once more.
                        self.hp_retried = true;
                        plog(&format!("preview {id}: lookup failed, trying again"));
                        self.prefetch_stream(&id);
                    } else {
                        return; // no preview for this one (the thumbnail stays)
                    }
                }
                ctx.request_repaint_after(Duration::from_millis(150)); // still being found
                return;
            };
            if self.hp.is_none() {
                match Player::new(frame, &self.egui_ctx, &self.display) {
                    Ok(p) => {
                        p.set("demuxer-max-bytes", "16MiB"); // a preview needs little
                        p.set("demuxer-max-back-bytes", "4MiB");
                        self.hp = Some(p);
                    }
                    Err(_) => {
                        self.config.hover_preview_off = true; // not saved: just this time
                        return;
                    }
                }
            }
            let p = self.hp.as_ref().unwrap();
            p.set("volume", &format!("{:.0}", self.config.volume.unwrap_or(100.0)));
            p.set("mute", if self.hp_muted || test_mute { "yes" } else { "no" });
            load_stream(p, &s);
            p.set("pause", "no");
            self.hp_loaded = p.loaded;
            self.hp_ends = p.ends;
            self.hp_id = id;
            plog(&format!("preview start {} {:.1} s after pointing", self.hp_id, now - self.hp_since));
        }
        // Showing: tell the card (it draws the picture, a progress bar and the mute button).
        let failed = self.hp.as_ref().is_some_and(|p| p.ends > self.hp_ends && p.loaded == self.hp_loaded);
        if failed {
            // YouTube refused the link after all: look it up again (once).
            let id = self.hp_id.clone();
            plog(&format!("preview {id}: the player couldn't load the link (tried again before: {})", self.hp_retried));
            self.streams.forget(&format!("{id}|{}", video_format(self.config.quality)));
            self.stop_preview();
            if !self.hp_retried {
                self.hp_retried = true;
                self.prefetch_stream(&id);
            }
            return;
        }
        let p = self.hp.as_ref().unwrap();
        if let Some(t) = p.get_f64("time-pos").filter(|t| *t > 0.05) {
            if self.hp_since > 0.0 {
                // Once per preview (scrolling moves hp_since on, which would log it again every frame).
                static LOGGED: Mutex<(String, u64)> = Mutex::new((String::new(), 0));
                let mut l = LOGGED.lock().unwrap();
                if (l.0.as_str(), l.1) != (self.hp_id.as_str(), self.hp_loaded) {
                    *l = (self.hp_id.clone(), self.hp_loaded);
                    plog(&format!("preview shown {} {:.1} s after pointing", self.hp_id, now - self.hp_since));
                }
                self.hp_since = -1.0;
            }
            let dur = p.get_f64("duration").unwrap_or(0.0);
            let frac = if dur > 0.0 { (t / dur) as f32 } else { 0.0 };
            let left = (dur - t).max(0.0) as u64;
            let show = (self.hp_id.clone(), p.texture_id, frac, self.hp_muted, left);
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("hp_show"), show));
            ctx.request_repaint_after(Duration::from_millis(250)); // keep the progress bar moving
        } else {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    fn prefetch_stream(&self, id: &str) {
        let format = if self.audio_only { "bestaudio/best".to_string() } else { video_format(self.config.quality) };
        // Tests play without your account (RUSTYTUBE_TEST_COOKIES=1 still uses it to look links up, which changes nothing).
        let testing = std::env::var_os("RUSTYTUBE_MUTE").is_some() && std::env::var_os("RUSTYTUBE_TEST_COOKIES").is_none();
        let cookies = if testing { None } else { self.config.current().map(|a| a.cookie_file.clone()) };
        self.streams.prefetch(id, &format, cookies);
    }

    /// Add a video to the queue (right after the current one, or at the end).
    fn enqueue(&mut self, v: Video, next: bool, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if self.queue_name.is_none() {
            match self.now_playing.clone() {
                Some(cur) => {
                    self.queue = vec![cur];
                    self.queue_pos = 0;
                    self.queue_name = Some("Queue".into());
                }
                None => {
                    // Nothing playing: start it now.
                    self.play_in_playlist(&[v.clone()], 0, "Queue");
                    self.open_watch(v, ctx);
                    return;
                }
            }
        }
        if let Some(i) = self.queue.iter().position(|q| q.id == v.id) {
            if i > self.queue_pos {
                self.queue.remove(i);
            }
        }
        let at = if next { self.queue_pos + 1 } else { self.queue.len() };
        let title = v.title.clone();
        self.queue.insert(at.min(self.queue.len()), v);
        self.snack = Some((format!("{} “{}”", if next { "Playing next:" } else { "Added to queue:" }, title), now));
    }

    /// Things picked from a video's right-click menu.
    fn card_action(&mut self, v: Video, act: u8, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        match act {
            CARD_PLAY_NEXT => self.enqueue(v, true, ctx),
            CARD_QUEUE => self.enqueue(v, false, ctx),
            CARD_REMOVE_HISTORY => {
                self.history.watched.retain(|x| x.id != v.id);
                self.history.save();
                match self.config.current().map(|a| a.cookie_file.clone()) {
                    Some(file) => {
                        self.snack = Some(("Removing it from your YouTube history…".into(), now));
                        let (tx, c, id) = (self.tx.clone(), ctx.clone(), v.id.clone());
                        thread::spawn(move || {
                            let r = run_helper(Some(&file), "history_remove", &id, "", None).map(|_| ());
                            let _ = tx.send(Msg::HistoryRemoved(id, r));
                            c.request_repaint();
                        });
                    }
                    None => self.snack = Some(("Removed from your history.".into(), now)),
                }
            }
            CARD_BLOCK => self.block_channel(&v.channel_url, &v.channel, ctx),
            CARD_HIDE | CARD_HIDE_CHANNEL => {
                if act == CARD_HIDE {
                    self.config.hidden_videos.push(v.id.clone());
                    self.snack = Some(("Got it, you won't see that video again.".into(), now));
                } else {
                    self.config.hidden_channels.push((v.channel_url.clone(), v.channel.clone()));
                    self.snack = Some((format!("You won't be shown videos from {} in For You, Shorts or search.", v.channel), now));
                }
                self.config.save();
                for p in [Page::Home, Page::Shorts, Page::Search] {
                    if let Some(f) = self.feeds.get_mut(&p) {
                        f.videos.retain(|x| !self.config.is_hidden(x));
                    }
                }
            }
            _ => {}
        }
    }

    /// Block a channel everywhere: feeds, search, Up next, comments and live chat.
    fn block_channel(&mut self, url: &str, name: &str, ctx: &egui::Context) {
        if is_blocked(url, name) {
            return;
        }
        let b = Blocked { url: url.to_string(), name: name.to_string(), id: channel_id_of(url), handle: if url.contains("/@") { url.to_string() } else { String::new() } };
        self.config.blocked.push(b);
        self.blocked_changed();
        let now = ctx.input(|i| i.time);
        let who = if name.is_empty() { "That channel".to_string() } else { name.to_string() };
        self.snack = Some((format!("⛔ Blocked {who}. You won't see their videos, comments or chat messages."), now));
        // Look up its permanent id and @handle, so every kind of link to it matches.
        if !url.is_empty() {
            let (tx, c, url) = (self.tx.clone(), ctx.clone(), url.to_string());
            let cookies = COOKIES.lock().unwrap().clone();
            thread::spawn(move || {
                if let Ok(v) = run_helper(cookies.as_deref(), "channel_id", &url, "", None) {
                    let _ = tx.send(Msg::BlockResolved(url, v["id"].as_str().unwrap_or_default().to_string(), v["handle"].as_str().unwrap_or_default().to_string()));
                    c.request_repaint();
                }
            });
        }
    }

    fn unblock_channel(&mut self, i: usize) {
        if i < self.config.blocked.len() {
            self.config.blocked.remove(i);
            self.blocked_changed();
        }
    }

    /// Save the blocked list and take blocked channels off the screen.
    fn blocked_changed(&mut self) {
        *BLOCKED.lock().unwrap() = self.config.blocked.clone();
        if std::env::var_os("RUSTYTUBE_MUTE").is_none() {
            self.config.save();
        }
        for p in [Page::Home, Page::Shorts, Page::Search, Page::Gaming, Page::Live, Page::Subs] {
            if let Some(f) = self.feeds.get_mut(&p) {
                f.videos.retain(|x| !is_blocked(&x.channel_url, &x.channel));
            }
        }
        if let Some(w) = self.watch.as_mut() {
            if w.up_next.as_ref().is_some_and(|n| is_blocked(&n.channel_url, &n.channel)) {
                w.up_next = None;
            }
        }
        if let Some(c) = self.chat.as_mut() {
            c.msgs.retain(|m| !chat_blocked(m));
        }
    }

    /// Start or stop the live chat to match what's on screen.
    /// Send a message in the live chat (YouTube's own emojis go as emojis, not text).
    fn send_chat(&mut self, text: String, ctx: &egui::Context) {
        let cookies = self.config.current().map(|a| a.cookie_file.clone());
        let Some(c) = self.chat.as_mut() else { return };
        let (Some((params, ..)), Some(cookies)) = (c.send.clone(), cookies) else { return };
        // Split into text pieces and emojis.
        let mut segs: Vec<serde_json::Value> = Vec::new();
        let mut buf = String::new();
        for (i, word) in text.split(' ').enumerate() {
            if i > 0 {
                buf.push(' ');
            }
            match c.emoji_ids.get(word) {
                Some(eid) => {
                    if !buf.is_empty() {
                        segs.push(serde_json::json!({ "text": std::mem::take(&mut buf) }));
                    }
                    segs.push(serde_json::json!({ "emojiId": eid }));
                }
                None => buf.push_str(word),
            }
        }
        if !buf.is_empty() {
            segs.push(serde_json::json!({ "text": buf }));
        }
        c.sending = true;
        c.send_error = None;
        let dry = std::env::var("RUSTYTUBE_CHAT_SEND").is_ok_and(|s| s == "dry");
        let (tx, ctx, id) = (self.tx.clone(), ctx.clone(), c.video.clone());
        thread::spawn(move || {
            let pieces = serde_json::Value::Array(segs).to_string();
            let req = serde_json::json!({ "mode": "chat_send", "cookies": cookies, "video": id, "text": pieces, "extra": params, "dry": dry }).to_string();
            let r = helper_raw(&req).map(|v| {
                if dry {
                    eprintln!("CHAT DRY {}", v["dry"]["richMessage"]);
                }
            });
            if dry {
                thread::sleep(Duration::from_secs(4)); // keep the test's text on screen a moment
            }
            let _ = tx.send(Msg::ChatSent(id, r));
            ctx.request_repaint();
        });
    }

    /// Chat replay: show messages as the video reaches them, and fetch more ahead of time.
    fn chat_replay_tick(&mut self) {
        let Some(c) = self.chat.as_mut().filter(|c| c.replay && c.stdin.is_some() && c.error.is_none()) else { return };
        if self.now_playing.as_ref().map(|v| &v.id) != Some(&c.video) {
            return;
        }
        let Some(pos) = self.player.as_ref().and_then(|p| p.get_f64("time-pos")) else { return };
        let ms = (pos * 1000.0) as u64;
        if c.waiting {
            return;
        }
        let jumped = ms + 3000 < c.last_ms || ms > c.end_ms + 60_000 || (c.end_ms == 0 && !c.got_any);
        if jumped {
            // Started, or you jumped around: get the chat from here.
            c.msgs.clear();
            c.later.clear();
            c.done = false;
            c.from_ms = ms;
            c.end_ms = ms;
            c.ask(&format!("seek {ms}"));
        } else if !c.done && ms + 30_000 > c.end_ms {
            c.ask("more");
        }
        c.last_ms = ms;
        while c.later.front().is_some_and(|m| m.t.unwrap_or(0) <= ms) {
            let m = c.later.pop_front().unwrap();
            c.msgs.push_back(m);
        }
        while c.msgs.len() > 200 {
            c.msgs.pop_front();
        }
    }

    fn chat_act(&mut self, a: ChatAct, ctx: &egui::Context) {
        match a {
            ChatAct::Send(t) => self.send_chat(t, ctx),
            ChatAct::PopOut => self.chat_popped = true,
            ChatAct::PopIn => self.chat_popped = false,
        }
    }

    /// The chat in its own window (Pop out).
    fn chat_window(&mut self, ctx: &egui::Context) {
        if !self.chat_popped {
            return;
        }
        if self.chat.is_none() {
            return;
        }
        let now = ctx.input(|i| i.time);
        let signed = self.signed_in();
        let title = details_title(&self.watch);
        let chan = self.watch.as_ref().and_then(|w| w.details.as_ref()).and_then(|d| d.as_ref().ok()).map(|d| d.channel.clone()).unwrap_or_default();
        let mut act = None;
        let mut closed = false;
        let c = self.chat.as_mut().unwrap();
        let replay = c.replay;
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("rustytube-chat"),
            egui::ViewportBuilder::default()
                .with_title(format!("{} — {title}", if replay { "Chat replay" } else { "Live chat" }))
                .with_app_id("rustytube")
                .with_inner_size([440.0, 720.0])
                .with_min_inner_size([300.0, 320.0]),
            |ctx, _| {
                egui::CentralPanel::default().frame(egui::Frame::default().fill(tc().panel).inner_margin(Margin::same(10))).show(ctx, |ui| {
                    act = chat_ui(ui, c, signed, &chan, true, now);
                });
                if ctx.input(|i| i.viewport().close_requested()) {
                    closed = true;
                }
                if !c.got_any || c.sending {
                    ctx.request_repaint_after(Duration::from_millis(250));
                }
            },
        );
        if closed {
            self.chat_popped = false;
        }
        if let Some(a) = act {
            self.chat_act(a, ctx);
        }
    }

    fn manage_chat(&mut self, ctx: &egui::Context) {
        let want = self
            .watch
            .as_ref()
            .filter(|_| self.page == Page::Watch && self.pip.is_none())
            .filter(|w| w.details.as_ref().is_some_and(|d| d.as_ref().is_ok_and(|d| d.live || d.replay)))
            .map(|w| w.video.id.clone());
        let replay = self.watch.as_ref().and_then(|w| w.details.as_ref()).is_some_and(|d| d.as_ref().is_ok_and(|d| !d.live && d.replay));
        if self.chat.as_ref().map(|c| &c.video) == want.as_ref() {
            return;
        }
        if let Some(pid) = self.chat.take().and_then(|c| c.pid) {
            os::stop_pid(pid);
        }
        if want.is_none() && self.page != Page::Watch {
            self.chat_popped = false; // left the stream: the chat window closes
        }
        if let Some(id) = want {
            let cookies = self.config.current().map(|a| a.cookie_file.clone());
            let started = start_chat(&id, cookies, replay, self.tx.clone(), ctx.clone());
            let (pid, stdin) = match started {
                Some((p, i)) => (Some(p), i),
                None => (None, None),
            };
            let a = self.config.current();
            let me: Vec<String> = a
                .map(|a| if a.handle.is_empty() { format!("@{}", a.name) } else { a.handle.clone() })
                .filter(|h| h.len() > 2)
                .map(|h| vec![h.to_lowercase()])
                .unwrap_or_default();
            let draft = std::env::var("RUSTYTUBE_CHAT_TYPE").unwrap_or_default(); // hidden test option
            self.chat = Some(Chat {
                video: id,
                msgs: Default::default(),
                error: pid.is_none().then(|| "Couldn't start the chat.".to_string()),
                pid,
                got_any: false,
                send: None,
                restricted: None,
                emoji_ids: HashMap::new(),
                chan_emojis: Vec::new(),
                draft,
                sending: false,
                send_error: None,
                me,
                pinned: Vec::new(),
                replay,
                stdin,
                later: Default::default(),
                from_ms: 0,
                end_ms: 0,
                done: false,
                waiting: false,
                last_ms: 0,
            });
        }
    }

    /// The ⚙ Settings window.
    fn check_ytdlp(&mut self, ctx: &egui::Context) {
        self.ytdlp_checking = true;
        let (tx, c) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let _ = tx.send(Msg::YtDlp(ytdlp_info()));
            c.request_repaint();
        });
    }

    fn check_update(&mut self, ctx: &egui::Context, manual: bool) {
        self.upd = Upd::Checking;
        let (tx, c) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let _ = tx.send(Msg::UpdateChecked(update::check(), manual));
            c.request_repaint();
        });
    }

    /// Download the update (and check it), then install it now, or (`on_exit`) when RustyTube closes.
    fn start_update(&mut self, r: update::Release, ctx: &egui::Context, on_exit: bool) {
        let got = Arc::new(AtomicU64::new(0));
        self.upd = Upd::Downloading(r.clone(), got.clone());
        self.upd_banner = true;
        let (tx, c, kind) = (self.tx.clone(), ctx.clone(), self.upd_kind.clone());
        // Keep the download bar moving.
        let c2 = c.clone();
        let busy = Arc::new(AtomicBool::new(true));
        let b2 = busy.clone();
        thread::spawn(move || {
            while b2.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(250));
                c2.request_repaint();
            }
        });
        thread::spawn(move || {
            let done = match update::download(&r, &kind, &got) {
                Err(e) => (Err(e), None),
                Ok(file) if on_exit => (Ok(None), Some(file)),
                Ok(file) => {
                    let _ = tx.send(Msg::UpdateDone(Ok(Some(update::After::Restart)), None)); // "installing…"
                    (update::install(&kind, &file, true).map(Some), Some(file))
                }
            };
            busy.store(false, Ordering::Relaxed);
            let _ = tx.send(Msg::UpdateDone(done.0, done.1));
            c.request_repaint();
        });
    }

    /// Install the update now and start RustyTube again.
    fn restart_for_update(&mut self, ctx: &egui::Context) {
        match std::mem::replace(&mut self.upd, Upd::Idle) {
            Upd::OnExit(r, file) => match update::install(&self.upd_kind, &file, true) {
                Ok(_) => tray_quit(ctx.clone()),
                Err(e) => self.upd = Upd::Failed(r, e, Some(file)),
            },
            other => {
                self.upd = other;
                update::relaunch_when_closed();
                tray_quit(ctx.clone());
            }
        }
    }

    /// The bar at the top when there's a new RustyTube.
    fn update_banner(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if !self.upd_banner {
            return;
        }
        let cur = update::current();
        let mut act: Option<&str> = None;
        egui::Frame::new()
            .fill(mix(tc().window, tc().accent, 0.12))
            .stroke(egui::Stroke::new(1.0_f32, mix(tc().border, tc().accent, 0.5)))
            .corner_radius(rr(8))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let text = |ui: &mut egui::Ui, t: String| {
                        ui.label(RichText::new(t).color(tc().text));
                    };
                    match &self.upd {
                        Upd::Found(r) => {
                            text(ui, format!("⬆ RustyTube {} is out (you have {cur}).", r.version));
                            if self.upd_kind.can_update() {
                                let label = if self.upd_kind.needs_password() { "Update now (asks for your password)" } else { "Update now" };
                                if ui.button(label).clicked() {
                                    act = Some("update");
                                }
                            } else if ui.button("Download page").on_hover_text(self.upd_kind.describe()).clicked() {
                                act = Some("page");
                            }
                            if ui.button("What's new").clicked() {
                                act = Some("notes");
                            }
                            if ui.button("Later").clicked() {
                                act = Some("hide");
                            }
                            if ui.button("Skip this version").clicked() {
                                act = Some("skip");
                            }
                        }
                        Upd::Downloading(r, got) => {
                            ui.spinner();
                            let size = self.upd_kind.size_of(r).max(1);
                            let done = got.load(Ordering::Relaxed);
                            text(ui, format!("Downloading RustyTube {}…", r.version));
                            ui.add(egui::ProgressBar::new((done as f32 / size as f32).min(1.0)).desired_width(180.0).show_percentage());
                        }
                        Upd::Installing(r) => {
                            ui.spinner();
                            if self.upd_kind.needs_password() {
                                text(ui, format!("Installing RustyTube {}: type your password in the window that opened.", r.version));
                            } else {
                                text(ui, format!("Installing RustyTube {}…", r.version));
                            }
                        }
                        Upd::Ready(r) => {
                            text(ui, format!("✔ RustyTube {} is installed. It's used once you restart RustyTube.", r.version));
                            if ui.button("Restart now").clicked() {
                                act = Some("restart");
                            }
                            if ui.button("Later").clicked() {
                                act = Some("hide");
                            }
                        }
                        Upd::OnExit(r, _) => {
                            text(ui, format!("✔ RustyTube {} is ready and installs when you close RustyTube.", r.version));
                            if ui.button("Restart now").clicked() {
                                act = Some("restart");
                            }
                            if ui.button("Later").clicked() {
                                act = Some("hide");
                            }
                        }
                        Upd::Failed(r, e, file) => {
                            ui.label(RichText::new(format!("⚠ Couldn't update to {}: {e}", r.version)).color(tc().error));
                            let cmd = file.as_ref().map(|f| update::manual_command(&self.upd_kind, f)).unwrap_or_default();
                            if !cmd.is_empty() {
                                text(ui, "You can install it from a terminal:".into());
                                ui.label(RichText::new(&cmd).monospace().color(tc().text));
                                if ui.button("Copy").clicked() {
                                    ui.ctx().copy_text(cmd.clone());
                                }
                            }
                            if ui.button("Try again").clicked() {
                                act = Some("update");
                            }
                            if ui.button("Download page").clicked() {
                                act = Some("page");
                            }
                            if ui.button("Close").clicked() {
                                act = Some("hide");
                            }
                        }
                        _ => {}
                    }
                });
            });
        ui.add_space(6.0);
        let release = match &self.upd {
            Upd::Found(r) | Upd::Failed(r, ..) | Upd::Ready(r) | Upd::OnExit(r, _) | Upd::Downloading(r, _) | Upd::Installing(r) => Some(r.clone()),
            _ => None,
        };
        match (act, release) {
            (Some("update"), Some(r)) => self.start_update(r, ctx, false),
            (Some("page"), Some(r)) => os::open(if r.page.is_empty() { format!("https://github.com/{}/releases", usertheme::GITHUB_REPO) } else { r.page }),
            (Some("notes"), _) => self.upd_notes = true,
            (Some("hide"), _) => self.upd_banner = false,
            (Some("skip"), Some(r)) => {
                self.config.update_skip = r.version;
                self.config.save();
                self.upd_banner = false;
            }
            (Some("restart"), _) => self.restart_for_update(ctx),
            _ => {}
        }
    }

    /// The release notes of the new version.
    fn update_notes_window(&mut self, ctx: &egui::Context) {
        if !self.upd_notes {
            return;
        }
        let r = match &self.upd {
            Upd::Found(r) | Upd::Failed(r, ..) | Upd::Ready(r) | Upd::OnExit(r, _) | Upd::Downloading(r, _) | Upd::Installing(r) => r.clone(),
            _ => {
                self.upd_notes = false;
                return;
            }
        };
        let mut open = true;
        egui::Window::new(RichText::new(format!("What's new in RustyTube {}", r.version)).size(17.0).color(tc().text))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(egui::Frame::window(&ctx.style()).fill(tc().window).inner_margin(Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(520.0);
                egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    for line in r.notes.lines() {
                        let l = line.trim_end();
                        if let Some(h) = l.strip_prefix("## ").or_else(|| l.strip_prefix("### ")).or_else(|| l.strip_prefix("# ")) {
                            ui.add_space(4.0);
                            ui.label(RichText::new(h).strong().size(15.0).color(tc().text));
                        } else if l.starts_with('|') {
                            // Tables (the download list) aren't needed here.
                        } else if let Some(item) = l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")) {
                            ui.label(RichText::new(format!("•  {}", item.replace("**", "").replace('`', ""))).color(tc().text));
                        } else if !l.is_empty() {
                            ui.label(RichText::new(l.replace("**", "").replace('`', "")).color(tc().text));
                        }
                    }
                });
                ui.add_space(6.0);
                if ui.link("See it on GitHub").clicked() && !r.page.is_empty() {
                    os::open(&r.page);
                }
            });
        if !open {
            self.upd_notes = false;
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.settings_open;
        let mut save = false;
        let signed = self.signed_in();
        egui::Window::new(RichText::new("⚙  Settings").size(18.0).color(tc().text))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(egui::Frame::window(&ctx.style()).fill(tc().window).inner_margin(Margin::same(20)))
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.spacing_mut().item_spacing.y = 8.0;
                let head = |ui: &mut egui::Ui, t: &str| {
                    ui.add_space(4.0);
                    ui.label(RichText::new(t).size(15.0).strong().color(tc().text));
                };
                head(ui, "Window");
                let mut tray = !self.config.tray_off;
                let has_tray = self.tray.is_some();
                if ui.add_enabled(has_tray, egui::Checkbox::new(&mut tray, "Keep running in the tray when I close the window")).changed() {
                    self.config.tray_off = !tray;
                    save = true;
                }
                if !has_tray {
                    ui.label(RichText::new("Your desktop has no tray area, so this is off.").size(12.5).color(tc().sub));
                }
                ui.horizontal(|ui| {
                    if self.shortcut_on_desktop {
                        ui.label(RichText::new("✔ RustyTube is on your desktop").color(tc().text));
                        if ui.small_button("Remove").clicked() {
                            os::remove_desktop_shortcut();
                            self.shortcut_on_desktop = os::desktop_shortcut_path().exists();
                            self.shortcut_error = None;
                        }
                    } else if ui.button("🖥  Add a shortcut to my desktop").clicked() {
                        self.shortcut_error = make_desktop_shortcut().err();
                        self.shortcut_on_desktop = os::desktop_shortcut_path().exists();
                    }
                });
                if let Some(e) = &self.shortcut_error {
                    ui.label(RichText::new(format!("Couldn't add it: {e}")).size(12.5).color(tc().error));
                }
                head(ui, "Player");
                let mut amb = !self.config.ambient_off;
                if ui.checkbox(&mut amb, "Ambient mode (a glow around the video in its colours)").changed() {
                    self.config.ambient_off = !amb;
                    save = true;
                }
                let mut sb = !self.config.sponsorblock_off;
                if ui.checkbox(&mut sb, "Skip sponsors and reminders (SponsorBlock)").changed() {
                    self.config.sponsorblock_off = !sb;
                    save = true;
                }
                let mut ap = !self.config.autoplay_off;
                if ui.checkbox(&mut ap, "Autoplay: play a suggested video when one ends").changed() {
                    self.config.autoplay_off = !ap;
                    save = true;
                }
                let mut hp = !self.config.hover_preview_off;
                if ui.checkbox(&mut hp, "Play videos when you point at them (muted at first)").changed() {
                    self.config.hover_preview_off = !hp;
                    save = true;
                }
                head(ui, "Discord");
                if ui.checkbox(&mut self.config.discord_on, "Show what I'm watching on my Discord profile").changed() {
                    save = true;
                }
                if self.config.discord_on {
                    ui.label(RichText::new("Discord has to be open on this computer (the app, not the website).").size(12.5).color(tc().sub));
                    egui::CollapsingHeader::new(RichText::new("Use a different Discord app (advanced)").size(12.5).color(tc().sub)).id_salt("discord_adv").show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Application ID").color(tc().sub));
                            if ui.add(egui::TextEdit::singleline(&mut self.config.discord_id).hint_text("RustyTube's own").desired_width(220.0)).changed() {
                                self.config.discord_id.retain(|c| c.is_ascii_digit());
                                save = true;
                            }
                        });
                        ui.label(RichText::new("Leave it empty to use RustyTube's own app.").size(12.5).color(tc().sub));
                    });
                    let st = DISCORD_STATUS.lock().unwrap().clone();
                    if !st.is_empty() {
                        ui.label(RichText::new(st).size(12.5).color(tc().sub));
                    }
                }
                head(ui, "Watch together");
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Relay server").color(tc().sub));
                    if ui.add(egui::TextEdit::singleline(&mut self.config.together_server).hint_text("https://ntfy.sh").desired_width(240.0)).changed() {
                        save = true;
                    }
                });
                ui.label(RichText::new("Rooms send the room code, video, play/pause/skip and your nickname through this server. Leave it empty to use the free public ntfy.sh, or put your own ntfy server here.").size(12.5).color(tc().sub));
                let mut la = !self.config.live_alerts_off;
                if ui.checkbox(&mut la, "Notify me when channels I subscribe to go live").changed() {
                    self.config.live_alerts_off = !la;
                    LIVE_ALERTS_OFF.store(!la, Ordering::Relaxed);
                    save = true;
                }
                let mut dl = !self.config.dislikes_off;
                if ui.checkbox(&mut dl, "Show dislike counts (estimates from Return YouTube Dislike)").changed() {
                    self.config.dislikes_off = !dl;
                    save = true;
                }
                let mut hp = self.config.history_paused;
                if ui.checkbox(&mut hp, "Pause history (videos aren't added, here or on YouTube)").changed() {
                    self.config.history_paused = hp;
                    save = true;
                }
                head(ui, "Updates");
                ui.label(RichText::new(format!("RustyTube {}, installed as {}", update::current(), self.upd_kind.describe())).size(12.5).color(tc().sub));
                let mut mode = self.config.update_mode.clone();
                if mode != "auto" && mode != "off" {
                    mode.clear();
                }
                ui.horizontal_wrapped(|ui| {
                    ui.radio_value(&mut mode, "auto".to_string(), "Update by itself");
                    ui.radio_value(&mut mode, String::new(), "Ask me first");
                    ui.radio_value(&mut mode, "off".to_string(), "Don't check");
                });
                if mode != self.config.update_mode {
                    self.config.update_mode = mode.clone();
                    save = true;
                }
                if mode == "auto" && self.upd_kind.needs_password() {
                    ui.label(RichText::new("RustyTube is a system package here, so it still asks before updating (it needs your password).").size(12.5).color(tc().sub));
                }
                let mut check = false;
                ui.horizontal(|ui| {
                    match &self.upd {
                        Upd::Checking => {
                            ui.spinner();
                            ui.label("Checking…");
                        }
                        Upd::UpToDate => {
                            ui.label(RichText::new("✔ You have the newest version.").color(tc().text));
                        }
                        Upd::CheckFailed(e) => {
                            ui.label(RichText::new(format!("Couldn't check: {e}")).color(tc().sub));
                        }
                        Upd::Idle => {}
                        _ => {
                            if ui.button("⬆ A new version is out: show it").clicked() {
                                self.upd_banner = true;
                                self.settings_open = false;
                            }
                        }
                    }
                    if matches!(self.upd, Upd::Idle | Upd::UpToDate | Upd::CheckFailed(_) | Upd::Found(_)) && ui.button("Check now").clicked() {
                        check = true;
                    }
                });
                if check {
                    self.check_update(ctx, true);
                }
                head(ui, "yt-dlp (what RustyTube uses to reach YouTube)");
                match &self.ytdlp {
                    _ if self.ytdlp_checking => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Checking…");
                        });
                    }
                    None => {
                        ui.label(RichText::new("Not checked yet today.").color(tc().sub));
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(format!("Couldn't check: {e}")).color(tc().sub));
                    }
                    Some(Ok(i)) if !i.old => {
                        ui.label(RichText::new(format!("✔ Up to date (version {})", i.installed)).color(tc().text));
                    }
                    Some(Ok(i)) => {
                        ui.label(RichText::new(format!("⚠ Out of date: you have {}, the newest is {}.", i.installed, i.latest)).color(tc().error));
                        if cfg!(windows) {
                            ui.label(RichText::new("YouTube changes things often, and old versions stop working.").size(12.5).color(tc().sub));
                            if ui.button("⬇ Update now").clicked() {
                                let ctx = ui.ctx().clone();
                                thread::spawn(move || {
                                    let _ = os::output_timeout({ let mut c = os::tool("yt-dlp"); c.arg("-U"); c }, 300);
                                    ctx.request_repaint();
                                });
                            }
                            ui.label(RichText::new("It takes a minute; then press Check now.").size(12.5).color(tc().sub));
                        } else {
                        ui.label(RichText::new("YouTube changes things often, and old versions stop working. To update, run this in a terminal:").size(12.5).color(tc().sub));
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&i.how).monospace().color(tc().text));
                            if ui.button("Copy").clicked() {
                                ui.ctx().copy_text(i.how.clone());
                            }
                        });
                        if i.how.contains("pacman") {
                            ui.label(RichText::new("If pacman has no update yet, it usually arrives within a few days.").size(12.5).color(tc().sub));
                        }
                        }
                    }
                }
                if !self.ytdlp_checking && ui.button("Check now").clicked() {
                    self.check_ytdlp(ctx);
                }
                if signed {
                    head(ui, "Notifications");
                    let mut alerts = self.config.alerts;
                    if ui.checkbox(&mut alerts, "Alert me when channels I subscribe to upload").changed() {
                        self.config.alerts = alerts;
                        save = true;
                        set_alerts(alerts);
                    }
                }
                head(ui, "Hidden videos and channels");
                ui.label(RichText::new("Right-click any video to hide it or its channel.").size(12.5).color(tc().sub));
                let n = self.config.hidden_videos.len();
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{n} hidden video{}", if n == 1 { "" } else { "s" })).color(tc().text));
                    if n > 0 && ui.button("Show them again").clicked() {
                        self.config.hidden_videos.clear();
                        save = true;
                    }
                });
                let mut unhide = None;
                for (i, (_, name)) in self.config.hidden_channels.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("🚫  {name}")).color(tc().text));
                        if ui.small_button("Unhide").clicked() {
                            unhide = Some(i);
                        }
                    });
                }
                if let Some(i) = unhide {
                    self.config.hidden_channels.remove(i);
                    save = true;
                }
                head(ui, "Blocked channels");
                ui.label(RichText::new("Right-click a video, or open a channel, to block it. Blocked channels disappear everywhere, including comments and live chat.").size(12.5).color(tc().sub));
                let mut unblock = None;
                if self.config.blocked.is_empty() {
                    ui.label(RichText::new("You haven't blocked anyone.").color(tc().sub));
                }
                for (i, b) in self.config.blocked.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("⛔  {}", if b.name.is_empty() { &b.url } else { &b.name })).color(tc().text));
                        if ui.small_button("Unblock").clicked() {
                            unblock = Some(i);
                        }
                    });
                }
                if let Some(i) = unblock {
                    self.unblock_channel(i);
                }
            });
        self.settings_open = open;
        if save {
            self.config.save();
        }
    }

    /// The "Your stats" page.
    fn stats_view(&mut self, ui: &mut egui::Ui) {
        let day = today();
        let st = &self.stats;
        let sum = |from: i64| -> f64 { st.days.iter().filter(|(d, _)| **d >= from).map(|(_, s)| s).sum() };
        let today_s = sum(day);
        let week_s = sum(day - 6);
        let all_s: f64 = st.days.values().sum();
        let week_videos: u32 = st.videos.iter().filter(|(d, _)| **d >= day - 6).map(|(_, n)| n).sum();
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.label(RichText::new("Your stats").size(22.0).color(tc().text).strong());
            });
            ui.label(RichText::new("  Counted by RustyTube on this computer, from when you start watching. Nothing is sent anywhere.").color(tc().sub));
            ui.add_space(12.0);
            // Big numbers
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                for (label, value) in [
                    ("Today", fmt_watch(today_s)),
                    ("Last 7 days", fmt_watch(week_s)),
                    ("All time", fmt_watch(all_s)),
                    ("Videos this week", week_videos.to_string()),
                ] {
                    egui::Frame::default().fill(tc().raised).corner_radius(rr(12)).inner_margin(Margin::symmetric(18, 12)).show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_min_width(150.0);
                            ui.label(RichText::new(label).size(13.0).color(tc().sub));
                            ui.label(RichText::new(value).size(22.0).strong().color(tc().text));
                        });
                    });
                    ui.add_space(6.0);
                }
            });
            ui.add_space(18.0);

            // Last 7 days, as bars
            ui.label(RichText::new("  Watch time, last 7 days").size(17.0).strong().color(tc().text));
            ui.add_space(6.0);
            let w = ui.available_width().min(760.0) - 12.0;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 200.0), Sense::hover());
            let rect = rect.translate(Vec2::new(12.0, 0.0));
            let p = ui.painter();
            let vals: Vec<(i64, f64)> = (0..7).map(|k| day - 6 + k).map(|d| (d, st.days.get(&d).copied().unwrap_or(0.0))).collect();
            let max = vals.iter().map(|v| v.1).fold(1800.0, f64::max); // at least half an hour tall
            let slot = rect.width() / 7.0;
            let base = rect.bottom() - 24.0;
            let top = rect.top() + 22.0;
            p.line_segment([egui::pos2(rect.left(), base), egui::pos2(rect.right(), base)], egui::Stroke::new(1.0_f32, tc().border));
            for (k, (d, v)) in vals.iter().enumerate() {
                let cx = rect.left() + slot * (k as f32 + 0.5);
                let h = ((v / max) as f32 * (base - top)).max(if *v > 0.0 { 3.0 } else { 0.0 });
                let bar = Rect::from_min_max(egui::pos2(cx - slot * 0.28, base - h), egui::pos2(cx + slot * 0.28, base));
                let col = if *d == day { tc().accent } else { tc().accent.gamma_multiply(0.55) };
                p.rect_filled(bar, rr4(6, 6, 0, 0), col);
                if *v > 0.0 {
                    p.text(egui::pos2(cx, bar.top() - 4.0), Align2::CENTER_BOTTOM, fmt_watch_short(*v), FontId::proportional(12.5), tc().text);
                }
                let label = if *d == day { "Today" } else { weekday(*d) };
                p.text(egui::pos2(cx, base + 6.0), Align2::CENTER_TOP, label, FontId::proportional(12.5), if *d == day { tc().text } else { tc().sub });
            }
            ui.add_space(18.0);

            // Doom scroll counter
            ui.label(RichText::new("  📱 Doom scroll counter").size(17.0).strong().color(tc().text));
            ui.add_space(6.0);
            let shorts_from = |from: i64| -> u32 { st.shorts.iter().filter(|(d, _)| **d >= from).map(|(_, n)| n).sum() };
            let (s_today, s_week, s_all) = (shorts_from(day), shorts_from(day - 6), shorts_from(i64::MIN));
            let secs_today = st.shorts_secs.get(&day).copied().unwrap_or(0.0);
            let secs_week: f64 = st.shorts_secs.iter().filter(|(d, _)| **d >= day - 6).map(|(_, s)| s).sum();
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                for (label, value) in [
                    ("Shorts today", s_today.to_string()),
                    ("This week", s_week.to_string()),
                    ("All time", s_all.to_string()),
                    ("Time on Shorts today", fmt_watch(secs_today)),
                ] {
                    egui::Frame::default().fill(tc().raised).corner_radius(rr(12)).inner_margin(Margin::symmetric(18, 12)).show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_min_width(150.0);
                            ui.label(RichText::new(label).size(13.0).color(tc().sub));
                            ui.label(RichText::new(value).size(22.0).strong().color(tc().text));
                        });
                    });
                    ui.add_space(6.0);
                }
            });
            ui.add_space(6.0);
            ui.label(RichText::new(format!("  {}", doom_line(s_today, s_all, secs_week))).color(tc().sub));
            ui.add_space(18.0);

            // Top channels
            ui.label(RichText::new("  Channels you watch the most").size(17.0).strong().color(tc().text));
            ui.add_space(6.0);
            let mut chans: Vec<(&String, &f64)> = st.channels.iter().collect();
            chans.sort_by(|a, b| b.1.total_cmp(a.1));
            if chans.is_empty() {
                ui.label(RichText::new("  Watch a few videos and your stats show up here.").color(tc().sub));
            }
            let top = chans.first().map_or(1.0, |c| *c.1).max(1.0);
            for (name, secs) in chans.into_iter().take(8) {
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.add_sized([200.0, 20.0], egui::Label::new(RichText::new(name.as_str()).color(tc().text)).truncate());
                    let (r, _) = ui.allocate_exact_size(Vec2::new(320.0, 14.0), Sense::hover());
                    let wbar = (r.width() * (*secs / top) as f32).max(3.0);
                    ui.painter().rect_filled(Rect::from_min_size(r.min, Vec2::new(wbar, r.height())), rr(4), tc().link);
                    ui.label(RichText::new(fmt_watch(*secs)).size(13.0).color(tc().sub));
                });
            }
            ui.add_space(20.0);
        });
    }

    /// Remember how far into the playing video you are (for "continue watching").
    fn remember_spot(&mut self) {
        if let (Some(p), Some(v)) = (self.player.as_ref(), self.now_playing.as_ref()) {
            if let (Some(t), Some(d)) = (p.get_f64("time-pos"), p.get_f64("duration")) {
                let live = self.media_cache.get(&v.id).is_some_and(|m| m.live);
                if !v.short && !live && d > 60.0 && t > 1.0 {
                    let spot = Spot { pos: if t > d - 25.0 { d } else { t }, dur: d, at: seconds_now() };
                    set_watched(&v.id, &spot);
                    self.positions.insert(v.id.clone(), spot);
                }
            }
        }
        save_positions(&mut self.positions);
    }

    /// Everything the player draws besides the video.
    fn extras(&self, pip: bool) -> Extras {
        let v = self.now_playing.as_ref();
        let id = v.map_or("", |v| v.id.as_str());
        let media = self.media_cache.get(id).cloned().unwrap_or_default();
        let sub = if self.config.subs.is_empty() { String::new() } else { pick_sub(&media.subs, &self.config.subs).map(|t| t.lang.clone()).unwrap_or_default() };
        Extras {
            segments: if self.config.sponsorblock_off { Vec::new() } else { self.segments.get(id).cloned().unwrap_or_default() },
            quality: self.config.quality,
            sub,
            sponsor: !self.config.sponsorblock_off,
            toast: self.toast.as_ref().map(|t| (t.text.clone(), t.button)),
            pip,
            local: v.is_some_and(|v| !v.file.is_empty()),
            ambient: !self.config.ambient_off,
            media,
            preview: self.preview,
            live_behind: self.live_behind,
            up_next: self.autoplay.as_ref().map(|(v, at)| {
                let now = self.egui_ctx.input(|i| i.time);
                (if v.title.is_empty() { "The next video".to_string() } else { v.title.clone() }, (at - now).max(0.0))
            }),
        }
    }

    /// Each frame while a video plays: subtitles, SponsorBlock skips, remembering where you are.
    fn player_tick(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if self.toast.as_ref().is_some_and(|t| now - t.at > 7.0) {
            self.toast = None;
        }
        let (Some(p), Some(v)) = (self.player.as_ref(), self.now_playing.clone()) else { return };
        if p.loaded != self.loaded_seen {
            self.loaded_seen = p.loaded;
            self.subs_for.clear();
        }
        let pos = p.get_f64("time-pos");
        let dur = p.get_f64("duration");
        let paused = p.get_flag("pause").unwrap_or(true);
        // Hidden test option: RUSTYTUBE_LIVE_REWIND=seconds goes that far back once the live stream has played 12 s.
        if let Some(b) = std::env::var("RUSTYTUBE_LIVE_REWIND").ok().and_then(|b| b.parse::<f64>().ok()) {
            if self.live_track.as_ref().is_some_and(|t| t.id == v.id && t.pos0.is_some() && now - t.wall > 12.0 && t.behind0 == 0.0) && !QUEUE_TEST_REWOUND.swap(true, Ordering::Relaxed) {
                self.player_act(PlayerAct::LiveSeek(b), ctx);
                return;
            }
        }
        if std::env::var_os("RUSTYTUBE_PROFILE").is_some() && self.live_behind.is_some() && (now * 2.0).fract() < 0.05 {
            eprintln!("PROFILE live t={now:.0} pos={pos:?} behind={:?}", self.live_behind);
        }
        // A live stream: keep track of how far behind live you are (pausing or rewinding puts you behind).
        if self.media_cache.get(&v.id).is_some_and(|m| m.live) {
            if self.live_track.as_ref().is_none_or(|t| t.id != v.id) {
                self.live_track = Some(LiveTrack { id: v.id.clone(), behind0: 0.0, wall: now, pos0: None, opts_set: false });
            }
            let t = self.live_track.as_mut().unwrap();
            if t.pos0.is_none() {
                if let Some(p0) = pos.filter(|p| *p > 0.0) {
                    t.pos0 = Some(p0);
                    t.wall = now;
                }
            }
            if t.opts_set && t.pos0.is_some() && now - t.wall > 3.0 {
                p.set("demuxer-lavf-o", ""); // only for that load
                t.opts_set = false;
            }
            let window = self.media_cache.get(&v.id).map(|m| m.live_window).filter(|w| *w > 0.0).unwrap_or(LIVE_WINDOW);
            self.live_behind = Some(match t.pos0 {
                Some(p0) => (t.behind0 + (now - t.wall) - (pos.unwrap_or(p0) - p0)).clamp(0.0, window),
                None => t.behind0,
            });
        } else {
            self.live_behind = None;
        }
        // Once this video plays, quietly get the next one in the queue ready.
        // Shorts: the next two, as soon as this one starts (you swipe on quickly).
        let (ready_after, ahead) = if v.short { (0.3, 2) } else { (2.0, 1) };
        if pos.is_some_and(|t| t > ready_after) && (self.queue_name.is_some() || v.short) && self.next_ready_for.as_deref() != Some(v.id.as_str()) {
            self.next_ready_for = Some(v.id.clone());
            let ids: Vec<String> = self.queue.iter().skip(self.queue_pos + 1).take(ahead).filter(|n| n.file.is_empty() && n.id != v.id).map(|n| n.id.clone()).collect();
            for id in ids {
                self.prefetch_stream(&id);
            }
        }
        if std::env::var_os("RUSTYTUBE_PROFILE").is_some() && pos.is_some_and(|t| t > 0.05) {
            let mut t0 = PLAY_T0.lock().unwrap();
            if let Some((id, at)) = t0.take_if(|(id, _)| *id == v.id) {
                eprintln!("PROFILE playing {id} after {:.2}s", at.elapsed().as_secs_f64());
            }
        }
        // Subtitles: turn on your usual language once the video and its info are ready.
        if self.loaded_seen > 0 && self.subs_for != v.id && v.file.is_empty() && pos.is_some() {
            if let Some(m) = self.media_cache.get(&v.id) {
                self.subs_for = v.id.clone();
                if let Some(t) = pick_sub(&m.subs, &self.config.subs).filter(|_| !self.config.subs.is_empty()) {
                    p.command(&["sub-add", &t.url, "select", &t.name, &t.lang]);
                }
            }
        }
        // SponsorBlock: jump over sponsor parts.
        if self.skip_for != v.id {
            self.skip_for = v.id.clone();
            self.skipped.clear();
        }
        if let (Some(t), false) = (pos, self.config.sponsorblock_off) {
            for (i, sg) in self.segments.get(&v.id).into_iter().flatten().enumerate() {
                if t >= sg.start && t < sg.end - 0.3 && !self.skipped.contains(&i) {
                    self.skipped.push(i);
                    p.command(&["seek", &format!("{:.2}", sg.end), "absolute"]);
                    self.toast = Some(Toast { text: format!("Skipped {}", segment_name(&sg.cat)), at: now, button: Some("Undo"), back_to: sg.start });
                    eprintln!("sponsorblock: skipped {} {:.0}-{:.0}", sg.cat, sg.start, sg.end);
                }
            }
        }
        // Your stats: count time spent watching.
        if !paused && pos.is_some() {
            let dt = (now - self.stats_tick).clamp(0.0, 2.5);
            if self.stats_tick > 0.0 && dt > 0.0 {
                *self.stats.days.entry(today()).or_insert(0.0) += dt;
                if v.short {
                    *self.stats.shorts_secs.entry(today()).or_insert(0.0) += dt;
                }
                if !v.channel.is_empty() {
                    *self.stats.channels.entry(v.channel.clone()).or_insert(0.0) += dt;
                }
            }
        }
        self.stats_tick = now;
        if !paused && now - self.pos_saved > 30.0 {
            self.pos_saved = now;
            save_positions(&mut self.positions);
            save_stats(&self.stats);
        }
        // Remember where you are every few seconds.
        if let (Some(t), Some(d)) = (pos, dur) {
            let live = self.media_cache.get(&v.id).is_some_and(|m| m.live);
            if !paused && !v.short && !live && d > 60.0 && now - self.pos_tick > 5.0 {
                self.pos_tick = now;
                let spot = Spot { pos: if t > d - 25.0 { d } else { t }, dur: d, at: seconds_now() };
                set_watched(&v.id, &spot);
                self.positions.insert(v.id.clone(), spot);
                if now - self.pos_saved > 30.0 {
                    self.pos_saved = now;
                    save_positions(&mut self.positions);
                    save_stats(&self.stats);
                }
            }
        }
        if !paused {
            ctx.request_repaint_after(Duration::from_millis(400));
        }
    }

    /// Turn picture-in-picture on or off: a small video-only window that stays on top.
    fn set_pip(&mut self, on: bool, ctx: &egui::Context) {
        use egui::ViewportCommand as V;
        if on == self.pip.is_some() {
            return;
        }
        if on {
            let Some(v) = &self.now_playing else { return };
            let size = if v.short { Vec2::new(270.0, 480.0) } else { Vec2::new(480.0, 270.0) };
            if self.fullscreen {
                self.fullscreen = false;
                ctx.send_viewport_cmd(V::Fullscreen(false));
            }
            let old = ctx.screen_rect().size(); // (Wayland doesn't tell apps their window position, but this works)
            let maxed = ctx.input(|i| i.viewport().maximized).unwrap_or(false);
            if maxed {
                ctx.send_viewport_cmd(V::Maximized(false));
            }
            self.pip = Some((old, maxed));
            ctx.send_viewport_cmd(V::MinInnerSize(Vec2::new(200.0, 112.0)));
            ctx.send_viewport_cmd(V::Decorations(false));
            ctx.send_viewport_cmd(V::WindowLevel(egui::WindowLevel::AlwaysOnTop));
            kde_keep_above(true, size);
            self.pip_resize = Some((size, ctx.input(|i| i.time) + 0.25));
        } else {
            let (old, maxed) = self.pip.take().unwrap_or((Vec2::new(1280.0, 800.0), false));
            ctx.send_viewport_cmd(V::Decorations(true));
            ctx.send_viewport_cmd(V::WindowLevel(egui::WindowLevel::Normal));
            ctx.send_viewport_cmd(V::MinInnerSize(Vec2::new(640.0, 420.0)));
            if maxed {
                ctx.send_viewport_cmd(V::Maximized(true));
            } else {
                self.pip_resize = Some((old, ctx.input(|i| i.time) + 0.25));
            }
            kde_keep_above(false, old);
        }
    }

    /// The picture-in-picture window's contents.
    fn pip_view(&mut self, ctx: &egui::Context, now: f64) {
        let extras = self.extras(true);
        let cover = match (&self.now_playing, self.playing_audio_only) {
            (Some(v), true) => {
                let base = format!("https://i.ytimg.com/vi/{}", v.id);
                self.thumbs.get_urls(format!("big:{}", v.id), vec![format!("{base}/maxresdefault.jpg"), format!("{base}/hqdefault.jpg")], 640, 360, now)
            }
            _ => None,
        };
        let Some(p) = self.player.as_mut() else { return };
        let mut act = None;
        egui::CentralPanel::default().frame(egui::Frame::default().fill(Color32::BLACK)).show(ctx, |ui| {
            let rect = ui.max_rect();
            act = player_view(ui, p, rect, cover, &extras);
            let hovered = ui.rect_contains_pointer(rect);
            // Top strip: drag it to move the window; button to go back.
            let strip = Rect::from_min_size(rect.min, Vec2::new(rect.width() - 44.0, 34.0));
            let drag = ui.interact(strip, egui::Id::new("pip_drag"), Sense::click_and_drag());
            if drag.drag_started() {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            if drag.double_clicked() {
                act = Some(PlayerAct::Pip);
            }
            if hovered {
                let bar = Rect::from_min_size(rect.min, Vec2::new(rect.width(), 34.0));
                ui.painter().rect_filled(bar, 0.0, Color32::from_black_alpha(150));
                ui.painter().text(bar.left_center() + Vec2::new(10.0, 0.0), Align2::LEFT_CENTER, "⠿  Drag to move", FontId::proportional(12.5), Color32::from_gray(220));
                let b = Rect::from_center_size(egui::pos2(rect.right() - 22.0, rect.top() + 17.0), Vec2::new(36.0, 28.0));
                let mut c = ui.new_child(egui::UiBuilder::new().max_rect(b));
                if c.put(b, egui::Button::new(RichText::new("◱").size(17.0).color(Color32::WHITE)).frame(false)).on_hover_text("Back to the full window (Esc)").clicked() {
                    act = Some(PlayerAct::Pip);
                }
                // Corner: drag to resize.
                let grip = Rect::from_min_size(rect.right_bottom() - Vec2::splat(16.0), Vec2::splat(16.0));
                let g = ui.interact(grip, egui::Id::new("pip_grip"), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeNwSe);
                if g.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(egui::viewport::ResizeDirection::SouthEast));
                }
                ui.painter().text(grip.center(), Align2::CENTER_CENTER, "↘", FontId::proportional(13.0), Color32::from_gray(200));
            }
        });
        if let Some(a) = act {
            self.player_act(a, ctx);
        }
    }

    /// Downloaded videos and music, to watch without internet.
    fn offline_view(&mut self, ui: &mut egui::Ui, now: f64, ctx: &egui::Context) {
        let mut videos: Vec<Video> = Vec::new();
        let mut music: Vec<Video> = Vec::new();
        for d in &self.downloads {
            if let DlState::Done(path) = &d.state {
                if !std::path::Path::new(path).exists() {
                    continue;
                }
                let v = Video { file: path.clone(), ..d.video.clone() };
                let list = if matches!(d.kind, DlKind::Audio) { &mut music } else { &mut videos };
                if !list.iter().any(|x| x.id == v.id) {
                    list.push(v);
                }
            }
        }
        // Hidden test option: RUSTYTUBE_PLAY_OFFLINE=1 plays the first downloaded video.
        if std::env::var_os("RUSTYTUBE_PLAY_OFFLINE").is_some() && self.now_playing.is_none() && self.pending_play.is_none() && !videos.is_empty() {
            self.play(&videos, 0);
            self.open_watch(videos[0].clone(), ctx);
        }
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.label(RichText::new("Watch offline").size(22.0).color(tc().text).strong());
            ui.add_space(16.0);
            if ui.selectable_label(!self.offline_music, format!(" 🎬 Videos ({}) ", videos.len())).clicked() {
                self.offline_music = false;
            }
            if ui.selectable_label(self.offline_music, format!(" 🎵 Music ({}) ", music.len())).clicked() {
                self.offline_music = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(12.0);
                let dir = download_dir(if self.offline_music { DlKind::Audio } else { DlKind::Video(0) });
                if ui.button(" 📂 Open folder ").clicked() {
                    let _ = std::fs::create_dir_all(&dir);
                    os::open(&dir);
                }
            });
        });
        ui.label(RichText::new("  Things you've downloaded play from your computer here, so they work without internet.").color(tc().sub));
        ui.add_space(10.0);
        let list = if self.offline_music { music } else { videos };
        if list.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("📁").size(40.0).color(tc().sub));
                ui.label(RichText::new("Nothing here yet").size(17.0).color(tc().text));
                ui.label(RichText::new("Use the ⬇ Download button under a video, and it shows up here.").color(tc().sub));
            });
            return;
        }
        match grid(ui, &list, &mut self.thumbs, now, false) {
            Some(GridClick::Video(i)) => {
                self.play(&list, i);
                self.open_watch(list[i].clone(), ctx);
            }
            Some(GridClick::Channel(i)) => {
                let v = list[i].clone();
                self.open_channel(&v.channel_url, &v.channel, ctx);
            }
            None => {}
        }
    }

    /// A video player holds a few hundred MB: close one that hasn't been used for 3 minutes.
    /// (Opening it again later takes about a third of a second.)
    fn free_idle_players(&mut self, ctx: &egui::Context) {
        // Hidden test option: RUSTYTUBE_IDLE_SECS=10 (instead of 3 minutes).
        let idle: f64 = std::env::var("RUSTYTUBE_IDLE_SECS").ok().and_then(|x| x.parse().ok()).unwrap_or(180.0);
        let now = ctx.input(|i| i.time);
        if self.hp.is_some() && self.hp_id.is_empty() {
            if self.hp_idle_at == 0.0 {
                self.hp_idle_at = now;
                ctx.request_repaint_after(Duration::from_secs_f64(idle + 1.0));
            } else if now - self.hp_idle_at > idle {
                if let Some(p) = self.hp.take() {
                    p.destroy();
                    plog("preview player closed (not used for 3 minutes)");
                }
                self.hp_idle_at = 0.0;
            }
        } else {
            self.hp_idle_at = 0.0;
        }
        let unused = self.now_playing.is_none() && self.pending_play.is_none() && self.pip.is_none() && !self.fullscreen;
        if self.player.is_some() && unused {
            if self.player_idle_at == 0.0 {
                self.player_idle_at = now;
                ctx.request_repaint_after(Duration::from_secs_f64(idle + 1.0));
            } else if now - self.player_idle_at > idle {
                *self.remote.lock().unwrap() = None; // the tray mustn't reach a player that's gone
                if let Some(p) = self.player.take() {
                    p.destroy();
                    plog("player closed (not used for 3 minutes)");
                }
                self.player_idle_at = 0.0;
            }
        } else {
            self.player_idle_at = 0.0;
        }
    }

    fn stop_playback(&mut self) {
        self.remember_spot();
        if let Some(p) = &self.player {
            p.command(&["stop"]);
        }
        self.now_playing = None;
    }

    /// Play in a separate mpv window (used by the "pop out" button, or if the built-in player fails).
    fn play_external(&mut self, list: &[Video], idx: usize, start: Option<f64>) {
        let v = list[idx].clone();
        let mut cmd = os::tool("mpv");
        cmd.args([
            "--hwdec=auto-safe", // let the GPU decode video (much less CPU)
            "--force-window=immediate",
            &format!("--ytdl-format={VIDEO_FORMAT}"),
            "--title=${media-title} — RustyTube",
        ]);
        if let Some(t) = start {
            cmd.arg(format!("--start={t:.1}"));
        }
        if let Some(f) = self.config.current().map(|a| a.cookie_file.clone()) {
            // Play as you (age-restricted videos work) and add it to your YouTube history.
            cmd.arg(format!("--ytdl-raw-options=cookies={f},mark-watched="));
        }
        if self.audio_only {
            cmd.arg("--no-video");
        }
        if v.short {
            cmd.arg("--loop-file=inf");
            cmd.args(list[idx..].iter().filter(|s| s.short).map(|s| s.url()));
        } else {
            cmd.arg(v.url());
        }
        cmd.stdout(Stdio::null()).stderr(Stdio::null()).stdin(Stdio::null());
        match cmd.spawn() {
            Ok(mut child) => {
                // Wait in the background so the finished process gets cleaned up.
                thread::spawn(move || child.wait());
            }
            Err(e) => self.status = format!("Could not start mpv: {e}"),
        }
    }

    /// Open the watch page for a video (and load its details, comments and like status).
    fn open_watch(&mut self, v: Video, ctx: &egui::Context) {
        if self.page != Page::Watch {
            self.prev_page = self.page;
        }
        self.page = Page::Watch;
        self.comment_text.clear();
        let id = v.id.clone();
        self.watch = Some(Watch { video: v, details: None, comments: None, more_loading: false, liked: None, like_busy: false, subscribed: None, sub_busy: false, sub_confirm: false, show_more: false, up_next: None, comments_new: false, dislikes: None });
        let (tx, c) = (self.tx.clone(), ctx.clone());
        let vid = id.clone();
        thread::spawn(move || {
            let _ = tx.send(Msg::Details(vid.clone(), fetch_details(&vid)));
            c.request_repaint();
        });
        let cookies = self.config.current().map(|a| a.cookie_file.clone());
        let (tx, c) = (self.tx.clone(), ctx.clone());
        let (vid, ck) = (id.clone(), cookies.clone());
        thread::spawn(move || {
            let _ = tx.send(Msg::Comments(vid.clone(), fetch_comments(ck, &vid, None), false));
            c.request_repaint();
        });
        if !self.config.dislikes_off {
            let (tx, c, vid) = (self.tx.clone(), ctx.clone(), id.clone());
            thread::spawn(move || {
                let _ = tx.send(Msg::Dislikes(vid.clone(), fetch_dislikes(&vid)));
                c.request_repaint();
            });
        }
        if let Some(file) = cookies {
            let (tx, c) = (self.tx.clone(), ctx.clone());
            thread::spawn(move || {
                let r = run_helper(Some(&file), "status", &id, "", None).map(|v| {
                    let sub = if v["can_subscribe"].as_bool() == Some(true) { v["subscribed"].as_bool() } else { None };
                    (v["liked"].as_bool() == Some(true), sub)
                });
                let _ = tx.send(Msg::LikeStatus(id, r));
                c.request_repaint();
            });
        }
    }

    fn set_like(&mut self, like: bool, ctx: &egui::Context) {
        let (Some(a), Some(w)) = (self.config.current().cloned(), self.watch.as_mut()) else { return };
        w.like_busy = true;
        let id = w.video.id.clone();
        let (tx, c) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let r = run_helper(Some(&a.cookie_file), if like { "like" } else { "unlike" }, &id, "", None)
                .map(|v| v["liked"].as_bool().unwrap_or(like));
            let _ = tx.send(Msg::Liked(id, r));
            c.request_repaint();
        });
    }

    /// Switch to a theme (blends smoothly over a third of a second).
    fn set_theme(&mut self, name: &str, now: f64) {
        CLASSIC.with(|c| c.set(name == "Classic YouTube"));
        self.pal_from = tc();
        self.pal_to = theme_palette(name);
        self.pal_switch = now;
        self.anim_from = self.anim;
        self.anim = theme_anim(name);
        self.look_want = usertheme::look_of(name);
        self.config.theme = name.to_string();
        if self.pal_to.light {
            self.config.last_light = name.to_string();
        } else {
            self.config.last_dark = name.to_string();
        }
        self.config.save();
    }

    /// Put a theme's corners, size, title colour, logo and background picture on screen.
    fn apply_look(&mut self, ctx: &egui::Context) {
        let (old, new) = (&self.look, self.look_want.clone());
        CORNERS.with(|c| c.set(new.corners));
        TITLES.with(|t| t.set(new.titles));
        if old.logo.image_key() != new.logo.image_key() {
            self.logo = LogoTex::with(ctx, &new.logo);
        }
        if (old.size - new.size).abs() > 0.001 {
            ctx.set_zoom_factor(new.size);
        }
        let want_pic = if let usertheme::BgLook::Picture(p, ..) = &new.bg { Some(p.clone()) } else { None };
        if want_pic.as_ref() != self.bg_picture.as_ref().map(|b| &b.0) {
            self.bg_picture = want_pic.and_then(|p| load_picture(ctx, &p, "theme-background").map(|t| (p, t)));
        }
        self.look = new;
        setup_style(ctx, &tc()); // button corners
        ctx.request_repaint();
    }

    /// The ☀/🌙 button: swap between your last light and last dark theme.
    fn toggle_light(&mut self, now: f64) {
        let to = if self.pal_to.light {
            if self.config.last_dark.is_empty() { "Dark".to_string() } else { self.config.last_dark.clone() }
        } else if self.config.last_light.is_empty() {
            "Light".to_string()
        } else {
            self.config.last_light.clone()
        };
        self.set_theme(&to, now);
    }

    /// The theme picker window.
    fn themes_window(&mut self, ctx: &egui::Context, now: f64) {
        let mut open = self.themes_open;
        let mut pick: Option<String> = None;
        let mut act: Option<ThemeAct> = None;
        let current = if self.config.theme.is_empty() { "Dark".to_string() } else { self.config.theme.clone() };
        // Download the Community themes the first time the picker opens.
        if self.community.is_none() && !self.community_loading && std::env::var_os("RUSTYTUBE_MUTE").map_or(true, |_| std::env::var_os("RUSTYTUBE_COMMUNITY").is_some()) {
            act = Some(ThemeAct::Refresh);
        }
        let customs = usertheme::all();
        let (community, community_loading) = (self.community.clone(), self.community_loading);
        let confirm_delete = self.theme_confirm_delete.clone();
        egui::Window::new(RichText::new("🎨  Themes").size(18.0).color(tc().text))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(egui::Frame::window(&ctx.style()).fill(tc().window).inner_margin(Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(4.0 * 150.0 + 3.0 * 14.0 + 16.0);
                egui::ScrollArea::vertical().max_height(ctx.screen_rect().height() * 0.75).show(ui, |ui| {
                    ui.set_width(4.0 * 150.0 + 3.0 * 14.0);
                    for (group, title, note) in [
                        (ThemeGroup::Basic, "Basic", ""),
                        (ThemeGroup::Linux, "Linux", "Colour schemes from popular Linux desktops and distros."),
                        (ThemeGroup::Animated, "Animated  ✨", "Moving backgrounds. They use a little CPU, and pause while RustyTube isn't the active window."),
                        (ThemeGroup::Retro, "Retro", "The look of YouTube's early years: square corners, blue titles, grey and white."),
                    ] {
                        ui.add_space(6.0);
                        ui.label(RichText::new(title).size(16.0).strong().color(tc().text));
                        if !note.is_empty() {
                            ui.label(RichText::new(note).size(12.5).color(tc().sub));
                        }
                        ui.add_space(6.0);
                        let items: Vec<&ThemeInfo> = THEMES.iter().filter(|t| t.group == group).collect();
                        for row in items.chunks(4) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 14.0;
                                for th in row {
                                    ui.vertical(|ui| {
                                        ui.set_width(150.0);
                                        ui.spacing_mut().item_spacing.y = 4.0;
                                        if theme_swatch(ui, th.name, th.name == current, now).clicked() {
                                            pick = Some(th.name.to_string());
                                        }
                                        let color = if th.name == current { tc().accent } else { tc().text };
                                        ui.label(RichText::new(th.name).size(13.0).color(color));
                                    });
                                }
                            });
                            ui.add_space(10.0);
                        }
                        ui.add_space(6.0);
                    }
                    // ----- Your themes -----
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Your themes").size(16.0).strong().color(tc().text));
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("📂 Themes folder").on_hover_text("Where your themes are saved. Put theme files (.json) you got from someone here.").clicked() {
                                act = Some(ThemeAct::OpenFolder);
                            }
                        });
                    });
                    ui.label(RichText::new("Make your own in the theme creator, then share it so everyone can use it.").size(12.5).color(tc().sub));
                    ui.add_space(6.0);
                    let mine: Vec<&usertheme::CustomTheme> = customs.iter().filter(|t| !t.community()).collect();
                    let mut tiles: Vec<Option<&usertheme::CustomTheme>> = vec![None]; // None = the "Create" tile
                    tiles.extend(mine.iter().map(|t| Some(*t)));
                    for row in tiles.chunks(4) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 14.0;
                            for t in row {
                                ui.vertical(|ui| {
                                    ui.set_width(150.0);
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    match t {
                                        None => {
                                            let b = egui::Button::new(RichText::new("+\nCreate a theme").size(16.0).color(tc().text))
                                                .min_size(Vec2::new(150.0, 84.0))
                                                .corner_radius(rr(10))
                                                .stroke(egui::Stroke::new(1.5_f32, tc().accent));
                                            if ui.add(b).clicked() {
                                                act = Some(ThemeAct::Create);
                                            }
                                        }
                                        Some(t) => {
                                            if theme_swatch(ui, &t.id, t.id == current, now).on_hover_text(&t.file.description).clicked() {
                                                pick = Some(t.id.clone());
                                            }
                                            let color = if t.id == current { tc().accent } else { tc().text };
                                            ui.label(RichText::new(&t.file.name).size(13.0).color(color));
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                if confirm_delete.as_deref() == Some(t.id.as_str()) {
                                                    ui.label(RichText::new("Delete?").size(12.0).color(tc().error));
                                                    if ui.small_button("Yes").clicked() {
                                                        act = Some(ThemeAct::Delete(t.id.clone()));
                                                    }
                                                    if ui.small_button("No").clicked() {
                                                        act = Some(ThemeAct::CancelDelete);
                                                    }
                                                } else {
                                                    if ui.small_button("✏ Edit").clicked() {
                                                        act = Some(ThemeAct::Edit(t.id.clone()));
                                                    }
                                                    if ui.small_button("🌐 Share").on_hover_text("Send it to RustyTube's GitHub so everyone can use it").clicked() {
                                                        act = Some(ThemeAct::Share(t.id.clone()));
                                                    }
                                                    if ui.small_button("🗑").on_hover_text("Delete").clicked() {
                                                        act = Some(ThemeAct::AskDelete(t.id.clone()));
                                                    }
                                                }
                                            });
                                        }
                                    }
                                });
                            }
                        });
                        ui.add_space(10.0);
                    }
                    // ----- Community -----
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Community  🌐").size(16.0).strong().color(tc().text));
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if community_loading {
                                ui.spinner();
                            } else if ui.small_button("⟳ Refresh").clicked() {
                                act = Some(ThemeAct::Refresh);
                            }
                        });
                    });
                    let shared: Vec<&usertheme::CustomTheme> = customs.iter().filter(|t| t.community()).collect();
                    let note = match &community {
                        _ if community_loading && shared.is_empty() => "Getting themes from GitHub…".to_string(),
                        Some(Err(e)) if shared.is_empty() => e.clone(),
                        Some(Err(e)) => format!("{e} Showing the ones you already have."),
                        _ if shared.is_empty() => "No Community themes yet. Make one and press Share to be the first!".to_string(),
                        _ => "Themes made by RustyTube users. Make one and press Share to add yours.".to_string(),
                    };
                    ui.label(RichText::new(note).size(12.5).color(tc().sub));
                    ui.add_space(6.0);
                    for row in shared.chunks(4) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 14.0;
                            for t in row {
                                ui.vertical(|ui| {
                                    ui.set_width(150.0);
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    if theme_swatch(ui, &t.id, t.id == current, now).on_hover_text(&t.file.description).clicked() {
                                        pick = Some(t.id.clone());
                                    }
                                    let color = if t.id == current { tc().accent } else { tc().text };
                                    ui.label(RichText::new(&t.file.name).size(13.0).color(color));
                                    if !t.file.author.is_empty() {
                                        ui.label(RichText::new(format!("by {}", t.file.author)).size(11.5).color(tc().sub));
                                    }
                                });
                            }
                        });
                        ui.add_space(10.0);
                    }
                    // Hidden test option: RUSTYTUBE_THEMES=end scrolls down to these parts.
                    if std::env::var("RUSTYTUBE_THEMES").as_deref() == Ok("end") && now < 12.0 {
                        ui.scroll_to_cursor(Some(Align::BOTTOM));
                    }
                });
            });
        self.themes_open = open;
        if let Some(name) = pick {
            self.set_theme(&name, now);
        }
        match act {
            None => {}
            Some(ThemeAct::Create) => self.theme_editor = Some(ThemeEditor::new(None, &current)),
            Some(ThemeAct::Edit(id)) => self.theme_editor = usertheme::get(&id).map(|t| ThemeEditor::new(Some(t), &current)),
            Some(ThemeAct::Share(id)) => {
                if let Some(t) = usertheme::get(&id) {
                    let how = start_sharing(&t);
                    let mut ed = ThemeEditor::new(Some(t), &current);
                    match how {
                        Ok(h) => ed.share = Some(h),
                        Err(e) => ed.message = Some(format!("Couldn't get it ready to share: {e}")),
                    }
                    self.theme_editor = Some(ed);
                }
            }
            Some(ThemeAct::AskDelete(id)) => self.theme_confirm_delete = Some(id),
            Some(ThemeAct::CancelDelete) => self.theme_confirm_delete = None,
            Some(ThemeAct::Delete(id)) => {
                self.theme_confirm_delete = None;
                usertheme::delete(&id);
                if id == current {
                    self.set_theme("Dark", now);
                }
            }
            Some(ThemeAct::OpenFolder) => {
                let d = usertheme::user_dir();
                let _ = std::fs::create_dir_all(&d);
                os::open(d);
            }
            Some(ThemeAct::Refresh) => {
                self.community_loading = true;
                let (tx, c) = (self.tx.clone(), ctx.clone());
                thread::spawn(move || {
                    let _ = tx.send(Msg::CommunityThemes(usertheme::fetch_community()));
                    c.request_repaint();
                });
            }
        }
    }

    /// The theme creator: a window beside the app, which shows your theme on the whole app as you make it.
    fn theme_editor_window(&mut self, ctx: &egui::Context, now: f64) {
        let tx = self.tx.clone();
        let Some(ed) = self.theme_editor.as_mut() else { return };
        let mut open = true;
        let mut act: Option<EditorAct> = None;
        // A picture dropped onto the window goes to the Logo or Background tab you're on.
        if let Some(p) = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone())) {
            match ed.tab {
                EditorTab::Logo => act = Some(EditorAct::Use("logo", p)),
                EditorTab::Background => act = Some(EditorAct::Use("background", p)),
                _ => ed.message = Some("To use a picture, first open the Logo or Background tab, then drop it.".into()),
            }
        }
        let base = {
            let mut f = ed.file.clone();
            f.set_six(&ed.six);
            f.more_colors = Default::default();
            f.palette()
        };
        let solid = |c: Color32| Color32::from_rgb(c.r(), c.g(), c.b());
        // A colour button with an outline (so a colour close to the window's own still shows).
        let color_button = |ui: &mut egui::Ui, c: &mut Color32| {
            let r = ui.color_edit_button_srgba(c);
            ui.painter().rect_stroke(r.rect, rr(2), egui::Stroke::new(1.0_f32, tc().sub), egui::StrokeKind::Outside);
            r
        };
        // An optional colour stored as "#rrggbb" or "" (automatic).
        let optional_color = |ui: &mut egui::Ui, value: &mut String, auto: Color32| {
            let mut is_auto = value.is_empty();
            if ui.checkbox(&mut is_auto, "Auto").on_hover_text("Worked out from your main colours").changed() {
                *value = if is_auto { String::new() } else { usertheme::hex(auto) };
            }
            let mut c = usertheme::parse_hex(value).unwrap_or(auto);
            if is_auto {
                ui.add_enabled_ui(false, |ui| color_button(ui, &mut c));
            } else if color_button(ui, &mut c).changed() {
                *value = usertheme::hex(c);
            }
        };
        let note = |ui: &mut egui::Ui, t: &str| {
            ui.label(RichText::new(t).size(12.5).color(tc().sub));
        };
        egui::Window::new(RichText::new("🎨  Theme creator").size(18.0).color(tc().text))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::RIGHT_TOP, Vec2::new(-24.0, 64.0))
            .frame(egui::Frame::window(&ctx.style()).fill(tc().window).inner_margin(Margin::same(16)))
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.spacing_mut().item_spacing.y = 7.0;
                // Slider tracks, checkboxes and radio buttons that stand out from the window.
                ui.spacing_mut().slider_width = 190.0;
                ui.visuals_mut().widgets.inactive.bg_fill = mix(tc().window, tc().text, 0.22);
                ui.visuals_mut().widgets.hovered.bg_fill = mix(tc().window, tc().text, 0.32);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (t, label) in [
                        (EditorTab::Colors, "Colours"),
                        (EditorTab::Background, "Background"),
                        (EditorTab::Logo, "Logo"),
                        (EditorTab::Shape, "Shape & size"),
                        (EditorTab::Details, "Name"),
                    ] {
                        if ui.selectable_label(ed.tab == t, label).clicked() {
                            ed.tab = t;
                        }
                    }
                });
                ui.separator();
                let max_h = (ctx.screen_rect().height() - 300.0).max(220.0);
                egui::ScrollArea::vertical().max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
                    ui.set_width(426.0);
                    match ed.tab {
                        EditorTab::Colors => {
                            note(ui, "RustyTube changes as you pick colours, so you can see how it looks.");
                            for (i, (name, about)) in usertheme::COLOR_NAMES.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    color_button(ui, &mut ed.six[i]);
                                    ui.label(RichText::new(*name).color(tc().text));
                                    ui.label(RichText::new(*about).size(12.0).color(tc().sub));
                                });
                            }
                            let [bg, surface, text, sub, ..] = ed.six;
                            let (c1, c2) = (usertheme::contrast(text, bg).min(usertheme::contrast(text, surface)), usertheme::contrast(sub, bg));
                            let mark = |v: f32, need: f32| if v >= need { "✔" } else { "✖" };
                            note(ui, &format!("Readability: text {} {c1:.1}  ·  grey text {} {c2:.1}   (higher is easier to read)", mark(c1, 4.5), mark(c2, 3.0)));
                            ui.add_space(4.0);
                            egui::CollapsingHeader::new(RichText::new("More colours").color(tc().text)).id_salt("more_colors").show(ui, |ui| {
                                let autos = [solid(base.window), solid(base.hover), solid(base.border), solid(base.field), base.error, ed.six[2]];
                                for (i, (name, about, value)) in ed.file.more_colors.fields_mut().into_iter().enumerate() {
                                    ui.horizontal(|ui| {
                                        optional_color(ui, value, autos[i]);
                                        ui.label(RichText::new(name).color(tc().text));
                                        ui.label(RichText::new(about).size(12.0).color(tc().sub));
                                    });
                                }
                            });
                        }
                        EditorTab::Background => {
                            let mut kind = ed.file.bg_kind().to_string();
                            ui.horizontal_wrapped(|ui| {
                                for (k, label) in [("solid", "Plain colour"), ("gradient", "Gradient"), ("animation", "Moving ✨"), ("picture", "Picture 🖼")] {
                                    ui.radio_value(&mut kind, k.to_string(), label);
                                }
                            });
                            if kind != ed.file.bg_kind() {
                                if kind == "animation" && ed.file.animation.is_empty() {
                                    ed.file.animation = "Aurora".into();
                                }
                                if kind == "gradient" && ed.file.background.top.is_empty() {
                                    ed.file.background.top = usertheme::hex(mix(ed.six[0], ed.six[4], 0.25));
                                    ed.file.background.bottom = usertheme::hex(ed.six[0]);
                                }
                                ed.file.background.kind = kind.clone();
                            }
                            ui.add_space(4.0);
                            match kind.as_str() {
                                "gradient" => {
                                    for (label, value, fallback) in [("Top", &mut ed.file.background.top, ed.six[0]), ("Bottom", &mut ed.file.background.bottom, ed.six[1])] {
                                        ui.horizontal(|ui| {
                                            let mut c = usertheme::parse_hex(value).unwrap_or(fallback);
                                            if color_button(ui, &mut c).changed() {
                                                *value = usertheme::hex(c);
                                            }
                                            ui.label(RichText::new(label).color(tc().text));
                                        });
                                    }
                                }
                                "animation" => {
                                    ui.horizontal(|ui| {
                                        ui.label("Moving background");
                                        egui::ComboBox::from_id_salt("theme_anim").selected_text(ed.file.animation.clone()).width(220.0).show_ui(ui, |ui| {
                                            for a in usertheme::animation_names() {
                                                ui.selectable_value(&mut ed.file.animation, a.to_string(), a);
                                            }
                                        });
                                    });
                                    note(ui, "Moving backgrounds are dark, so they need the Dark style (Name tab). They pause while RustyTube isn't the active window.");
                                }
                                "picture" => {
                                    ui.horizontal(|ui| {
                                        if ed.picking == Some("background") {
                                            ui.spinner();
                                            ui.label("Getting the picture ready…");
                                        } else {
                                            if ui.button(if ed.file.background.image.is_empty() { "🖼  Choose a picture…" } else { "🖼  Choose another picture…" }).clicked() {
                                                act = Some(EditorAct::Pick("background"));
                                            }
                                            if !ed.file.background.image.is_empty() {
                                                ui.label(RichText::new("✔ Picture chosen").color(tc().text));
                                            }
                                        }
                                    });
                                    note(ui, "Or drop a picture onto this window. It's shrunk to at most 1920×1080, which keeps it small to share.");
                                    let label = if ed.file.is_light() { "Lighten the picture" } else { "Darken the picture" };
                                    ui.add(egui::Slider::new(&mut ed.file.background.dim, 0.2..=0.9).text(label).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                                    note(ui, "More keeps text easy to read; less shows more of the picture.");
                                }
                                _ => note(ui, "The Background colour from the Colours tab fills the page."),
                            }
                            if kind != "solid" {
                                ui.add_space(4.0);
                                let mut see = 1.0 - ed.file.background.panels;
                                if ui.add(egui::Slider::new(&mut see, 0.0..=0.8).text("See-through side and top bars").custom_formatter(|v, _| format!("{:.0}%", v * 100.0))).changed() {
                                    ed.file.background.panels = ((1.0 - see) * 100.0).round() / 100.0;
                                }
                            }
                        }
                        EditorTab::Logo => {
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut ed.logo_picture, false, "RustyTube gear");
                                ui.radio_value(&mut ed.logo_picture, true, "My own picture 🖼");
                            });
                            if ed.logo_picture {
                                ui.horizontal(|ui| {
                                    if ed.picking == Some("logo") {
                                        ui.spinner();
                                        ui.label("Getting the picture ready…");
                                    } else {
                                        if ui.button(if ed.file.logo.image.is_empty() { "🖼  Choose a picture…" } else { "🖼  Choose another picture…" }).clicked() {
                                            act = Some(EditorAct::Pick("logo"));
                                        }
                                        if !ed.file.logo.image.is_empty() {
                                            ui.label(RichText::new("✔ Picture chosen").color(tc().text));
                                        }
                                    }
                                });
                                note(ui, "Or drop a picture onto this window. A square picture works best; it's cut to a square and shrunk to 256×256.");
                            } else {
                                if !ed.file.logo.image.is_empty() {
                                    ed.file.logo.image.clear();
                                }
                                let d = usertheme::LogoLook::default();
                                let l = &mut ed.file.logo;
                                for (label, value, auto) in [
                                    ("Gear (top)", &mut l.gear, d.gear),
                                    ("Gear (bottom)", &mut l.gear2, d.gear2),
                                    ("Middle", &mut l.center, d.center),
                                    ("Play button", &mut l.play, d.play),
                                ] {
                                    ui.horizontal(|ui| {
                                        let mut c = usertheme::parse_hex(value).unwrap_or(auto);
                                        if color_button(ui, &mut c).changed() {
                                            *value = usertheme::hex(c);
                                        }
                                        ui.label(RichText::new(label).color(tc().text));
                                    });
                                }
                                ui.horizontal(|ui| {
                                    if ui.small_button("Use my accent colour").clicked() {
                                        (l.gear, l.gear2) = (usertheme::hex(ed.six[4]), usertheme::hex(mix(ed.six[4], Color32::BLACK, 0.25)));
                                    }
                                    if ui.small_button("RustyTube's colours").clicked() {
                                        (l.gear, l.gear2, l.center, l.play) = (String::new(), String::new(), String::new(), String::new());
                                    }
                                });
                            }
                            ui.checkbox(&mut ed.file.logo.spin, "Spin the logo while something loads");
                            ui.add_space(6.0);
                            ui.label(RichText::new("Words beside the logo").strong().color(tc().text));
                            let l = &mut ed.file.logo;
                            for (hint, word, color, auto) in [("Rusty", &mut l.word1, &mut l.word1_color, ed.six[2]), ("Tube", &mut l.word2, &mut l.word2_color, ed.six[4])] {
                                ui.horizontal(|ui| {
                                    ui.add(egui::TextEdit::singleline(word).hint_text(hint).char_limit(16).desired_width(150.0));
                                    optional_color(ui, color, auto);
                                });
                            }
                            note(ui, "Leave them empty for \"RustyTube\". They can't say YouTube or Google.");
                        }
                        EditorTab::Shape => {
                            ui.add(egui::Slider::new(&mut ed.file.corners, 0.0..=2.0).text("Rounded corners").custom_formatter(|v, _| match v {
                                v if v < 0.05 => "Square".into(),
                                v => format!("{:.0}%", v * 100.0),
                            }));
                            note(ui, "0 = square corners, 100% = RustyTube's normal, 200% = very round.");
                            ui.add_space(6.0);
                            let r = ui.add(egui::Slider::new(&mut ed.size, 0.85..=1.3).text("Size of everything").custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                            if !r.dragged() && (ed.size - ed.file.size).abs() > 0.001 {
                                ed.file.size = (ed.size * 100.0).round() / 100.0; // used once you let go of the slider
                            }
                            note(ui, "Makes text, buttons and pictures bigger or smaller, for easier reading or to fit more on screen.");
                        }
                        EditorTab::Details => {
                            egui::Grid::new("theme_meta").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                                ui.label("Name");
                                ui.add(egui::TextEdit::singleline(&mut ed.file.name).hint_text("Cherry Blossom").char_limit(40).desired_width(280.0));
                                ui.end_row();
                                ui.label("Made by");
                                ui.add(egui::TextEdit::singleline(&mut ed.file.author).hint_text("Your nickname (optional)").char_limit(40).desired_width(280.0));
                                ui.end_row();
                                ui.label("About");
                                ui.add(egui::TextEdit::singleline(&mut ed.file.description).hint_text("A few words (optional)").char_limit(200).desired_width(280.0));
                                ui.end_row();
                                ui.label("Style");
                                ui.horizontal(|ui| {
                                    ui.radio_value(&mut ed.file.style, "dark".to_string(), "Dark");
                                    ui.radio_value(&mut ed.file.style, "light".to_string(), "Light");
                                });
                                ui.end_row();
                                ui.label("Start from");
                                egui::ComboBox::from_id_salt("theme_from").selected_text("Copy another theme…").width(270.0).show_ui(ui, |ui| {
                                    for t in THEMES.iter().filter(|t| t.name != "Follow system (KDE)") {
                                        if ui.selectable_label(false, t.name).clicked() {
                                            act = Some(EditorAct::StartFrom(t.name.to_string()));
                                        }
                                    }
                                    for t in usertheme::all() {
                                        if ui.selectable_label(false, &t.file.name).clicked() {
                                            act = Some(EditorAct::StartFrom(t.id.clone()));
                                        }
                                    }
                                });
                                ui.end_row();
                            });
                            note(ui, "Dark and Light decide how menus and checkboxes look. Start from copies everything from another theme (except the name).");
                        }
                    }
                });
                ui.separator();
                ed.file.set_six(&ed.six);
                let problems = ed.file.problems();
                for p in &problems {
                    ui.label(RichText::new(format!("⚠ {p}")).size(12.5).color(tc().error));
                }
                if let Some(m) = &ed.message {
                    ui.label(RichText::new(m).size(12.5).color(tc().error));
                }
                ui.horizontal(|ui| {
                    let ok = problems.is_empty() && ed.picking.is_none();
                    if ui.add_enabled(ok, egui::Button::new("💾 Save")).clicked() {
                        act = Some(EditorAct::Save(false));
                    }
                    if ui.add_enabled(ok, egui::Button::new("🌐 Save and share…")).on_hover_text("Send it to RustyTube's GitHub so everyone can use it").clicked() {
                        act = Some(EditorAct::Save(true));
                    }
                    if ui.button("Cancel").clicked() {
                        act = Some(EditorAct::Cancel);
                    }
                });
                if let Some(how) = &ed.share {
                    ui.separator();
                    ui.label(RichText::new("Sharing on GitHub").strong().color(tc().text));
                    note(ui, how);
                }
            });
        if !open {
            act = Some(EditorAct::Cancel);
        }
        // Show the theme on the whole app while editing.
        let (p, anim, look) = (ed.file.palette(), ed.file.anim(), ed.file.look(&usertheme::drafts_dir()));
        if p != self.pal_to || anim != self.anim || look != self.look_want {
            CLASSIC.with(|c| c.set(false));
            (self.pal_from, self.pal_to, self.anim, self.anim_from) = (p, p, anim, anim);
            self.look_want = look;
            ctx.request_repaint();
        }
        match act {
            None => {}
            Some(EditorAct::Pick(kind)) => {
                ed.picking = Some(kind);
                let c = ctx.clone();
                thread::spawn(move || {
                    let r = os::pick_picture().map(|p| usertheme::prepare_picture(&p, kind));
                    let _ = tx.send(Msg::ThemePicture(kind, r));
                    c.request_repaint();
                });
            }
            Some(EditorAct::Use(kind, path)) => {
                ed.picking = Some(kind);
                let c = ctx.clone();
                thread::spawn(move || {
                    let _ = tx.send(Msg::ThemePicture(kind, Some(usertheme::prepare_picture(&path, kind))));
                    c.request_repaint();
                });
            }
            Some(EditorAct::StartFrom(name)) => {
                let keep = (ed.file.name.clone(), ed.file.author.clone(), ed.file.description.clone());
                let mut f = match usertheme::get(&name) {
                    Some(t) => usertheme::to_draft(&t),
                    None => {
                        let mut f = usertheme::ThemeFile::blank();
                        let t = THEMES.iter().find(|t| t.name == name);
                        f.style = if theme_palette(&name).light { "light" } else { "dark" }.into();
                        if t.is_some_and(|t| t.group == ThemeGroup::Animated) {
                            f.background.kind = "animation".into();
                            f.animation = name.clone();
                        }
                        if name == "Classic YouTube" {
                            f.corners = 0.2;
                            f.more_colors.titles = usertheme::hex(theme_palette(&name).link);
                        }
                        f.set_six(&ThemeEditor::colors_of(&name));
                        f
                    }
                };
                f.normalize();
                (f.name, f.author, f.description) = keep;
                ed.six = f.six().unwrap_or(ed.six);
                (ed.logo_picture, ed.size) = (!f.logo.image.is_empty(), f.size);
                ed.file = f;
            }
            Some(EditorAct::Cancel) => {
                let back = ed.before.clone();
                self.theme_editor = None;
                self.set_theme(&back, now);
            }
            Some(EditorAct::Save(share)) => {
                if !ed.logo_picture {
                    ed.file.logo.image.clear();
                }
                match usertheme::save(&ed.file, ed.path.as_deref(), &usertheme::drafts_dir()) {
                    Ok(id) => {
                        let saved = usertheme::get(&id);
                        ed.path = saved.as_ref().map(|t| t.path.clone());
                        ed.before = id.clone();
                        ed.message = None;
                        if share {
                            match saved.as_ref().map(start_sharing) {
                                Some(Ok(how)) => ed.share = Some(how),
                                Some(Err(e)) => ed.message = Some(format!("Saved, but couldn't get it ready to share: {e}")),
                                None => {}
                            }
                        } else {
                            self.theme_editor = None;
                        }
                        self.set_theme(&id, now);
                    }
                    Err(e) => ed.message = Some(format!("Couldn't save: {e}")),
                }
            }
        }
    }

    /// Open a playlist's page.
    fn open_playlist(&mut self, id: &str, title: &str, ctx: &egui::Context) {
        let back = if self.page == Page::Playlist { self.playlist.as_ref().map_or(Page::Home, |p| p.back) } else { self.page };
        self.page = Page::Playlist;
        if self.playlist.as_ref().is_some_and(|p| p.id == id && p.feed.error.is_none()) {
            return; // already open
        }
        self.playlist = Some(PlaylistView {
            id: id.to_string(),
            title: title.to_string(),
            info: None,
            feed: Feed { loading: true, ..Default::default() },
            show_about: false,
            back,
        });
        let (tx, ctx, id) = (self.tx.clone(), ctx.clone(), id.to_string());
        thread::spawn(move || {
            let r = fetch_playlist(&id);
            let _ = tx.send(Msg::PlaylistLoaded(id, r));
            ctx.request_repaint();
        });
    }

    /// The playlist page: title, owner, Play all / Shuffle and its videos.
    fn playlist_view(&mut self, ui: &mut egui::Ui, now: f64, ctx: &egui::Context) {
        enum Act {
            Back,
            Refresh,
            PlayAll(bool),
            Open(usize),
            Channel(String, String),
            DownloadAll(DlKind),
        }
        let mut act = None;
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            act = Some(Act::Back);
        }
        let thumbs = &mut self.thumbs;
        let Some(p) = self.playlist.as_mut() else {
            self.page = Page::Home;
            return;
        };
        ui.horizontal(|ui| {
            if ui.button(" ⬅ Back ").clicked() {
                act = Some(Act::Back);
            }
            if ui.button(" ⟳ Refresh ").clicked() {
                act = Some(Act::Refresh);
            }
        });
        ui.add_space(8.0);
        let title = p.info.as_ref().map(|i| i.title.clone()).filter(|t| !t.is_empty()).unwrap_or(p.title.clone());
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.label(RichText::new(format!("☰  {title}")).size(24.0).color(tc().text).strong());
        });
        if let Some(info) = p.info.clone() {
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                if !info.owner.is_empty() {
                    let r = ui.add(egui::Label::new(RichText::new(&info.owner).size(14.0).color(tc().text)).sense(Sense::click()));
                    if !info.owner_url.is_empty() && r.on_hover_text("Go to channel").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        act = Some(Act::Channel(info.owner_url.clone(), info.owner.clone()));
                    }
                    ui.label(RichText::new("  •  ").color(tc().sub));
                }
                let n = info.count.unwrap_or(p.feed.videos.len() as u64);
                ui.label(RichText::new(format!("{n} videos")).size(14.0).color(tc().sub));
            });
            if !info.description.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        let first = info.description.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().to_string();
                        let text = if p.show_about { info.description.clone() } else { first };
                        ui.add(egui::Label::new(RichText::new(text).size(13.5).color(tc().text)).wrap());
                        let more = egui::Button::new(RichText::new(if p.show_about { "Show less" } else { "…more" }).size(13.0).color(tc().sub)).frame(false);
                        if ui.add(more).clicked() {
                            p.show_about = !p.show_about;
                        }
                    });
                });
            }
        }
        ui.add_space(8.0);
        let has = !p.feed.videos.is_empty();
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            let play = egui::Button::new(RichText::new("  ▶  Play all  ").size(15.0).color(tc().bg)).fill(tc().text).min_size(Vec2::new(0.0, 36.0));
            if ui.add_enabled(has, play).clicked() {
                act = Some(Act::PlayAll(false));
            }
            let mix = egui::Button::new(RichText::new("  🔀  Shuffle  ").size(15.0).color(tc().text)).min_size(Vec2::new(0.0, 36.0));
            if ui.add_enabled(has, mix).clicked() {
                act = Some(Act::PlayAll(true));
            }
            if has {
                if let Some(k) = download_menu(ui, " ⬇  Download all ") {
                    act = Some(Act::DownloadAll(k));
                }
            }
        });
        ui.add_space(10.0);
        if p.feed.loaded && p.feed.error.is_none() && !has {
            ui.label(RichText::new("  This playlist is empty.").color(tc().sub));
        }
        match feed_view(ui, &p.feed, thumbs, now, false) {
            Some(GridClick::Video(i)) => act = Some(Act::Open(i)),
            Some(GridClick::Channel(i)) => {
                let v = &p.feed.videos[i];
                act = Some(Act::Channel(v.channel_url.clone(), v.channel.clone()));
            }
            None => {}
        }

        match act {
            Some(Act::Back) => {
                let back = p.back;
                let gone = (back == Page::Watch && self.watch.is_none()) || (back == Page::Channel && self.channel.is_none());
                self.page = if gone { Page::Home } else { back };
            }
            Some(Act::Refresh) => {
                let (id, t) = (p.id.clone(), p.title.clone());
                p.feed.error = Some(String::new()); // forces a reload
                self.open_playlist(&id, &t, ctx);
            }
            Some(Act::PlayAll(mix)) => {
                let mut list = p.feed.videos.clone();
                if mix {
                    shuffle(&mut list);
                }
                self.play_in_playlist(&list, 0, &title);
                self.open_watch(list[0].clone(), ctx);
            }
            Some(Act::Open(i)) => {
                let list = p.feed.videos.clone();
                self.play_in_playlist(&list, i, &title);
                self.open_watch(list[i].clone(), ctx);
            }
            Some(Act::Channel(url, name)) => self.open_channel(&url, &name, ctx),
            Some(Act::DownloadAll(k)) => {
                for v in p.feed.videos.clone() {
                    self.start_download(v, k, ctx);
                }
                self.status = "Added to Downloads (in the sidebar).".into();
            }
            None => {}
        }
    }

    /// Queue a download; at most 2 run at once.
    fn start_download(&mut self, v: Video, kind: DlKind, ctx: &egui::Context) {
        // Already downloading this exact thing? Don't start it twice.
        if self.downloads.iter().any(|d| d.video.id == v.id && d.kind == kind && matches!(d.state, DlState::Queued | DlState::Running)) {
            return;
        }
        let id = self.next_dl;
        self.next_dl += 1;
        self.downloads.push(Download { id, video: v, kind, state: DlState::Queued, progress: 0.0, detail: String::new(), pid: None });
        self.pump_downloads(ctx);
    }

    /// Start queued downloads while fewer than 2 are running.
    fn pump_downloads(&mut self, ctx: &egui::Context) {
        let cookies = self.config.current().map(|a| a.cookie_file.clone());
        while self.downloads.iter().filter(|d| d.state == DlState::Running).count() < 2 {
            let Some(d) = self.downloads.iter_mut().find(|d| d.state == DlState::Queued) else { break };
            d.state = DlState::Running;
            let (id, v, kind) = (d.id, d.video.clone(), d.kind);
            let (tx, ctx, cookies) = (self.tx.clone(), ctx.clone(), cookies.clone());
            thread::spawn(move || {
                run_download(&v, kind, cookies, |u| {
                    let _ = tx.send(Msg::Dl(id, u));
                    ctx.request_repaint();
                });
            });
        }
    }

    fn download_update(&mut self, id: u64, u: DlUpdate, ctx: &egui::Context) {
        let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) else { return };
        match u {
            DlUpdate::Started(pid) => d.pid = Some(pid),
            DlUpdate::Progress(p, detail) => {
                if d.state == DlState::Running {
                    d.progress = p;
                    d.detail = detail;
                }
            }
            DlUpdate::Finished(r) => {
                d.pid = None;
                if d.state == DlState::Cancelled {
                    // Tidy up the half-downloaded pieces.
                    let tag = format!("[{}].", d.video.id);
                    if let Ok(entries) = std::fs::read_dir(download_dir(d.kind)) {
                        for e in entries.flatten() {
                            let name = e.file_name().to_string_lossy().into_owned();
                            let partial = name.ends_with(".part") || name.ends_with(".ytdl") || name.contains(".part-Frag") || name.contains(&format!("{tag}f"));
                            if name.contains(&tag) && partial {
                                let _ = std::fs::remove_file(e.path());
                            }
                        }
                    }
                } else {
                    d.state = match r {
                        Ok(path) => {
                            d.progress = 1.0;
                            DlState::Done(path)
                        }
                        Err(e) => DlState::Failed(e),
                    };
                    save_downloads(&self.downloads);
                }
                self.pump_downloads(ctx);
            }
        }
    }

    /// The Downloads page.
    fn downloads_view(&mut self, ui: &mut egui::Ui, now: f64, ctx: &egui::Context) {
        enum Act {
            Cancel(u64),
            Retry(u64),
            Remove(u64),
            Open(String),
            ClearDone,
        }
        let mut act = None;
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.label(RichText::new("Downloads").size(22.0).color(tc().text).strong());
            ui.add_space(12.0);
            if ui.button("📂 Videos folder").clicked() {
                act = Some(Act::Open(download_dir(DlKind::Video(0)).to_string_lossy().into_owned()));
            }
            if ui.button("📂 Music folder").clicked() {
                act = Some(Act::Open(download_dir(DlKind::Audio).to_string_lossy().into_owned()));
            }
            if self.downloads.iter().any(|d| !matches!(d.state, DlState::Queued | DlState::Running)) && ui.button("Clear finished").clicked() {
                act = Some(Act::ClearDone);
            }
        });
        ui.add_space(12.0);
        if self.downloads.is_empty() {
            ui.label(RichText::new("  Nothing downloaded yet. Open any video and press ⬇ Download.").color(tc().sub));
        }
        let thumbs = &mut self.thumbs;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for d in self.downloads.iter().rev() {
                egui::Frame::default().fill(tc().raised).corner_radius(rr(12)).inner_margin(Margin::same(10)).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 8.0);
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(160.0, 90.0), Sense::hover());
                        match thumbs.get(&d.video, false, now) {
                            Some(id) => {
                                fade_image(thumbs, ui, id, rect, now).corner_radius(rr(8)).paint_at(ui, rect);
                            }
                            None => {
                                ui.painter().rect_filled(rect, rr(8), tc().hover);
                            }
                        }
                        ui.add_space(8.0);
                        // Buttons on the right, details filling the middle.
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            match &d.state {
                                DlState::Queued | DlState::Running => {
                                    if ui.button(" ⏹ Cancel ").clicked() {
                                        act = Some(Act::Cancel(d.id));
                                    }
                                }
                                DlState::Done(path) => {
                                    if ui.button(" 🗙 ").on_hover_text("Remove from this list (keeps the file)").clicked() {
                                        act = Some(Act::Remove(d.id));
                                    }
                                    let folder = std::path::Path::new(path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                                    if ui.button(" 📂 Folder ").clicked() {
                                        act = Some(Act::Open(folder));
                                    }
                                    if ui.button(" ▶ Open ").on_hover_text("Open the file in your video/music player").clicked() {
                                        act = Some(Act::Open(path.clone()));
                                    }
                                }
                                DlState::Failed(_) | DlState::Cancelled => {
                                    if ui.button(" 🗙 ").on_hover_text("Remove from this list").clicked() {
                                        act = Some(Act::Remove(d.id));
                                    }
                                    if ui.button(" ↻ Retry ").clicked() {
                                        act = Some(Act::Retry(d.id));
                                    }
                                }
                            }
                            ui.add_space(8.0);
                            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.add(egui::Label::new(RichText::new(&d.video.title).size(15.0).color(tc().text).strong()).truncate());
                                let what = if d.video.channel.is_empty() { d.kind.label() } else { format!("{}  •  {}", d.video.channel, d.kind.label()) };
                                ui.label(RichText::new(what).size(13.0).color(tc().sub));
                                match &d.state {
                                    DlState::Queued => {
                                        ui.label(RichText::new("Waiting…").color(tc().sub));
                                    }
                                    DlState::Running => {
                                        ui.add(egui::ProgressBar::new(d.progress).show_percentage().desired_width(ui.available_width().min(500.0)));
                                        let detail = if d.progress >= 0.999 { "Finishing up…".to_string() } else { d.detail.clone() };
                                        ui.label(RichText::new(detail).size(12.5).color(tc().sub));
                                    }
                                    DlState::Done(path) => {
                                        let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                                        ui.add(egui::Label::new(RichText::new(format!("✔ Saved: {name}")).size(12.5).color(Color32::from_rgb(120, 200, 120))).truncate());
                                    }
                                    DlState::Failed(e) => {
                                        ui.add(egui::Label::new(RichText::new(format!("⚠ {e}")).size(12.5).color(tc().error)).wrap());
                                    }
                                    DlState::Cancelled => {
                                        ui.label(RichText::new("Cancelled").size(12.5).color(tc().sub));
                                    }
                                }
                            });
                        });
                    });
                });
                ui.add_space(8.0);
            }
        });

        match act {
            Some(Act::Cancel(id)) => {
                if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                    if let Some(pid) = d.pid {
                        os::stop_pid(pid);
                    }
                    d.state = DlState::Cancelled;
                }
                self.pump_downloads(ctx);
            }
            Some(Act::Retry(id)) => {
                if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                    (d.state, d.progress, d.detail) = (DlState::Queued, 0.0, String::new());
                }
                self.pump_downloads(ctx);
            }
            Some(Act::Remove(id)) => {
                self.downloads.retain(|d| d.id != id);
                save_downloads(&self.downloads);
            }
            Some(Act::Open(path)) => {
                let _ = std::fs::create_dir_all(&path).or_else(|_| Ok::<(), ()>(()));
                if let Ok(mut c) = os::open_child(&path) {
                    thread::spawn(move || c.wait());
                }
            }
            Some(Act::ClearDone) => {
                self.downloads.retain(|d| matches!(d.state, DlState::Queued | DlState::Running));
                save_downloads(&self.downloads);
            }
            None => {}
        }
    }

    /// Open the "Save to…" box for the video on the watch page.
    fn open_save(&mut self, ctx: &egui::Context) {
        let (Some(a), Some(w)) = (self.config.current().cloned(), self.watch.as_ref()) else { return };
        let video = w.video.id.clone();
        self.save = Some(SaveDialog {
            video: video.clone(),
            options: None,
            new_name: String::new(),
            new_privacy: "PRIVATE",
            creating: false,
            show_new: false,
            error: String::new(),
        });
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let r = fetch_save_options(&a.cookie_file, &video);
            let _ = tx.send(Msg::SaveOptions(video, r));
            ctx.request_repaint();
        });
    }

    fn save_window(&mut self, ctx: &egui::Context) {
        let cookies = self.config.current().map(|a| a.cookie_file.clone());
        let tx = self.tx.clone();
        let Some(d) = self.save.as_mut() else { return };
        let mut open = true;
        let mut toggle: Option<(String, String)> = None;
        let mut create = false;
        egui::Window::new(RichText::new("Save video to…").size(18.0).color(tc().text))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(340.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(egui::Frame::window(&ctx.style()).fill(tc().window).inner_margin(Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_min_width(320.0);
                ui.spacing_mut().item_spacing.y = 6.0;
                match &d.options {
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Loading your playlists…").color(tc().sub));
                        });
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(format!("⚠ {e}")).color(tc().error));
                    }
                    Some(Ok(opts)) => {
                        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                            for o in opts {
                                ui.horizontal(|ui| {
                                    let mut checked = o.saved;
                                    let can = !o.busy && if o.saved { o.remove.is_some() } else { o.add.is_some() };
                                    let label = RichText::new(&o.title).size(15.0).color(tc().text);
                                    if ui.add_enabled(can, egui::Checkbox::new(&mut checked, label)).changed() {
                                        if let Some(r) = if o.saved { o.remove.clone() } else { o.add.clone() } {
                                            toggle = Some((o.id.clone(), r));
                                        }
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let (icon, tip) = match o.privacy.as_str() {
                                            "PUBLIC" => ("🌐", "Public"),
                                            "UNLISTED" => ("🔗", "Unlisted"),
                                            _ => ("🔒", "Private"),
                                        };
                                        ui.label(RichText::new(icon).color(tc().sub)).on_hover_text(tip);
                                        if o.busy {
                                            ui.spinner();
                                        }
                                    });
                                });
                            }
                        });
                    }
                }
                ui.add_space(4.0);
                ui.separator();
                if !d.show_new {
                    if ui.add(egui::Button::new(RichText::new("➕  New playlist").size(15.0).color(tc().text)).frame(false)).clicked() {
                        d.show_new = true;
                    }
                } else {
                    ui.label(RichText::new("Name").color(tc().sub));
                    ui.add(egui::TextEdit::singleline(&mut d.new_name).hint_text("Choose a title").desired_width(f32::INFINITY).margin(Margin::symmetric(8, 6)));
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Visibility").color(tc().sub));
                        let names = [("PRIVATE", "🔒 Private"), ("UNLISTED", "🔗 Unlisted"), ("PUBLIC", "🌐 Public")];
                        let current = names.iter().find(|(v, _)| *v == d.new_privacy).map_or("", |(_, l)| *l);
                        egui::ComboBox::from_id_salt("new_playlist_privacy").selected_text(current).show_ui(ui, |ui| {
                            for (v, l) in names {
                                ui.selectable_value(&mut d.new_privacy, v, l);
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        if d.creating {
                            ui.spinner();
                            ui.label(RichText::new("Creating…").color(tc().sub));
                        } else {
                            let b = egui::Button::new(RichText::new(" Create ").color(tc().bg)).fill(tc().link);
                            if ui.add_enabled(!d.new_name.trim().is_empty(), b).clicked() {
                                create = true;
                            }
                            if ui.button(" Cancel ").clicked() {
                                d.show_new = false;
                            }
                        }
                    });
                }
                if !d.error.is_empty() {
                    ui.label(RichText::new(&d.error).color(tc().error));
                }
            });
        if !open {
            self.save = None;
            return;
        }
        let Some(cookies) = cookies else { return };
        if let Some((pid, req)) = toggle {
            if let Some(Ok(opts)) = d.options.as_mut() {
                if let Some(o) = opts.iter_mut().find(|o| o.id == pid) {
                    o.busy = true;
                }
            }
            d.error.clear();
            let (video, ctx) = (d.video.clone(), ctx.clone());
            thread::spawn(move || {
                let r = run_helper(Some(&cookies), "playlist_edit", &video, "", Some(&req)).map(|v| v["saved"].as_bool().unwrap_or(false));
                let _ = tx.send(Msg::SaveEdited(video, pid, r));
                ctx.request_repaint();
            });
        } else if create {
            d.creating = true;
            d.error.clear();
            let (video, name, privacy, ctx) = (d.video.clone(), d.new_name.trim().to_string(), d.new_privacy, ctx.clone());
            thread::spawn(move || {
                let r = run_helper(Some(&cookies), "playlist_create", &video, &name, Some(privacy)).map(|v| v["id"].as_str().unwrap_or_default().to_string());
                let _ = tx.send(Msg::PlaylistCreated(video, r));
                ctx.request_repaint();
            });
        }
    }

    /// Open a channel's page.
    fn open_channel(&mut self, url: &str, name: &str, ctx: &egui::Context) {
        if url.is_empty() {
            return;
        }
        let base = channel_base(url);
        let back = if self.page == Page::Channel { self.channel.as_ref().map_or(Page::Home, |c| c.back) } else { self.page };
        self.page = Page::Channel;
        if self.channel.as_ref().is_some_and(|c| c.url == base) {
            return; // already open
        }
        self.channel = Some(ChannelView {
            url: base,
            name: name.to_string(),
            tab: ChanTab::Videos,
            info: None,
            feeds: HashMap::new(),
            subscribed: None,
            sub_busy: false,
            sub_confirm: false,
            show_about: false,
            back,
            posts: None,
            posts_more: None,
            posts_loading: false,
        });
        self.load_channel_tab(ChanTab::Videos, ctx);
    }

    /// Load a channel's posts (`more` = the next page).
    fn load_posts(&mut self, more: bool, ctx: &egui::Context) {
        let Some(c) = self.channel.as_mut() else { return };
        if c.posts_loading || (!more && c.posts.is_some()) {
            return;
        }
        let token = if more { c.posts_more.clone().unwrap_or_default() } else { String::new() };
        if more && token.is_empty() {
            return;
        }
        c.posts_loading = true;
        let cookies = COOKIES.lock().unwrap().clone();
        let (tx, ctx, url) = (self.tx.clone(), ctx.clone(), c.url.clone());
        let id = c.info.as_ref().and_then(|i| i.as_ref().ok()).map(|i| i.id.clone()).filter(|i| !i.is_empty()).unwrap_or_else(|| url.clone());
        thread::spawn(move || {
            let r = run_helper(cookies.as_deref(), "posts", &id, &token, None).map(|v| (parse_posts(&v), v["more"].as_str().map(String::from)));
            let _ = tx.send(Msg::ChannelPosts(url, r, more));
            ctx.request_repaint();
        });
    }

    fn load_channel_tab(&mut self, tab: ChanTab, ctx: &egui::Context) {
        let Some(c) = self.channel.as_mut() else { return };
        c.tab = tab;
        if tab == ChanTab::Posts {
            self.load_posts(false, ctx);
            return;
        }
        let feed = c.feeds.entry(tab).or_default();
        if feed.loading || feed.loaded {
            return;
        }
        feed.loading = true;
        let (tx, ctx, url) = (self.tx.clone(), ctx.clone(), c.url.clone());
        thread::spawn(move || {
            let r = fetch_channel(&url, tab);
            let _ = tx.send(Msg::ChannelFeed(url, tab, r));
            ctx.request_repaint();
        });
    }

    /// Ask (`change` = None) or change whether you're subscribed to the open channel.
    fn channel_subscription(&mut self, change: Option<bool>, ctx: &egui::Context) {
        let Some(a) = self.config.current().cloned() else { return };
        let Some(c) = self.channel.as_mut() else { return };
        let Some(Ok(info)) = c.info.as_ref() else { return };
        if info.id.is_empty() {
            return;
        }
        c.sub_busy = true; // spinner while checking or changing
        c.sub_confirm = false;
        let (tx, ctx, url, id) = (self.tx.clone(), ctx.clone(), c.url.clone(), info.id.clone());
        thread::spawn(move || {
            let mode = match change {
                None => "channel_status",
                Some(true) => "subscribe",
                Some(false) => "unsubscribe",
            };
            let r = run_helper(Some(&a.cookie_file), mode, "", "", Some(&id)).map(|v| {
                if change.is_none() && v["can_subscribe"].as_bool() != Some(true) {
                    None
                } else {
                    v["subscribed"].as_bool()
                }
            });
            let _ = tx.send(Msg::ChannelSub(url, r, change.is_some()));
            ctx.request_repaint();
        });
    }

    /// The channel page: banner, photo, name, Subscribe, tabs and videos.
    fn channel_view(&mut self, ui: &mut egui::Ui, now: f64, ctx: &egui::Context) {
        enum Act {
            Back,
            Tab(ChanTab),
            Sub(bool),
            Open(usize),
            OpenList(String, String),
            Refresh,
            OpenPost(Video),
            MorePosts,
            Block(bool),
        }
        let mut act = None;
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            act = Some(Act::Back);
        }
        let signed = self.signed_in();
        let thumbs = &mut self.thumbs;
        let Some(c) = self.channel.as_mut() else {
            self.page = Page::Home;
            return;
        };
        let width = ui.available_width() - 8.0;
        ui.horizontal(|ui| {
            if ui.button(" ⬅ Back ").clicked() {
                act = Some(Act::Back);
            }
            if ui.button(" ⟳ Refresh ").clicked() {
                act = Some(Act::Refresh);
            }
            let blocked = is_blocked(&c.url, &c.name);
            if ui.button(if blocked { " ✔ Unblock " } else { " ⛔ Block " }).on_hover_text(if blocked { "Show this channel again" } else { "Never show this channel's videos, comments or chat messages" }).clicked() {
                act = Some(Act::Block(!blocked));
            }
        });
        ui.add_space(6.0);
        let info = c.info.as_ref().and_then(|i| i.as_ref().ok()).cloned();

        // Banner
        if let Some(url) = info.as_ref().map(|i| i.banner.clone()).filter(|u| !u.is_empty()) {
            let h = (width / 6.2).min(150.0);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, h), Sense::hover());
            match thumbs.get_urls(format!("banner:{url}"), vec![url], 1707, 283, now) {
                Some(id) => {
                    // Show the middle strip of the banner (the part YouTube shows on every screen).
                    let tex_h = width / 6.2;
                    let v0 = ((tex_h - h) / tex_h / 2.0).max(0.0);
                    fade_image(thumbs, ui, id, rect, now)
                        .uv(Rect::from_min_max(egui::pos2(0.0, v0), egui::pos2(1.0, 1.0 - v0)))
                        .corner_radius(rr(14))
                        .paint_at(ui, rect);
                }
                None => {
                    ui.painter().rect_filled(rect, rr(14), tc().raised);
                }
            }
            ui.add_space(14.0);
        }

        // Photo, name, numbers, description, Subscribe
        ui.horizontal_top(|ui| {
            let name = info.as_ref().map_or(c.name.clone(), |i| i.name.clone());
            let avatar = info.as_ref().map(|i| i.avatar.clone()).unwrap_or_default();
            round_photo(ui, thumbs, &avatar, &name, 96.0, now);
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.label(RichText::new(&name).size(26.0).color(tc().text).strong());
                if let Some(i) = &info {
                    let mut bits = Vec::new();
                    if !i.handle.is_empty() {
                        bits.push(i.handle.clone());
                    }
                    if let Some(n) = i.subs {
                        bits.push(format!("{} subscribers", fmt_count(n)));
                    }
                    ui.label(RichText::new(bits.join("  •  ")).size(13.5).color(tc().sub));
                    if !i.description.is_empty() {
                        let first = i.description.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().to_string();
                        let text = if c.show_about { i.description.clone() } else { first };
                        ui.add(egui::Label::new(RichText::new(text).size(13.5).color(tc().text)).wrap());
                        let more = egui::Button::new(RichText::new(if c.show_about { "Show less" } else { "…more" }).size(13.0).color(tc().sub)).frame(false);
                        if ui.add(more).clicked() {
                            c.show_about = !c.show_about;
                        }
                    }
                    ui.add_space(4.0);
                    // sub_busy is also set while checking whether you're subscribed.
                    if let Some(s) = subscribe_button(ui, signed, c.sub_busy, c.subscribed, &mut c.sub_confirm, false) {
                        act = Some(Act::Sub(s));
                    }
                } else if let Some(Err(e)) = &c.info {
                    ui.label(RichText::new(format!("⚠ {e}")).color(tc().error));
                } else {
                    ui.spinner();
                }
            });
        });
        ui.add_space(10.0);

        // Tabs
        ui.horizontal(|ui| {
            for t in ChanTab::ALL {
                let selected = c.tab == t;
                let text = RichText::new(t.label()).size(15.0).color(if selected { tc().text } else { tc().sub });
                let r = ui.add(egui::Button::new(if selected { text.strong() } else { text }).frame(false).min_size(Vec2::new(70.0, 30.0)));
                if selected {
                    let rr = r.rect;
                    ui.painter().line_segment([rr.left_bottom(), rr.right_bottom()], egui::Stroke::new(2.0_f32, tc().text));
                }
                if r.clicked() && !selected {
                    act = Some(Act::Tab(t));
                }
            }
        });
        ui.separator();
        ui.add_space(8.0);

        // Posts
        let tab = c.tab;
        if tab == ChanTab::Posts {
            match &c.posts {
                None => {
                    ui.spinner();
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(format!("⚠ Couldn't load posts: {e}")).color(tc().error));
                }
                Some(Ok(list)) if list.is_empty() => {
                    ui.label(RichText::new("  This channel hasn't posted anything.").color(tc().sub));
                }
                Some(Ok(list)) => match posts_ui(ui, list, c.posts_more.is_some(), c.posts_loading, thumbs, now) {
                    Some(Some(v)) => act = Some(Act::OpenPost(v)),
                    Some(None) => act = Some(Act::MorePosts),
                    None => {}
                },
            }
        }
        // Videos
        if let Some(feed) = c.feeds.get(&tab) {
            if feed.loaded && feed.error.is_none() && feed.videos.is_empty() && feed.lists.is_empty() {
                ui.label(RichText::new("  Nothing here.").color(tc().sub));
            }
            if tab == ChanTab::Playlists {
                if let Some(e) = &feed.error {
                    ui.label(RichText::new(format!("⚠ {e}")).color(tc().error));
                }
                if feed.loading {
                    ui.spinner();
                }
                if let Some(i) = playlist_grid(ui, &feed.lists, thumbs, now) {
                    act = Some(Act::OpenList(feed.lists[i].id.clone(), feed.lists[i].title.clone()));
                }
            } else {
                match feed_view(ui, feed, thumbs, now, tab == ChanTab::Shorts) {
                    Some(GridClick::Video(i)) | Some(GridClick::Channel(i)) => act = Some(Act::Open(i)),
                    None => {}
                }
            }
        }

        match act {
            Some(Act::Back) => {
                let back = c.back;
                self.page = if back == Page::Watch && self.watch.is_none() { Page::Home } else { back };
            }
            Some(Act::Tab(t)) => self.load_channel_tab(t, ctx),
            Some(Act::Sub(s)) => self.channel_subscription(Some(s), ctx),
            Some(Act::Open(i)) => {
                let list = c.feeds[&tab].videos.clone();
                if tab == ChanTab::Shorts {
                    self.play(&list, i);
                } else {
                    self.play(&list[i..=i], 0);
                }
                self.open_watch(list[i].clone(), ctx);
            }
            Some(Act::OpenList(id, title)) => self.open_playlist(&id, &title, ctx),
            Some(Act::OpenPost(v)) => {
                self.play(std::slice::from_ref(&v), 0);
                self.open_watch(v, ctx);
            }
            Some(Act::MorePosts) => self.load_posts(true, ctx),
            Some(Act::Block(on)) => {
                let (url, name) = (c.url.clone(), c.info.as_ref().and_then(|i| i.as_ref().ok()).map(|i| i.name.clone()).filter(|n| !n.is_empty()).unwrap_or(c.name.clone()));
                if on {
                    self.block_channel(&url, &name, ctx);
                } else if let Some(i) = self.config.blocked.iter().position(|b| is_blocked(&url, &name) && (b.url == url || (!b.id.is_empty() && url.contains(&b.id)) || b.handle.eq_ignore_ascii_case(&url) || b.name == name)) {
                    self.unblock_channel(i);
                }
            }
            Some(Act::Refresh) => {
                let (url, name) = (c.url.clone(), c.name.clone());
                self.channel = None;
                self.open_channel(&url, &name, ctx);
            }
            None => {}
        }
    }

    fn set_subscribed(&mut self, sub: bool, ctx: &egui::Context) {
        let (Some(a), Some(w)) = (self.config.current().cloned(), self.watch.as_mut()) else { return };
        w.sub_busy = true;
        w.sub_confirm = false;
        let id = w.video.id.clone();
        let (tx, c) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let r = run_helper(Some(&a.cookie_file), if sub { "subscribe" } else { "unsubscribe" }, &id, "", None)
                .map(|v| v["subscribed"].as_bool().unwrap_or(sub));
            let _ = tx.send(Msg::Subscribed(id, r));
            c.request_repaint();
        });
    }

    fn post_comment(&mut self, text: String, ctx: &egui::Context) {
        let (Some(a), Some(w)) = (self.config.current().cloned(), self.watch.as_ref()) else { return };
        self.comment_busy = true;
        let id = w.video.id.clone();
        let params = match &w.comments {
            Some(Ok(p)) => p.create_params.clone(),
            _ => None,
        };
        let (tx, c) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let r = run_helper(Some(&a.cookie_file), "comment", &id, &text, params.as_deref()).map(|_| ());
            let _ = tx.send(Msg::Commented(id, r, text));
            c.request_repaint();
        });
    }

    /// Do what a comment button asked for, in the background.
    fn comment_act(&mut self, act: CommentAct, ctx: &egui::Context) {
        let cookies = self.config.current().map(|a| a.cookie_file.clone());
        let (tx, c) = (self.tx.clone(), ctx.clone());
        let Some(w) = self.watch.as_mut() else { return };
        let vid = w.video.id.clone();
        let Some(Ok(page)) = w.comments.as_mut() else { return };
        match act {
            CommentAct::Like(id, like) => {
                let Some(cm) = find_comment(&mut page.comments, &id) else { return };
                let action = if like { cm.like_action.clone() } else { cm.unlike_action.clone() };
                cm.busy = true;
                thread::spawn(move || {
                    let r = run_helper(cookies.as_deref(), "comment_action", &vid, "", action.as_deref()).map(|_| like);
                    let _ = tx.send(Msg::CommentLiked(vid, id, r));
                    c.request_repaint();
                });
            }
            CommentAct::SendReply(id) => {
                let top = page
                    .comments
                    .iter()
                    .find(|t| t.id == id || t.replies.iter().any(|r| r.id == id))
                    .map(|t| t.id.clone())
                    .unwrap_or_else(|| id.clone());
                let Some(cm) = find_comment(&mut page.comments, &id) else { return };
                let (text, params) = (cm.reply_text.trim().to_string(), cm.reply_params.clone());
                cm.busy = true;
                thread::spawn(move || {
                    let r = run_helper(cookies.as_deref(), "reply", &vid, &text, params.as_deref()).map(|_| ());
                    let _ = tx.send(Msg::Replied(vid, id, top, r, text));
                    c.request_repaint();
                });
            }
            CommentAct::LoadReplies(id) | CommentAct::MoreReplies(id) => {
                let Some(cm) = find_comment(&mut page.comments, &id) else { return };
                let token = if cm.replies.is_empty() { cm.replies_token.clone() } else { cm.more_replies.clone() };
                cm.replies_loading = true;
                thread::spawn(move || {
                    let r = fetch_comments(cookies, &vid, token);
                    let _ = tx.send(Msg::Replies(vid, id, r));
                    c.request_repaint();
                });
            }
            CommentAct::Channel(url, name) => {
                self.open_channel(&url, name.trim_start_matches('@'), ctx);
            }
            CommentAct::LoadMore => {
                let token = page.more.clone();
                w.more_loading = true;
                thread::spawn(move || {
                    let r = fetch_comments(cookies, &vid, token);
                    let _ = tx.send(Msg::Comments(vid, r, true));
                    c.request_repaint();
                });
            }
        }
    }

    /// Play the next (+1) or previous (-1) short in the queue.
    fn step_short(&mut self, dir: i32, ctx: &egui::Context) {
        let i = self.queue_pos as i32 + dir;
        if i < 0 || i as usize >= self.queue.len() {
            return;
        }
        let list = self.queue.clone();
        match self.queue_name.clone() {
            Some(name) => self.play_in_playlist(&list, i as usize, &name),
            None => self.play(&list, i as usize),
        }
        self.open_watch(list[i as usize].clone(), ctx);
    }

    /// The watch page: player, title, like button, description and comments.
    fn watch_view(&mut self, ui: &mut egui::Ui, now: f64, ctx: &egui::Context) {
        enum Act {
            Back,
            Play,
            Like(bool),
            Subscribe(bool),
            Channel(String, String),
            Save,
            Download(DlKind),
            Player(PlayerAct),
            Short(i32),
            Comment(String),
            Chat(ChatAct),
            Chapter(f64),
            QueueJump(usize),
            QueueRemove(usize),
            QueueToggle,
            CommentSort(bool),
            Transcript(Option<String>), // open (in this language) or close
            ClipOpen(bool),
            ClipSave,
            ClipPreview,
        }
        let mut act = None;
        let extras = self.extras(false);
        let queue_list: Vec<String> = if self.queue_open {
            let here = details_title(&self.watch);
            self.queue.iter().map(|v| if !v.title.is_empty() { v.title.clone() } else if !here.is_empty() { here.clone() } else { "This video".into() }).collect()
        } else {
            Vec::new()
        };
        let queue_open = self.queue_open;
        let chat_popped = self.chat_popped && self.chat.is_some();
        let mut chat = if chat_popped { None } else { self.chat.take() };
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            act = Some(Act::Back);
        }
        let signed = self.signed_in();
        let status = self.status.clone();
        let me = self.config.current().cloned();
        let has_prev = self.queue_pos > 0;
        let has_next = self.queue_pos + 1 < self.queue.len();
        // Playing a playlist, and this video is the one in it? -> (name, position, length, next title)
        let queue_info = self
            .queue_name
            .clone()
            .filter(|_| self.queue.get(self.queue_pos).map(|q| &q.id) == self.watch.as_ref().map(|w| &w.video.id))
            .map(|n| (n, self.queue_pos, self.queue.len(), self.queue.get(self.queue_pos + 1).map(|v| v.title.clone())));
        let playing_here = self.now_playing.as_ref().map(|v| v.id.clone()) == self.watch.as_ref().map(|w| w.video.id.clone());
        let audio_only = self.playing_audio_only;
        let Some(w) = self.watch.as_mut() else {
            self.page = Page::Home;
            return;
        };
        let thumbs = &mut self.thumbs;
        let player = &mut self.player;
        if let Ok(t) = std::env::var("RUSTYTUBE_COMMENT_TYPE") {
            // Hidden test option: put text in the comment box (never posted by itself).
            if self.comment_text.is_empty() && !QUEUE_TEST_TYPED.swap(true, Ordering::Relaxed) {
                self.comment_text = t;
            }
        }
        let comment_text = &mut self.comment_text;
        let comment_busy = self.comment_busy;
        let transcript = &mut self.transcript;
        let clip = &mut self.clip;
        let mut cacts: Vec<CommentAct> = Vec::new();

        // Hidden test option: RUSTYTUBE_WATCH_SCROLL=pixels scrolls the watch page down (to see the comments),
        // after 10 s and again after 22 s (once the chat or comments have loaded).
        let mut page_scroll = egui::ScrollArea::vertical().auto_shrink(false);
        if let Some(y) = std::env::var("RUSTYTUBE_WATCH_SCROLL").ok().and_then(|y| y.parse::<f32>().ok()) {
            let t = ui.input(|i| i.time);
            if (t > 10.0 && !QUEUE_TEST_SCROLLED.swap(true, Ordering::Relaxed)) || (t > 22.0 && !QUEUE_TEST_SCROLLED2.swap(true, Ordering::Relaxed)) {
                page_scroll = page_scroll.vertical_scroll_offset(y);
            }
        }
        page_scroll.show(ui, |ui| {
            let avail = ui.available_width() - 16.0;
            let width = avail.min(1000.0);
            ui.horizontal_top(|ui| {
                ui.add_space(((avail - width) / 2.0).max(0.0));
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 6.0;
                    if ui.button(" ⬅ Back ").clicked() {
                        act = Some(Act::Back);
                    }
                    if !status.is_empty() {
                        ui.label(RichText::new(&status).color(tc().error));
                    }
                    ui.add_space(4.0);

                    // ----- Player (or the thumbnail, before it starts) -----
                    let v = w.video.clone();
                    let (pw, ph) = if v.short {
                        let h = (ui.ctx().screen_rect().height() * 0.72).clamp(320.0, 760.0);
                        (h * 9.0 / 16.0, h)
                    } else {
                        let h = (width * 9.0 / 16.0).min(ui.ctx().screen_rect().height() * 0.68);
                        (h * 16.0 / 9.0, h)
                    };
                    let (area, _) = ui.allocate_exact_size(Vec2::new(width, ph), Sense::hover());
                    let rect = Rect::from_center_size(area.center(), Vec2::new(pw, ph));
                    let base = format!("https://i.ytimg.com/vi/{}", v.id);
                    let cover_urls = vec![format!("{base}/maxresdefault.jpg"), format!("{base}/sddefault.jpg"), format!("{base}/hqdefault.jpg")];
                    let cover = thumbs.get_urls(format!("big:{}", v.id), cover_urls, 640, 360, now);
                    match player.as_mut().filter(|_| playing_here) {
                        Some(p) => {
                            let cover = if audio_only { cover } else { None };
                            if let Some(a) = player_view(ui, p, rect, cover, &extras) {
                                act = Some(Act::Player(a));
                            }
                        }
                        None => {
                            let resp = ui.interact(rect, ui.id().with("start"), Sense::click());
                            match cover {
                                Some(id) => {
                                    fade_image(thumbs, ui, id, rect, now)
                                        .corner_radius(rr(12))
                                        .paint_at(ui, rect);
                                }
                                None => {
                                    ui.painter().rect_filled(rect, rr(12), tc().raised);
                                }
                            }
                            let p = ui.painter();
                            p.circle_filled(rect.center(), 34.0, Color32::from_black_alpha(if resp.hovered() { 230 } else { 180 }));
                            p.text(rect.center() + Vec2::new(3.0, 0.0), Align2::CENTER_CENTER, "▶", FontId::proportional(30.0), Color32::WHITE);
                            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                act = Some(Act::Play);
                            }
                        }
                    }
                    // Shorts: up/down buttons beside the player.
                    if v.short {
                        // The scroll wheel (or a two-finger swipe) over the short goes to the next or previous one.
                        // Small touchpad steps add up; after a step, wait a moment so one flick moves one short.
                        // (Not over the control bar at the bottom, where the wheel sets the volume.)
                        let area = rect.with_max_x(rect.right() + 80.0);
                        let on_controls = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| p.y > rect.bottom() - 60.0 && p.x < rect.right());
                        if ui.rect_contains_pointer(area) && !on_controls {
                            let dy = ui.input(|i| i.raw_scroll_delta.y);
                            ui.input_mut(|i| {
                                i.smooth_scroll_delta = Vec2::ZERO; // the page itself doesn't move
                                i.raw_scroll_delta = Vec2::ZERO;
                            });
                            // (how far scrolled so far, when it last moved a short, when you last scrolled)
                            let key = egui::Id::new("short_wheel");
                            let (mut sum, mut stepped, mut wheeled) = ui.data(|d| d.get_temp::<(f32, f64, f64)>(key)).unwrap_or((0.0, 0.0, 0.0));
                            if dy != 0.0 {
                                if now - wheeled > 0.35 {
                                    sum = 0.0; // a new flick
                                }
                                wheeled = now;
                                if now - stepped > 0.45 {
                                    sum += dy;
                                    if sum <= -40.0 && has_next {
                                        act = Some(Act::Short(1));
                                        (sum, stepped) = (0.0, now);
                                    } else if sum >= 40.0 && has_prev {
                                        act = Some(Act::Short(-1));
                                        (sum, stepped) = (0.0, now);
                                    }
                                }
                                ui.data_mut(|d| d.insert_temp(key, (sum.clamp(-80.0, 80.0), stepped, wheeled)));
                            }
                        }
                        let x = rect.right() + 40.0;
                        for (dir, icon, enabled, y) in [(-1, "🔼", has_prev, rect.center().y - 30.0), (1, "🔽", has_next, rect.center().y + 30.0)] {
                            let r = Rect::from_center_size(egui::pos2(x, y), Vec2::splat(48.0));
                            let b = egui::Button::new(RichText::new(icon).size(22.0)).corner_radius(rr(24));
                            let tip = if dir < 0 { "Previous short (↑ key or scroll up)" } else { "Next short (↓ key or scroll down)" };
                            // Drawn in a separate child area so the page layout below isn't moved.
                            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
                            if child.put(r, b.sense(if enabled { Sense::click() } else { Sense::hover() })).on_hover_text(tip).clicked() && enabled {
                                act = Some(Act::Short(dir));
                            }
                        }
                    }

                    // ----- Playlist bar -----
                    if let Some((name, pos, len, next)) = &queue_info {
                        ui.add_space(8.0);
                        egui::Frame::default().fill(tc().raised).corner_radius(rr(12)).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("☰  {name}")).strong().color(tc().text));
                                ui.label(RichText::new(format!("{} / {}", pos + 1, len)).color(tc().sub));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.add_enabled(*pos + 1 < *len, egui::Button::new(" ⏭ Next ")).clicked() {
                                        act = Some(Act::Short(1));
                                    }
                                    if ui.add_enabled(*pos > 0, egui::Button::new(" ⏮ Previous ")).clicked() {
                                        act = Some(Act::Short(-1));
                                    }
                                });
                            });
                            ui.horizontal(|ui| {
                                if let Some(t) = next {
                                    ui.add(egui::Label::new(RichText::new(format!("Up next: {t}")).size(13.0).color(tc().sub)).truncate());
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button(if queue_open { "Hide list ⏶" } else { "Show list ⏷" }).clicked() {
                                        act = Some(Act::QueueToggle);
                                    }
                                });
                            });
                            if queue_open {
                                ui.add_space(4.0);
                                egui::ScrollArea::vertical().max_height(260.0).id_salt("queue").show(ui, |ui| {
                                    for (i, t) in queue_list.iter().enumerate() {
                                        ui.horizontal(|ui| {
                                            let here = i == *pos;
                                            let mark = if here { "▶" } else { "  " };
                                            ui.label(RichText::new(format!("{mark} {:>2}", i + 1)).monospace().color(if here { tc().accent } else { tc().sub }));
                                            let r = ui.add(egui::Label::new(RichText::new(t).color(if here { tc().accent } else { tc().text })).truncate().sense(Sense::click()));
                                            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !here {
                                                act = Some(Act::QueueJump(i));
                                            }
                                            if !here {
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    if ui.small_button("✖").on_hover_text("Remove from the list").clicked() {
                                                        act = Some(Act::QueueRemove(i));
                                                    }
                                                });
                                            }
                                        });
                                    }
                                });
                            }
                        });
                    }

                    // ----- Live chat (live streams) / chat replay (past streams) -----
                    if let Some(c) = chat.as_mut() {
                        ui.add_space(8.0);
                        let ch = w.details.as_ref().and_then(|d| d.as_ref().ok()).map_or(v.channel.clone(), |d| d.channel.clone());
                        egui::Frame::default().fill(tc().raised).corner_radius(rr(12)).inner_margin(Margin::same(10)).show(ui, |ui| {
                            ui.set_width(width - 20.0);
                            if let Some(a) = chat_ui(ui, c, signed, &ch, false, now) {
                                act = Some(Act::Chat(a));
                            }
                        });
                    } else if chat_popped {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("💬  The chat is open in its own window.").color(tc().sub));
                            if ui.button("Bring it back").clicked() {
                                act = Some(Act::Chat(ChatAct::PopIn));
                            }
                        });
                    }

                    // ----- Title -----
                    ui.add_space(8.0);
                    let details = w.details.as_ref().and_then(|d| d.as_ref().ok());
                    let title = details.map_or(v.title.clone(), |d| d.title.clone());
                    ui.add(egui::Label::new(RichText::new(title).size(20.0).color(tc().text).strong()).wrap());

                    // ----- Channel + like button -----
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            let ch = details.map_or(v.channel.clone(), |d| d.channel.clone());
                            let ch_url = details.map(|d| d.channel_url.clone()).filter(|u| !u.is_empty()).unwrap_or(v.channel_url.clone());
                            let r = ui.add(egui::Label::new(RichText::new(&ch).size(16.0).color(tc().text).strong()).sense(Sense::click()));
                            if !ch_url.is_empty() && r.on_hover_text("Go to channel").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                act = Some(Act::Channel(ch_url, ch.clone()));
                            }
                            if let Some(n) = details.and_then(|d| d.subs) {
                                ui.label(RichText::new(format!("{} subscribers", fmt_count(n))).size(12.5).color(tc().sub));
                            }
                        });
                        // ----- Subscribe button -----
                        ui.add_space(12.0);
                        let loading = w.subscribed.is_none() && w.liked.is_none();
                        if let Some(s) = subscribe_button(ui, signed, w.sub_busy, w.subscribed, &mut w.sub_confirm, loading) {
                            act = Some(Act::Subscribe(s));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let liked = w.liked == Some(true);
                            let count = details.and_then(|d| d.likes).map(fmt_count).unwrap_or_default();
                            let lt = ui.ctx().animate_bool_with_time(egui::Id::new(("like-anim", &v.id)), liked, 0.22);
                            let text = RichText::new(format!(" 👍  {} {count} ", if liked { "Liked" } else { "Like" }))
                                .size(15.0)
                                .color(tc().text.lerp_to_gamma(tc().bg, lt));
                            let button = egui::Button::new(text).min_size(Vec2::new(0.0, 36.0)).fill(tc().raised.lerp_to_gamma(tc().text, lt));
                            let enabled = signed && !w.like_busy && w.liked.is_some();
                            let r = ui.add_enabled(enabled, button);
                            let r = if !signed {
                                r.on_disabled_hover_text("Sign in to like videos")
                            } else {
                                r.on_hover_text(if liked { "Remove your like" } else { "Like this video" })
                            };
                            if r.clicked() {
                                act = Some(Act::Like(!liked));
                            }
                            if let Some(d) = w.dislikes {
                                ui.label(RichText::new(format!("👎 {}", fmt_count(d))).size(15.0).color(tc().sub))
                                    .on_hover_text("Dislikes, estimated by Return YouTube Dislike (YouTube hides the real number)");
                            }
                            if w.like_busy || (signed && w.liked.is_none()) {
                                ui.spinner();
                            }
                            if signed {
                                let save = egui::Button::new(RichText::new(" 💾  Save ").size(15.0).color(tc().text)).min_size(Vec2::new(0.0, 36.0));
                                if ui.add(save).on_hover_text("Save to a playlist").clicked() {
                                    act = Some(Act::Save);
                                }
                            }
                            if let Some(k) = download_menu(ui, " ⬇  Download ") {
                                act = Some(Act::Download(k));
                            }
                            let subs = details.map(|d| d.media.subs.len()).unwrap_or(0);
                            let t_open = transcript.as_ref().is_some_and(|t| t.video == v.id);
                            let tb = egui::Button::new(RichText::new(" 📜  Transcript ").size(15.0).color(if t_open { tc().bg } else { tc().text })).min_size(Vec2::new(0.0, 36.0));
                            let tb = if t_open { tb.fill(tc().text) } else { tb };
                            let r = ui.add_enabled(subs > 0, tb);
                            let r = if subs > 0 { r.on_hover_text("Everything said in the video, with times") } else { r.on_disabled_hover_text("This video has no captions") };
                            if r.clicked() {
                                act = Some(Act::Transcript(if t_open { None } else { Some(String::new()) }));
                            }
                            let c_open = clip.as_ref().is_some_and(|c| c.video == v.id);
                            let cb = egui::Button::new(RichText::new(" ✂  Clip ").size(15.0).color(if c_open { tc().bg } else { tc().text })).min_size(Vec2::new(0.0, 36.0));
                            let cb = if c_open { cb.fill(tc().text) } else { cb };
                            if ui.add_enabled(details.is_some_and(|d| !d.live), cb).on_hover_text("Save a part of this video as a video or GIF").clicked() {
                                act = Some(Act::ClipOpen(!c_open));
                            }
                        });
                    });

                    // ----- Description box -----
                    ui.add_space(6.0);
                    egui::Frame::default().fill(tc().raised).corner_radius(rr(12)).inner_margin(Margin::same(12)).show(ui, |ui| {
                        ui.set_width(width - 24.0);
                        let mut info = Vec::new();
                        if let Some(n) = details.and_then(|d| d.views).or(v.views) {
                            info.push(format!("{} views", fmt_count(n)));
                        }
                        if let Some(d) = details.filter(|d| !d.date.is_empty()) {
                            info.push(d.date.clone());
                        }
                        ui.label(RichText::new(info.join("  •  ")).color(tc().text).strong());
                        match &w.details {
                            None => {
                                ui.label(RichText::new("Loading details…").color(tc().sub));
                            }
                            Some(Err(e)) => {
                                ui.label(RichText::new(format!("⚠ Couldn't load details: {e}")).color(tc().error));
                            }
                            Some(Ok(d)) => {
                                let mut job = LayoutJob::single_section(
                                    d.description.clone(),
                                    TextFormat { font_id: FontId::proportional(14.0), color: tc().text, ..Default::default() },
                                );
                                job.wrap.max_width = width - 24.0;
                                if !w.show_more {
                                    job.wrap.max_rows = 3;
                                    job.wrap.overflow_character = Some('…');
                                }
                                ui.label(job);
                                if d.description.lines().count() > 3 || d.description.len() > 300 {
                                    let more = if w.show_more { "Show less" } else { "Show more" };
                                    if ui.add(egui::Label::new(RichText::new(more).color(tc().text).strong()).sense(Sense::click())).clicked() {
                                        w.show_more = !w.show_more;
                                    }
                                }
                            }
                        }
                    });

                    // ----- Clip maker -----
                    if let Some(c) = clip.as_mut().filter(|c| c.video == v.id) {
                        let dur = v.duration.map(|d| d as f64).or(player.as_ref().filter(|_| playing_here).and_then(|p| p.get_f64("duration"))).unwrap_or(c.end.max(36000.0));
                        let at = player.as_ref().filter(|_| playing_here).and_then(|p| p.get_f64("time-pos"));
                        ui.add_space(6.0);
                        egui::Frame::default().fill(tc().raised).corner_radius(rr(12)).inner_margin(Margin::same(12)).show(ui, |ui| {
                            ui.set_width(width - 24.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("✂  Make a clip").size(16.0).strong().color(tc().text));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button("✖").on_hover_text("Close").clicked() {
                                        act = Some(Act::ClipOpen(false));
                                    }
                                });
                            });
                            ui.add_space(4.0);
                            let time_edit = |ui: &mut egui::Ui, label: &str, t: &mut f64| {
                                ui.label(RichText::new(label).color(tc().sub));
                                ui.add(egui::DragValue::new(t).speed(0.1).range(0.0..=dur).custom_formatter(|n, _| fmt_clip_time(n)).custom_parser(parse_clip_time))
                                    .on_hover_text("Drag, or click and type a time like 1:23.5");
                                let now_btn = ui.add_enabled(at.is_some(), egui::Button::new("⏱ Set to now"));
                                if now_btn.on_hover_text("Use where the video is now").on_disabled_hover_text("Play the video first").clicked() {
                                    *t = at.unwrap_or(*t);
                                }
                            };
                            ui.horizontal(|ui| {
                                time_edit(ui, "Start", &mut c.start);
                                ui.add_space(14.0);
                                time_edit(ui, "End", &mut c.end);
                            });
                            let len = c.end - c.start;
                            let max = if c.gif { 30.0 } else { 600.0 };
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Save as").color(tc().sub));
                                if ui.selectable_label(!c.gif, " 🎬 Video (MP4) ").clicked() {
                                    c.gif = false;
                                }
                                if ui.selectable_label(c.gif, " 🖼 GIF ").clicked() {
                                    c.gif = true;
                                }
                                ui.add_space(14.0);
                                let (text, col) = if len < 0.5 {
                                    ("The end has to be after the start".to_string(), tc().error)
                                } else if len > max {
                                    (format!("{} long (the most is {})", fmt_duration(len as u64), if c.gif { "30 seconds for a GIF" } else { "10 minutes" }), tc().error)
                                } else {
                                    (format!("{} long", fmt_clip_time(len)), tc().sub)
                                };
                                ui.label(RichText::new(text).color(col));
                            });
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                if ui.button(" ▶ Preview ").on_hover_text("Play just this part").clicked() {
                                    act = Some(Act::ClipPreview);
                                }
                                let ok = (0.5..=max).contains(&len) && !c.busy;
                                let save = egui::Button::new(RichText::new(" 💾  Save clip ").color(tc().bg)).fill(tc().link);
                                if ui.add_enabled(ok, save).clicked() {
                                    act = Some(Act::ClipSave);
                                }
                                if c.busy {
                                    ui.spinner();
                                    ui.label(RichText::new(if c.gif { "Making the GIF…" } else { "Saving the clip…" }).color(tc().sub));
                                }
                                match &c.result {
                                    Some(Ok(path)) if !c.busy => {
                                        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                                        ui.label(RichText::new(format!("✔ Saved “{name}”")).color(tc().text));
                                        if ui.button("📂 Open folder").clicked() {
                                            if let Some(d) = path.parent() {
                                                os::open(d);
                                            }
                                        }
                                    }
                                    Some(Err(e)) if !c.busy => {
                                        ui.label(RichText::new(format!("⚠ Couldn't save the clip: {e}")).color(tc().error));
                                    }
                                    _ => {}
                                }
                            });
                        });
                    }

                    // ----- Transcript -----
                    if let Some(t) = transcript.as_mut().filter(|t| t.video == v.id) {
                        let subs = details.map(|d| d.media.subs.clone()).unwrap_or_default();
                        let at = player.as_ref().filter(|_| playing_here).and_then(|p| p.get_f64("time-pos"));
                        ui.add_space(6.0);
                        egui::Frame::default().fill(tc().raised).corner_radius(rr(12)).inner_margin(Margin::same(12)).show(ui, |ui| {
                            ui.set_width(width - 24.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("📜  Transcript").size(16.0).strong().color(tc().text));
                                ui.add_space(10.0);
                                if subs.len() > 1 {
                                    let current = subs.iter().find(|s| s.lang == t.lang).map(|s| s.name.clone()).unwrap_or_default();
                                    egui::ComboBox::from_id_salt("transcript_lang").selected_text(current).show_ui(ui, |ui| {
                                        for s in &subs {
                                            if ui.selectable_label(s.lang == t.lang, &s.name).clicked() && s.lang != t.lang {
                                                act = Some(Act::Transcript(Some(s.lang.clone())));
                                            }
                                        }
                                    });
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button("✖").on_hover_text("Close").clicked() {
                                        act = Some(Act::Transcript(None));
                                    }
                                    ui.add(egui::TextEdit::singleline(&mut t.search).hint_text("🔍 Search the transcript").desired_width(220.0));
                                });
                            });
                            ui.add_space(4.0);
                            match &t.lines {
                                None => {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label(RichText::new("Loading the transcript…").color(tc().sub));
                                    });
                                }
                                Some(Err(e)) => {
                                    ui.label(RichText::new(format!("⚠ Couldn't load the transcript: {e}")).color(tc().error));
                                }
                                Some(Ok(lines)) => {
                                    let q = t.search.trim().to_lowercase();
                                    let cur = at.and_then(|a| lines.iter().rposition(|(s, _)| *s <= a + 0.25));
                                    let shown: Vec<usize> = (0..lines.len()).filter(|i| q.is_empty() || lines[*i].1.to_lowercase().contains(&q)).collect();
                                    if !q.is_empty() {
                                        ui.label(RichText::new(format!("{} line{} found", shown.len(), if shown.len() == 1 { "" } else { "s" })).size(12.5).color(tc().sub));
                                    }
                                    let follow = cur != t.last_cur && q.is_empty();
                                    let area = egui::ScrollArea::vertical().max_height(320.0).min_scrolled_height(320.0).auto_shrink([false, true]).id_salt(("transcript", &t.video)).show(ui, |ui| {
                                        let mut hovered = false;
                                        for &i in &shown {
                                            let (start, words) = &lines[i];
                                            let on = cur == Some(i);
                                            let row = egui::Frame::default()
                                                .fill(if on { tc().hover } else { Color32::TRANSPARENT })
                                                .corner_radius(rr(6))
                                                .inner_margin(Margin::symmetric(6, 3))
                                                .show(ui, |ui| {
                                                    ui.set_width(width - 50.0);
                                                    ui.horizontal_top(|ui| {
                                                        ui.add_sized([58.0, 18.0], egui::Label::new(RichText::new(fmt_duration(*start as u64)).monospace().color(tc().link)));
                                                        let col = if on { tc().text } else { tc().text.gamma_multiply(0.85) };
                                                        ui.add(egui::Label::new(RichText::new(words).size(14.0).color(col)).wrap());
                                                    });
                                                })
                                                .response;
                                            let row = ui.interact(row.rect, ui.id().with(("tline", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                                            hovered |= row.hovered();
                                            if row.clicked() {
                                                act = Some(Act::Chapter(*start));
                                            }
                                            if on && follow {
                                                row.scroll_to_me(Some(Align::Center));
                                            }
                                        }
                                        hovered
                                    });
                                    let _ = area;
                                    t.last_cur = cur;
                                }
                            }
                        });
                    }

                    // ----- Chapters -----
                    let chapters = w.details.as_ref().and_then(|d| d.as_ref().ok()).map(|d| d.media.chapters.clone()).unwrap_or_default();
                    if !chapters.is_empty() {
                        ui.add_space(14.0);
                        ui.label(RichText::new("Chapters").size(18.0).color(tc().text).strong());
                        ui.add_space(2.0);
                        let at = player.as_ref().filter(|_| playing_here).and_then(|p| p.get_f64("time-pos"));
                        let current = at.and_then(|t| chapter_at(&chapters, t)).map(|c| c.start);
                        egui::Frame::default().fill(tc().raised).corner_radius(rr(12)).inner_margin(Margin::symmetric(8, 6)).show(ui, |ui| {
                            ui.set_width(width - 16.0);
                            for c in &chapters {
                                let on = current == Some(c.start);
                                let r = ui.horizontal(|ui| {
                                    let t = RichText::new(format!("{:>6}", fmt_duration(c.start as u64))).monospace().color(tc().link);
                                    let a = ui.add(egui::Label::new(t).sense(Sense::click()));
                                    let title = RichText::new(&c.title).color(if on { tc().accent } else { tc().text });
                                    let b = ui.add(egui::Label::new(if on { title.strong() } else { title }).sense(Sense::click()));
                                    a.clicked() || b.clicked()
                                });
                                if r.inner {
                                    act = Some(Act::Chapter(c.start));
                                }
                                r.response.on_hover_cursor(egui::CursorIcon::PointingHand);
                            }
                        });
                    }

                    // ----- Comments -----
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Comments").size(18.0).color(tc().text).strong());
                        ui.add_space(16.0);
                        ui.label(RichText::new("Sort by").color(tc().sub));
                        if ui.selectable_label(!w.comments_new, "Top").clicked() && w.comments_new {
                            act = Some(Act::CommentSort(false));
                        }
                        if ui.selectable_label(w.comments_new, "Newest").clicked() && !w.comments_new {
                            act = Some(Act::CommentSort(true));
                        }
                    });
                    ui.add_space(4.0);
                    // "Add a comment" box
                    match &me {
                        Some(a) => {
                            ui.horizontal_top(|ui| {
                                round_photo(ui, thumbs, &a.photo, a.display_name(), 40.0, now);
                                ui.vertical(|ui| {
                                    emoji_edit(ui, comment_text, true, 14.0, |e| e.hint_text("Add a comment…").desired_rows(1).desired_width(width - 60.0).margin(Margin::symmetric(10, 8)));
                                    ui.horizontal(|ui| {
                                        emoji_picker(ui, "comment", comment_text, &[], "");
                                        if comment_text.trim().is_empty() {
                                            return;
                                        }
                                        {
                                            if comment_busy {
                                                ui.spinner();
                                                ui.label(RichText::new("Posting…").color(tc().sub));
                                            } else {
                                                let post = egui::Button::new(RichText::new(" Comment ").color(tc().bg)).fill(tc().link);
                                                if ui.add(post).clicked() {
                                                    act = Some(Act::Comment(comment_text.trim().to_string()));
                                                }
                                                if ui.button(" Cancel ").clicked() {
                                                    comment_text.clear();
                                                }
                                            }
                                        }
                                    });
                                });
                            });
                        }
                        None => {
                            ui.label(RichText::new("Sign in to add a comment.").color(tc().sub));
                        }
                    }
                    ui.add_space(10.0);
                    match &mut w.comments {
                        None => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new("Loading comments…").color(tc().sub));
                            });
                        }
                        Some(Err(e)) => {
                            ui.label(RichText::new(format!("⚠ Couldn't load comments: {e}")).color(tc().error));
                        }
                        Some(Ok(page)) => {
                            if page.off {
                                ui.label(RichText::new("Comments are turned off for this video.").color(tc().sub));
                            } else if page.comments.is_empty() {
                                ui.label(RichText::new("No comments yet.").color(tc().sub));
                            }
                            for c in page.comments.iter_mut() {
                                if is_blocked(&c.channel, "") {
                                    continue;
                                }
                                comment_ui(ui, c, None, thumbs, now, signed, &mut cacts);
                            }
                            if page.more.is_some() {
                                if w.more_loading {
                                    ui.spinner();
                                } else if ui.button(" Show more comments ").clicked() {
                                    cacts.push(CommentAct::LoadMore);
                                }
                            }
                        }
                    }
                    ui.add_space(30.0);
                });
            });
        });
        if chat.is_some() {
            self.chat = chat;
        }

        match act {
            Some(Act::Chat(a)) => self.chat_act(a, ctx),
            Some(Act::Back) => self.page = self.prev_page,
            Some(Act::Play) => {
                if let Some(v) = self.watch.as_ref().map(|w| w.video.clone()) {
                    let in_queue = self.queue.iter().position(|x| x.id == v.id);
                    match (self.queue_name.clone(), in_queue) {
                        (Some(name), Some(i)) => {
                            let list = self.queue.clone();
                            self.play_in_playlist(&list, i, &name);
                        }
                        _ => {
                            let list = if v.short && !self.queue.is_empty() { self.queue.clone() } else { vec![v.clone()] };
                            let i = list.iter().position(|x| x.id == v.id).unwrap_or(0);
                            self.play(&list, i);
                        }
                    }
                }
            }
            Some(Act::Like(l)) => self.set_like(l, ctx),
            Some(Act::Subscribe(s)) => self.set_subscribed(s, ctx),
            Some(Act::Channel(url, name)) => self.open_channel(&url, &name, ctx),
            Some(Act::Save) => self.open_save(ctx),
            Some(Act::Download(k)) => {
                if let Some(v) = self.watch.as_ref().map(|w| w.video.clone()) {
                    let title = details_title(&self.watch);
                    let v = Video { title: if v.title.is_empty() { title } else { v.title }, ..v };
                    self.start_download(v, k, ctx);
                }
            }
            Some(Act::Player(a)) => self.player_act(a, ctx),
            Some(Act::QueueToggle) => self.queue_open = !self.queue_open,
            Some(Act::CommentSort(newest)) => {
                if let Some(w) = self.watch.as_mut() {
                    w.comments_new = newest;
                    w.comments = None;
                    let cookies = self.config.current().map(|a| a.cookie_file.clone());
                    let (tx, c, vid) = (self.tx.clone(), ctx.clone(), w.video.id.clone());
                    thread::spawn(move || {
                        let r = fetch_comments(cookies, &vid, newest.then(|| "sort:new".to_string()));
                        let _ = tx.send(Msg::Comments(vid, r, false));
                        c.request_repaint();
                    });
                }
            }
            Some(Act::QueueJump(i)) => {
                if let Some(name) = self.queue_name.clone() {
                    let list = self.queue.clone();
                    self.play_in_playlist(&list, i, &name);
                    self.open_watch(list[i].clone(), ctx);
                }
            }
            Some(Act::QueueRemove(i)) => {
                if i != self.queue_pos && i < self.queue.len() {
                    self.queue.remove(i);
                    if i < self.queue_pos {
                        self.queue_pos -= 1;
                    }
                }
            }
            Some(Act::Chapter(t)) => {
                let here = self.now_playing.as_ref().map(|v| &v.id) == self.watch.as_ref().map(|w| &w.video.id);
                if here {
                    self.player_act(PlayerAct::Seek(t), ctx);
                } else if let Some(v) = self.watch.as_ref().map(|w| w.video.clone()) {
                    self.next_start = Some(t);
                    self.play(&[v], 0);
                }
            }
            Some(Act::Short(d)) => self.step_short(d, ctx),
            Some(Act::Comment(t)) => self.post_comment(t, ctx),
            Some(Act::Transcript(lang)) => self.open_transcript(lang, ctx),
            Some(Act::ClipOpen(on)) => {
                if !on {
                    self.clip = None;
                } else if let Some(v) = self.watch.as_ref().map(|w| w.video.clone()) {
                    let here = self.now_playing.as_ref().map(|n| &n.id) == Some(&v.id);
                    let pos = if here { self.player.as_ref().and_then(|p| p.get_f64("time-pos")).unwrap_or(0.0) } else { 0.0 };
                    let dur = v.duration.map(|d| d as f64).or(if here { self.player.as_ref().and_then(|p| p.get_f64("duration")) } else { None }).unwrap_or(pos + 10.0);
                    let start = (pos * 10.0).round() / 10.0;
                    self.clip = Some(Clip { video: v.id, start, end: (start + 10.0).min(dur), gif: false, busy: false, result: None, preview: false });
                }
            }
            Some(Act::ClipPreview) => {
                if let Some(start) = self.clip.as_ref().map(|c| c.start) {
                    if let Some(c) = self.clip.as_mut() {
                        c.preview = true;
                    }
                    let here = self.now_playing.as_ref().map(|v| &v.id) == self.watch.as_ref().map(|w| &w.video.id);
                    if here {
                        self.player_act(PlayerAct::Seek(start), ctx);
                        if let Some(p) = &self.player {
                            p.set("pause", "no");
                        }
                    } else if let Some(v) = self.watch.as_ref().map(|w| w.video.clone()) {
                        self.next_start = Some(start);
                        self.play(&[v], 0);
                    }
                }
            }
            Some(Act::ClipSave) => {
                let title = details_title(&self.watch);
                if let (Some(c), Some(w)) = (self.clip.as_mut(), self.watch.as_ref()) {
                    c.busy = true;
                    c.result = None;
                    let local = self.downloads.iter().find_map(|d| match &d.state {
                        DlState::Done(f) if d.video.id == w.video.id => Some(f.clone()),
                        _ => None,
                    });
                    let mut v = w.video.clone();
                    if let Some(f) = local {
                        v.file = f;
                    }
                    let title = if title.is_empty() { v.title.clone() } else { title };
                    let (start, end, gif) = (c.start, c.end, c.gif);
                    let cookies = self.config.current().map(|a| a.cookie_file.clone());
                    let (tx, cx) = (self.tx.clone(), ctx.clone());
                    thread::spawn(move || {
                        let r = make_clip(&v, &title, start, end, gif, cookies);
                        let _ = tx.send(Msg::ClipDone(v.id.clone(), r));
                        cx.request_repaint();
                    });
                }
            }
            None => {}
        }
        for a in cacts {
            self.comment_act(a, ctx);
        }
    }

    /// Keep Discord's status in step with what's playing.
    fn discord_tick(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let id = std::env::var("RUSTYTUBE_DISCORD_TEST_ID").ok().unwrap_or_else(|| if !self.config.discord_on {
            String::new()
        } else if self.config.discord_id.is_empty() {
            DISCORD_APP_ID.to_string()
        } else {
            self.config.discord_id.clone()
        });
        let p = self.now_playing.clone().filter(|_| !id.is_empty()).and_then(|v| {
            let pl = self.player.as_ref()?;
            let pos = pl.get_f64("time-pos").unwrap_or(0.0);
            let dur = pl.get_f64("duration").unwrap_or(0.0);
            let watch = self.watch.as_ref().filter(|w| w.video.id == v.id).and_then(|w| w.details.as_ref()).and_then(|d| d.as_ref().ok());
            let title = if v.title.is_empty() { watch.map(|d| d.title.clone()).unwrap_or_default() } else { v.title.clone() };
            let channel = if v.channel.is_empty() { watch.map(|d| d.channel.clone()).unwrap_or_default() } else { v.channel.clone() };
            let start = unix_ms() - (pos * 1000.0) as i64;
            Some(Presence {
                live: self.media_cache.get(&v.id).is_some_and(|m| m.live),
                paused: pl.get_flag("pause").unwrap_or(false),
                start_ms: start / 5000 * 5000, // rounded, so small wobbles don't count as changes
                end_ms: (start + (dur * 1000.0) as i64) / 5000 * 5000,
                id: v.id,
                title,
                channel: if channel.is_empty() { "YouTube".into() } else { channel },
            })
        });
        if p.as_ref().is_some_and(|p| p.title.is_empty()) {
            return; // wait until the title has loaded
        }
        let want = (id, p);
        let same = self.discord_sent.as_ref().is_some_and(|(i, p)| {
            *i == want.0
                && match (p, &want.1) {
                    (Some(a), Some(b)) => a.id == b.id && a.paused == b.paused && a.title == b.title && (a.start_ms - b.start_ms).abs() <= 5000,
                    (None, None) => true,
                    _ => false,
                }
        });
        if !same && now - self.discord_at > 2.0 {
            // Nothing to tell Discord while it's off and was never on.
            if !(want.0.is_empty() && self.discord_sent.is_none()) {
                let _ = self.discord.send(want.clone());
            }
            self.discord_sent = Some(want);
            self.discord_at = now;
        }
    }

    /// The video playing now, its title, position and paused state (for Watch together).
    fn together_state(&self) -> Option<(Video, String, f64, bool)> {
        let v = self.now_playing.clone()?;
        let p = self.player.as_ref()?;
        let pos = p.get_f64("time-pos")?;
        let title = if v.title.is_empty() { self.watch.as_ref().filter(|w| w.video.id == v.id).and_then(|w| w.details.as_ref()).and_then(|d| d.as_ref().ok()).map(|d| d.title.clone()).unwrap_or_default() } else { v.title.clone() };
        Some((v, title, pos, p.get_flag("pause").unwrap_or(false)))
    }

    fn together_start(&mut self, code: Option<String>, ctx: &egui::Context) {
        let code = code.unwrap_or_else(|| random_text(10));
        self.together = Some(Together::join(&code, &self.config.together_name, &self.config.together_server, self.tx.clone(), ctx.clone()));
        let now = ctx.input(|i| i.time);
        self.snack = Some((format!("👥 You're in room {code}. Share the code so friends can join."), now));
    }

    fn together_leave(&mut self) {
        if let Some(t) = self.together.take() {
            t.say("bye", None);
        }
    }

    /// Watch together: notice what you do (play, pause, skip, change video) and tell the room.
    fn together_tick(&mut self, ctx: &egui::Context) {
        if self.together.is_none() {
            return;
        }
        let now = ctx.input(|i| i.time);
        let state = self.together_state();
        // A friend's pause/play for a video that was still loading.
        if let (Some(w), Some((v, _, my_pos, my_paused))) = (self.together.as_ref().and_then(|t| t.want.clone()), &state) {
            if *v.id == w.video && now >= w.next_check {
                let target = w.pos + if w.paused { 0.0 } else { ((unix_ms() - w.at_ms).clamp(0, 60_000) as f64) / 1000.0 };
                let err = target - my_pos;
                let t = self.together.as_mut().unwrap();
                if let Some(p) = &self.player {
                    if *my_paused != w.paused {
                        p.set("pause", if w.paused { "yes" } else { "no" });
                    }
                    let close = if w.paused { 0.15 } else { 0.5 };
                    if err.abs() > close && w.tries < 4 {
                        // After a skip, what's still missing is roughly how long skipping takes: aim that much further.
                        let lead = if w.tries > 0 && !w.paused { (w.lead + err).clamp(0.0, 4.0) } else { w.lead };
                        p.command(&["seek", &format!("{:.2}", target + if w.paused { 0.0 } else { lead }), "absolute"]);
                        t.want = Some(SyncTo { tries: w.tries + 1, next_check: now + 3.0, lead, ..w });
                    } else {
                        t.want = None;
                    }
                }
                t.applying_until = now + 3.5;
            }
        }
        // Hidden test options: RUSTYTUBE_TOGETHER_PAUSE_AT=seconds pauses once, then plays again 8 s later; PROFILE logs the position.
        if let (Some(at), Some(p)) = (std::env::var("RUSTYTUBE_TOGETHER_PAUSE_AT").ok().and_then(|a| a.parse::<f64>().ok()), &self.player) {
            if now > at && !QUEUE_TEST_REWOUND.swap(true, Ordering::Relaxed) {
                p.set("pause", "yes");
            }
            if now > at + 8.0 && !QUEUE_TEST_TRANSLATED.swap(true, Ordering::Relaxed) {
                p.set("pause", "no");
            }
        }
        if std::env::var_os("RUSTYTUBE_PROFILE").is_some() {
            eprintln!("PROFILE together {} {:?}", unix_ms(), state.as_ref().map(|(v, _, pos, paused)| (v.id.clone(), *pos, *paused)));
        }
        let t = self.together.as_mut().unwrap();
        ctx.request_repaint_after(Duration::from_millis(500));
        let changed = match (&state, &t.last) {
            (Some((v, _, pos, paused)), Some((lv, lp, lpos, lat))) => {
                let expect = if *lp { *lpos } else { lpos + (now - lat) };
                v.id != *lv || paused != lp || (pos - expect).abs() > 2.5
            }
            (Some(_), None) => true,
            _ => false,
        };
        t.last = state.as_ref().map(|(v, _, pos, paused)| (v.id.clone(), *paused, *pos, now));
        if changed && now > t.applying_until && t.connected {
            t.pending = true;
        }
        // Tell the room (at most once a second, so dragging the seek bar doesn't flood it).
        let send_state = t.pending && now - t.last_send >= 1.0;
        let beat = now - t.last_beat > 20.0 && t.connected;
        if send_state || beat {
            let kind = if send_state { "state" } else { "beat" };
            t.say(kind, state.as_ref().map(|(v, title, pos, paused)| (v, title.as_str(), *pos, *paused)));
            if send_state {
                t.pending = false;
                t.last_send = now;
            }
            t.last_beat = now;
        }
        // People who went quiet have left.
        let gone: Vec<String> = t.members.iter().filter(|(_, (_, at))| now - at > 65.0).map(|(k, _)| k.clone()).collect();
        for k in gone {
            if let Some((name, _)) = t.members.remove(&k) {
                self.snack = Some((format!("👥 {name} left the room"), now));
            }
        }
    }

    /// A message from someone in the room.
    fn together_in(&mut self, code: String, m: serde_json::Value, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let Some(t) = self.together.as_mut().filter(|t| t.code == code) else { return };
        let from = m["from"].as_str().unwrap_or_default().to_string();
        if from.is_empty() || from == t.me {
            return; // our own message coming back
        }
        let name: String = m["name"].as_str().unwrap_or("Someone").chars().take(24).collect();
        let kind = m["k"].as_str().unwrap_or_default();
        if kind == "bye" {
            if t.members.remove(&from).is_some() {
                self.snack = Some((format!("👥 {name} left the room"), now));
            }
            return;
        }
        let new = t.members.insert(from, (name.clone(), now)).is_none();
        if new {
            self.snack = Some((format!("👥 {name} joined the room"), now));
        }
        let mine = self.together_state();
        if kind == "hello" || (new && kind != "state") {
            // Someone new: tell them what we're watching.
            if let (Some(t), Some((v, title, pos, paused))) = (self.together.as_ref(), &mine) {
                t.say("state", Some((v, title, *pos, *paused)));
            }
            if kind == "hello" {
                return;
            }
        }
        let Some(vid) = m["v"].as_str().filter(|v| !v.is_empty()).map(String::from) else { return };
        // A heartbeat only matters if we aren't watching anything yet (just joined).
        if kind == "beat" && mine.is_some() {
            return;
        }
        let paused = m["paused"].as_bool().unwrap_or(false);
        let sent_ms = m["ts"].as_i64().unwrap_or_else(unix_ms);
        let pos = m["pos"].as_f64().unwrap_or(0.0) + if paused { 0.0 } else { ((unix_ms() - sent_ms).clamp(0, 10_000) as f64) / 1000.0 };
        let t = self.together.as_mut().unwrap();
        t.applying_until = now + 2.5;
        match mine {
            Some((v, _, _, my_paused)) if v.id == vid => {
                let lead = t.want.as_ref().map_or(1.2, |w| w.lead);
                t.want = Some(SyncTo { video: vid, paused, pos, at_ms: unix_ms(), tries: 0, next_check: now, lead });
                if kind == "state" {
                    let what = if paused { "paused" } else if my_paused { "pressed play" } else { "skipped" };
                    self.snack = Some((format!("👥 {name} {what}"), now));
                }
            }
            _ => {
                // They're on another video: go there too.
                let title = m["title"].as_str().unwrap_or_default().to_string();
                let channel = m["channel"].as_str().unwrap_or_default().to_string();
                let v = Video { id: vid.clone(), title: title.clone(), channel, channel_url: String::new(), duration: None, views: None, short: false, file: String::new(), live: false };
                t.want = Some(SyncTo { video: vid.clone(), paused, pos, at_ms: unix_ms(), tries: 0, next_check: now, lead: 1.2 });
                t.last = None;
                self.next_start = Some(pos);
                self.play(std::slice::from_ref(&v), 0);
                self.open_watch(v, ctx);
                self.snack = Some((format!("👥 {name} is watching {}", if title.is_empty() { "a video".into() } else { format!("“{title}”") }), now));
            }
        }
    }

    /// The Watch together window.
    fn together_window(&mut self, ctx: &egui::Context) {
        if !self.together_open {
            return;
        }
        let mut open = true;
        let mut act: Option<u8> = None; // 1 start, 2 join, 3 leave
        egui::Window::new("👥  Watch together").open(&mut open).collapsible(false).resizable(false).default_width(380.0).show(ctx, |ui| {
            ui.set_width(380.0);
            match &self.together {
                None => {
                    ui.label(RichText::new("Watch videos in sync with friends: when anyone plays, pauses, skips or picks another video, everyone's RustyTube does the same.").color(tc().text));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Your nickname").color(tc().sub));
                        if ui.add(egui::TextEdit::singleline(&mut self.config.together_name).hint_text("what friends see").desired_width(180.0)).lost_focus() {
                            self.config.save();
                        }
                    });
                    ui.add_space(8.0);
                    if ui.add(egui::Button::new(RichText::new("  ➕ Start a room  ").color(tc().bg)).fill(tc().link)).clicked() {
                        act = Some(1);
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new("Or join a friend's room:").color(tc().sub));
                    ui.horizontal(|ui| {
                        let r = ui.add(egui::TextEdit::singleline(&mut self.together_code).hint_text("room code").desired_width(180.0).font(egui::TextStyle::Monospace));
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let ok = self.together_code.trim().len() >= 4;
                        if (ui.add_enabled(ok, egui::Button::new(" Join ")).clicked() || enter) && ok {
                            act = Some(2);
                        }
                    });
                    ui.add_space(6.0);
                    let server = if self.config.together_server.trim().is_empty() { "ntfy.sh" } else { self.config.together_server.trim() };
                    ui.label(RichText::new(format!("Rooms go through {server}, a free relay server. Only people with the code can join.")).size(12.0).color(tc().sub));
                }
                Some(t) => {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Room code").color(tc().sub));
                        ui.label(RichText::new(&t.code).monospace().size(20.0).strong().color(tc().text));
                        if ui.button("📋 Copy").clicked() {
                            ctx.copy_text(t.code.clone());
                        }
                    });
                    ui.label(RichText::new("Send the code to your friends. They click 👥 in RustyTube, paste it and press Join.").size(12.5).color(tc().sub));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("●").color(if t.connected { rgb(60, 200, 90) } else { rgb(240, 190, 40) }));
                        ui.label(RichText::new(if t.connected { "Connected" } else { "Connecting…" }).color(tc().text));
                    });
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("In the room ({})", t.members.len() + 1)).strong().color(tc().text));
                    ui.label(RichText::new(format!("  •  {} (you)", t.name)).color(tc().text));
                    let mut names: Vec<&String> = t.members.values().map(|(n, _)| n).collect();
                    names.sort();
                    for n in names {
                        ui.label(RichText::new(format!("  •  {n}")).color(tc().text));
                    }
                    if t.members.is_empty() {
                        ui.label(RichText::new("  Waiting for friends to join…").color(tc().sub));
                    }
                    ui.add_space(8.0);
                    if ui.button("  🚪 Leave the room  ").clicked() {
                        act = Some(3);
                    }
                    let _ = &t.server;
                }
            }
        });
        self.together_open = open;
        match act {
            Some(1) => self.together_start(None, ctx),
            Some(2) => {
                let code: String = self.together_code.trim().to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
                self.together_start(Some(code), ctx);
                self.together_code.clear();
            }
            Some(3) => self.together_leave(),
            _ => {}
        }
    }

    /// Open the transcript (`Some("")` = the best language), switch its language, or close it (`None`).
    fn open_transcript(&mut self, lang: Option<String>, ctx: &egui::Context) {
        let Some(lang) = lang else {
            self.transcript = None;
            return;
        };
        let Some(w) = self.watch.as_ref() else { return };
        let subs = w.details.as_ref().and_then(|d| d.as_ref().ok()).map(|d| d.media.subs.clone()).unwrap_or_default();
        let track = if lang.is_empty() { pick_track(&subs) } else { subs.iter().find(|s| s.lang == lang) };
        let Some(track) = track.cloned() else { return };
        let vid = w.video.id.clone();
        self.transcript = Some(Transcript { video: vid.clone(), lang: track.lang.clone(), lines: None, search: String::new(), last_cur: None });
        let (tx, c) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            let r = fetch_transcript(&track.url);
            let _ = tx.send(Msg::Transcript(vid, track.lang, r));
            c.request_repaint();
        });
    }

    /// While previewing a clip, stop at its end.
    fn clip_tick(&mut self, ctx: &egui::Context) {
        let Some(c) = self.clip.as_mut().filter(|c| c.preview) else { return };
        if self.now_playing.as_ref().map(|v| &v.id) != Some(&c.video) {
            return;
        }
        let Some(p) = &self.player else { return };
        if let Some(pos) = p.get_f64("time-pos") {
            if pos >= c.end || pos < c.start - 1.0 {
                if pos >= c.end {
                    p.set("pause", "yes");
                }
                c.preview = false;
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
    }

    /// Keyboard shortcuts for the player (only when you're not typing in a text box).
    fn player_keys(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() || self.now_playing.is_none() || !(self.page == Page::Watch || self.fullscreen || self.pip.is_some()) {
            return;
        }
        use egui::{Key, Modifiers};
        let pressed = |k: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if self.pip.is_some() && pressed(Key::Escape) {
            self.set_pip(false, ctx);
        }
        if pressed(Key::I) {
            self.player_act(PlayerAct::Pip, ctx);
        }
        if pressed(Key::C) {
            // Subtitles on/off.
            let lang = if self.extras(false).sub.is_empty() {
                let subs = self.now_playing.as_ref().and_then(|v| self.media_cache.get(&v.id)).map(|m| m.subs.clone()).unwrap_or_default();
                let want = if self.config.subs.is_empty() { "en".to_string() } else { self.config.subs.clone() };
                pick_sub(&subs, &want).or(subs.first()).map(|t| t.lang.clone()).unwrap_or_default()
            } else {
                String::new()
            };
            self.player_act(PlayerAct::Subs(lang), ctx);
        }
        let faster = pressed(Key::CloseBracket) || ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Period));
        let slower = pressed(Key::OpenBracket) || ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Comma));
        if let (Some(p), true) = (&self.player, faster || slower) {
            let s = p.get_f64("speed").unwrap_or(1.0) + if faster { 0.25 } else { -0.25 };
            p.set("speed", &format!("{}", s.clamp(0.25, 2.0)));
        }
        if self.fullscreen && pressed(Key::Escape) {
            self.player_act(PlayerAct::Fullscreen, ctx);
        }
        if pressed(Key::F) {
            self.player_act(PlayerAct::Fullscreen, ctx);
        }
        if !self.queue.is_empty() {
            if pressed(Key::ArrowDown) {
                self.step_short(1, ctx);
            }
            if pressed(Key::ArrowUp) {
                self.step_short(-1, ctx);
            }
        }
        let Some(p) = &self.player else { return };
        if pressed(Key::Space) || pressed(Key::K) {
            p.command(&["cycle", "pause"]);
        }
        if pressed(Key::M) {
            p.command(&["cycle", "mute"]);
        }
        for (key, secs) in [(Key::ArrowLeft, "-5"), (Key::ArrowRight, "5"), (Key::J, "-10"), (Key::L, "10")] {
            if pressed(key) {
                p.command(&["seek", secs, "relative"]);
            }
        }
    }

    /// Buttons on the player that need the whole app.
    fn player_act(&mut self, a: PlayerAct, ctx: &egui::Context) {
        match a {
            PlayerAct::Fullscreen => {
                self.fullscreen = !self.fullscreen;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
            }
            PlayerAct::PopOut => {
                if let (Some(v), Some(p)) = (self.now_playing.clone(), &self.player) {
                    let start = p.get_f64("time-pos");
                    p.set("pause", "yes");
                    self.play_external(&[v], 0, start);
                }
            }
            PlayerAct::Pip => {
                let on = self.pip.is_none();
                self.set_pip(on, ctx);
            }
            PlayerAct::Quality(q) => {
                self.config.quality = q;
                self.config.save();
                if let (Some(p), Some(v)) = (&self.player, self.now_playing.clone()) {
                    if v.file.is_empty() && !self.playing_audio_only {
                        // Reload at the same spot in the new quality.
                        let t = p.get_f64("time-pos").unwrap_or(0.0);
                        p.set("ytdl-format", &video_format(q));
                        p.set("start", &format!("{t:.1}"));
                        p.command(&["loadfile", &v.url(), "replace"]);
                    }
                }
            }
            PlayerAct::Subs(lang) => {
                self.config.subs = lang.clone();
                self.config.save();
                if let (Some(p), Some(v)) = (&self.player, &self.now_playing) {
                    if lang.is_empty() {
                        p.set("sid", "no");
                    } else if let Some(t) = self.media_cache.get(&v.id).and_then(|m| pick_sub(&m.subs, &lang)) {
                        p.command(&["sub-add", &t.url, "select", &t.name, &t.lang]);
                    }
                }
            }
            PlayerAct::Sponsor(on) => {
                self.config.sponsorblock_off = !on;
                self.config.save();
                if let (true, Some(v)) = (on, self.now_playing.clone()) {
                    if v.file.is_empty() && !self.segments.contains_key(&v.id) {
                        let (tx, c, id) = (self.tx.clone(), ctx.clone(), v.id.clone());
                        thread::spawn(move || {
                            let segs = fetch_segments(&id);
                            let _ = tx.send(Msg::Sponsor(id, segs));
                            c.request_repaint();
                        });
                    }
                }
            }
            PlayerAct::Seek(t) => {
                if let Some(p) = &self.player {
                    p.command(&["seek", &format!("{t:.2}"), "absolute"]);
                    p.set("pause", "no");
                }
            }
            PlayerAct::Volume(v) => {
                self.config.volume = Some(v);
                self.config.save();
            }
            PlayerAct::Screenshot => {
                if let (Some(p), Some(v)) = (&self.player, &self.now_playing) {
                    let dir = pictures_dir().join("RustyTube");
                    let _ = std::fs::create_dir_all(&dir);
                    let t = p.get_f64("time-pos").unwrap_or(0.0) as u64;
                    let title = if v.title.is_empty() { details_title(&self.watch) } else { v.title.clone() };
                    let clean: String = title.chars().map(|c| if c == '/' || c.is_control() { ' ' } else { c }).take(80).collect();
                    let name = format!("{} {}m{:02}s.jpg", clean.trim(), t / 60, t % 60);
                    let path = dir.join(name);
                    p.set("screenshot-format", "jpg");
                    p.set("screenshot-jpeg-quality", "95");
                    let r = p.try_command(&["screenshot-to-file", &path.to_string_lossy(), "video"]);
                    if std::env::var_os("RUSTYTUBE_PROFILE").is_some() {
                        eprintln!("PROFILE screenshot {path:?}: {r:?} exists={}", path.exists());
                    }
                    let now = ctx.input(|i| i.time);
                    self.snack = Some((match r {
                        Ok(()) => "📷 Screenshot saved to Pictures/RustyTube".into(),
                        Err(e) => format!("Couldn't save the screenshot ({e})."),
                    }, now));
                }
            }
            PlayerAct::AutoplayCancel => self.autoplay = None,
            PlayerAct::LiveSeek(b) => {
                if let (Some(p), Some(v)) = (&self.player, self.now_playing.clone()) {
                    // Start the stream this many pieces from the newest.
                    let piece = self.media_cache.get(&v.id).map(|m| m.live_piece).filter(|p| *p > 0.2).unwrap_or(5.0);
                    let pieces = ((b / piece).round() as i64).max(3);
                    p.set("demuxer-lavf-o", &format!("live_start_index=-{pieces}"));
                    p.command(&["loadfile", &v.url(), "replace"]);
                    let now = ctx.input(|i| i.time);
                    self.live_track = Some(LiveTrack { id: v.id.clone(), behind0: b, wall: now, pos0: None, opts_set: true });
                    self.live_behind = Some(b);
                    let msg = if b < 1.0 { "🔴 Jumping to live…".to_string() } else { format!("⏪ Going back {}…", fmt_duration(b as u64)) };
                    self.snack = Some((msg, now));
                }
            }
            PlayerAct::AutoplayNow => {
                if let Some((next, _)) = self.autoplay.take() {
                    self.autoplay_go(next, ctx);
                }
            }
            PlayerAct::Ambient(on) => {
                self.config.ambient_off = !on;
                self.config.save();
            }
            PlayerAct::Toast => {
                if let (Some(t), Some(p)) = (self.toast.take(), &self.player) {
                    p.command(&["seek", &format!("{:.2}", t.back_to), "absolute"]);
                }
            }
        }
    }

    /// The "Sign in with Google" window.
    fn signin_window(&mut self, ctx: &egui::Context) {
        let mut open = self.signin_open;
        let mut start = false;
        egui::Window::new(RichText::new("Sign in with Google").size(18.0).color(tc().text))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(460.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(egui::Frame::window(&ctx.style()).fill(tc().window).inner_margin(Margin::same(20)))
            .show(ctx, |ui| {
                ui.set_max_width(460.0);
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(RichText::new(
                    "A separate Firefox window opens just for signing in. Sign in to your Google account \
                     there. RustyTube notices when you're done and closes that window itself.",
                ).color(tc().text));
                ui.label(RichText::new(
                    "RustyTube never sees your password. It keeps its own copy of the login (only you can read it), \
                     so it won't interfere with your normal browser. To add another account, sign in again \
                     with a different Google account.",
                ).size(12.5).color(tc().sub));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if self.signin_busy {
                        ui.spinner();
                        ui.label(RichText::new("Waiting for you to sign in…").color(tc().sub));
                        if ui.button("I've signed in").on_hover_text("Finish now (closes the sign-in window)").clicked() {
                            SIGNIN_DONE.store(true, Ordering::Relaxed);
                        }
                    } else {
                        let b = egui::Button::new(RichText::new("  Open sign-in window  ").color(tc().bg)).fill(tc().link);
                        if ui.add(b).clicked() {
                            start = true;
                        }
                    }
                });
                if !self.signin_msg.is_empty() {
                    let color = if self.signin_busy { tc().sub } else { tc().error };
                    ui.label(RichText::new(&self.signin_msg).color(color));
                }
            });
        self.signin_open = open || self.signin_busy; // keep it open while waiting
        if start {
            self.start_signin(ctx);
        }
    }

    /// Meta Quest: sign in with the login from RustyTube on your PC (Google blocks signing in inside apps).
    fn quest_signin_window(&mut self, ctx: &egui::Context) {
        if self.link_rx.is_none() {
            let (rx, stop) = link::start_receiving();
            self.link_rx = Some(rx);
            self.link_stop = Some(stop);
            self.signin_msg.clear();
        }
        let mut got = None;
        while let Some(ev) = self.link_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            match ev {
                link::Event::Code(c) => {
                    self.link_code = c;
                    self.signin_msg.clear();
                }
                link::Event::Done(l) => got = l,
                link::Event::Failed(e) => {
                    self.link_code.clear();
                    self.signin_msg = e;
                }
            }
        }
        if let Some(l) = got {
            self.link_stop = None;
            self.link_rx = None;
            self.link_code.clear();
            self.signin_finished(save_sent_login(&l), ctx);
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(300));
        let ip = link::local_ip().unwrap_or_else(|| "(not on Wi-Fi?)".into());
        let mut open = self.signin_open;
        let mut use_file = false;
        egui::Window::new(RichText::new("Sign in").size(18.0).color(tc().text))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(egui::Frame::window(&ctx.style()).fill(tc().window).inner_margin(Margin::same(20)))
            .show(ctx, |ui| {
                ui.set_max_width(520.0);
                ui.spacing_mut().item_spacing.y = 8.0;
                if self.link_code.is_empty() {
                    ui.label(RichText::new("Google doesn't allow signing in inside apps, so RustyTube on your PC sends your login here:").color(tc().text));
                    ui.label(RichText::new("1.  On your PC, open RustyTube and sign in.").color(tc().text));
                    ui.label(RichText::new("2.  Click your account picture (top right) → 📱 Send my login to my Quest.").color(tc().text));
                    ui.label(RichText::new("3.  Type this address there:").color(tc().text));
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(&ip).size(34.0).strong().color(tc().accent));
                    });
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Waiting for your PC… (both need to be on the same Wi-Fi)").size(13.0).color(tc().sub));
                    });
                } else {
                    ui.label(RichText::new("Your PC is connected. Check that it shows this number:").color(tc().text));
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(&self.link_code).size(40.0).strong().color(tc().accent));
                    });
                    ui.label(RichText::new("If it matches, click \"Numbers match\" on your PC. If not, click Cancel there.").color(tc().sub));
                }
                if !self.signin_msg.is_empty() {
                    ui.label(RichText::new(&self.signin_msg).color(tc().error));
                }
                ui.separator();
                ui.label(RichText::new(format!(
                    "No PC version? Put a cookies.txt file (from a browser extension) in this folder on the Quest with SideQuest:\n{}",
                    quest_cookie_file().display()
                )).size(12.5).color(tc().sub));
                if ui.button("Use cookies.txt").clicked() {
                    use_file = true;
                }
            });
        self.signin_open = open;
        if use_file && !self.signin_busy {
            let path = quest_cookie_file();
            if !path.exists() {
                self.signin_msg = "There's no cookies.txt in that folder yet.".into();
            } else {
                self.signin_busy = true;
                self.signin_msg.clear();
                let (tx, c) = (self.tx.clone(), ctx.clone());
                thread::spawn(move || {
                    let r = std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|cookies| {
                        let _ = std::fs::remove_file(&path); // don't leave the login lying around
                        save_sent_login(&link::Login { cookies, name: String::new(), handle: String::new(), photo: String::new() })
                    });
                    let _ = tx.send(Msg::SignedIn(r));
                    c.request_repaint();
                });
            }
        }
    }

    /// PC: send this account's login to RustyTube on a Meta Quest (see link.rs).
    fn send_login_window(&mut self, ctx: &egui::Context) {
        if let Some(r) = self.send_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.send_rx = None;
            match r {
                Ok(s) => self.send_wait = Some(s),
                Err(e) => self.send_msg = e,
            }
        }
        if let Some(r) = self.send_done.as_ref().and_then(|r| r.try_recv().ok()) {
            self.send_done = None;
            self.send_msg = match r {
                Ok(()) => "✅ Sent! RustyTube on your Quest is now signed in.".into(),
                Err(e) => e,
            };
        }
        if self.send_rx.is_some() || self.send_done.is_some() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        let mut open = self.send_open;
        let (mut connect, mut confirm, mut cancel) = (false, false, false);
        // Hidden test option (see RUSTYTUBE_SEND_LOGIN): connect, then confirm after 3 seconds.
        if std::env::var("RUSTYTUBE_SEND_LOGIN").is_ok_and(|a| a.contains('.')) {
            let now = ctx.input(|i| i.time);
            let key = egui::Id::new("send_test");
            let (connected_at, step): (f64, u8) = ctx.data(|d| d.get_temp(key)).unwrap_or((0.0, 0));
            if step == 0 && now > 2.0 {
                connect = true;
                ctx.data_mut(|d| d.insert_temp(key, (now, 1u8)));
            } else if step == 1 && self.send_wait.is_some() {
                ctx.data_mut(|d| d.insert_temp(key, (now, 2u8)));
            } else if step == 2 && now - connected_at > 3.0 {
                confirm = true;
                ctx.data_mut(|d| d.insert_temp(key, (now, 3u8)));
            }
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        egui::Window::new(RichText::new("Send my login to my Quest").size(18.0).color(tc().text))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(480.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(egui::Frame::window(&ctx.style()).fill(tc().window).inner_margin(Margin::same(20)))
            .show(ctx, |ui| {
                ui.set_max_width(480.0);
                ui.spacing_mut().item_spacing.y = 8.0;
                if let Some(s) = &self.send_wait {
                    ui.label(RichText::new("Connected. Does your Quest show this number?").color(tc().text));
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(s.code()).size(40.0).strong().color(tc().accent));
                    });
                    ui.horizontal(|ui| {
                        let b = egui::Button::new(RichText::new("  Numbers match: send my login  ").color(tc().bg)).fill(tc().link);
                        confirm = ui.add(b).clicked();
                        cancel = ui.button("Cancel").clicked();
                    });
                    ui.label(RichText::new("Only send if the numbers are the same: a different number means you're not talking to your Quest.").size(12.5).color(tc().sub));
                } else {
                    ui.label(RichText::new("On your Quest, open RustyTube and press Sign in. It shows an address: type it here.").color(tc().text));
                    ui.horizontal(|ui| {
                        let edit = ui.add(egui::TextEdit::singleline(&mut self.send_addr).hint_text("192.168.1.23").desired_width(200.0));
                        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if self.send_rx.is_some() || self.send_done.is_some() {
                            ui.spinner();
                        } else if ui.button("Connect").clicked() || enter {
                            connect = true;
                        }
                    });
                    ui.label(RichText::new("Your login goes straight to your Quest over your home network, encrypted, and nowhere else.").size(12.5).color(tc().sub));
                }
                if !self.send_msg.is_empty() {
                    let ok = self.send_msg.starts_with('✅');
                    ui.label(RichText::new(&self.send_msg).color(if ok { tc().text } else { tc().error }));
                }
            });
        if connect && !self.send_addr.trim().is_empty() {
            self.send_msg.clear();
            let (tx, rx) = channel();
            let (addr, c) = (self.send_addr.clone(), ctx.clone());
            thread::spawn(move || {
                let _ = tx.send(link::connect(&addr));
                c.request_repaint();
            });
            self.send_rx = Some(rx);
        }
        if confirm {
            if let (Some(s), Some(a)) = (self.send_wait.take(), self.config.current().cloned()) {
                let (tx, rx) = channel();
                let c = ctx.clone();
                thread::spawn(move || {
                    let r = std::fs::read_to_string(&a.cookie_file)
                        .map_err(|e| format!("Couldn't read this account's login: {e}"))
                        .and_then(|cookies| link::send(s, &link::Login { cookies, name: a.name, handle: a.handle, photo: a.photo }));
                    let _ = tx.send(r);
                    c.request_repaint();
                });
                self.send_done = Some(rx);
            }
        }
        if cancel || !open {
            self.send_wait = None; // closing the connection tells the Quest
        }
        self.send_open = open;
    }

    /// Round profile photo, or a coloured circle with the first letter while it loads.
    fn avatar(&mut self, ui: &mut egui::Ui, a: &Account, size: f32, now: f64) -> egui::Response {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
        let tex = if a.photo.is_empty() {
            None
        } else {
            self.thumbs.get_urls(format!("avatar:{}", a.photo), vec![a.photo.clone()], 88, 88, now)
        };
        match tex {
            Some(id) => {
                fade_image(&self.thumbs, ui, id, rect, now)
                    .corner_radius(rr((size / 2.0) as u8))
                    .paint_at(ui, rect);
            }
            None => {
                let hue = a.cookie_file.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32)) % 360;
                let color: Color32 = egui::ecolor::Hsva::new(hue as f32 / 360.0, 0.55, 0.75, 1.0).into();
                ui.painter().circle_filled(rect.center(), size / 2.0, color);
                let letter = a.display_name().chars().next().unwrap_or('?').to_uppercase().to_string();
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, letter, FontId::proportional(size * 0.5), Color32::WHITE);
            }
        }
        resp
    }

    /// The account button and its menu in the top-right corner.
    /// Load the bell's list for the account you're using, and again every 5 minutes.
    fn notif_tick(&mut self, ctx: &egui::Context) {
        let who = COOKIES.lock().unwrap().clone().filter(|_| self.signed_in()).unwrap_or_default();
        let key = self.config.current().map(|a| a.cookie_file.clone()).unwrap_or_default();
        let now = ctx.input(|i| i.time);
        if key != self.notif_for {
            self.notif_for = key;
            self.notifs.clear();
            self.notif_more = None;
            self.notif_err = None;
            self.notif_loading = false;
            self.notif_checked = f64::NEG_INFINITY;
        }
        if who.is_empty() || self.notif_loading || now - self.notif_checked < 300.0 {
            if !who.is_empty() && !self.notif_loading {
                ctx.request_repaint_after(Duration::from_secs_f64((300.0 - (now - self.notif_checked)).max(1.0)));
            }
            return;
        }
        self.load_notifs(false, ctx);
    }

    fn load_notifs(&mut self, more: bool, ctx: &egui::Context) {
        let Some(ck) = COOKIES.lock().unwrap().clone() else { return };
        let token = if more { self.notif_more.clone().unwrap_or_default() } else { String::new() };
        if more && token.is_empty() {
            return;
        }
        self.notif_loading = true;
        self.notif_checked = ctx.input(|i| i.time);
        let (tx, ctx, who) = (self.tx.clone(), ctx.clone(), self.notif_for.clone());
        thread::spawn(move || {
            let r = run_helper(Some(&ck), "notifications", "", &token, None).map(|v| (parse_notifs(&v), v["more"].as_str().map(String::from)));
            let _ = tx.send(Msg::Notifs(who, r, more));
            ctx.request_repaint();
        });
    }

    /// How many notifications are new since you last opened the bell.
    fn unread_notifs(&self) -> usize {
        let seen = self.config.notif_seen.get(&self.notif_for).copied().unwrap_or(0);
        self.notifs.iter().filter(|n| n.id > seen && !n.read).count()
    }

    fn mark_notifs_seen(&mut self) {
        let newest = self.notifs.iter().map(|n| n.id).max().unwrap_or(0);
        let seen = self.config.notif_seen.entry(self.notif_for.clone()).or_insert(0);
        if newest > *seen {
            *seen = newest;
            if std::env::var_os("RUSTYTUBE_MUTE").is_none() {
                self.config.save();
            }
        }
    }

    /// The bell in the top bar and its drop-down list.
    fn notif_bell(&mut self, ui: &mut egui::Ui, now: f64, ctx: &egui::Context) {
        let bell = bell_button(ui, self.unread_notifs(), self.notif_open);
        if bell.clicked() {
            self.notif_open = !self.notif_open;
            if self.notif_open {
                self.notif_seen_before = self.config.notif_seen.get(&self.notif_for).copied().unwrap_or(0);
                self.mark_notifs_seen();
                if now - self.notif_checked > 60.0 && !self.notif_loading {
                    self.load_notifs(false, ctx); // freshen it up
                }
            }
        }
        if !self.notif_open {
            return;
        }
        let mut open_video = None;
        let mut open_url = None;
        let mut more = false;
        let width = 440.0_f32.min(ctx.screen_rect().width() - 24.0);
        let area = egui::Area::new(egui::Id::new("notif_drop"))
            .order(egui::Order::Foreground)
            .pivot(Align2::RIGHT_TOP)
            .fixed_pos(egui::pos2(bell.rect.right() + 60.0, bell.rect.bottom() + 6.0).min(egui::pos2(ctx.screen_rect().right() - 12.0, f32::INFINITY)))
            .show(ctx, |ui| {
                egui::Frame::default()
                    .fill(tc().window)
                    .stroke(egui::Stroke::new(1.0_f32, tc().border))
                    .corner_radius(rr(12))
                    .shadow(egui::epaint::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(90) })
                    .inner_margin(Margin::symmetric(0, 8))
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.horizontal(|ui| {
                            ui.add_space(16.0);
                            ui.label(RichText::new("Notifications").size(16.0).strong().color(tc().text));
                        });
                        ui.add_space(4.0);
                        ui.separator();
                        let max_h = (ctx.screen_rect().height() - bell.rect.bottom() - 60.0).clamp(200.0, 620.0);
                        egui::ScrollArea::vertical().max_height(max_h).min_scrolled_height(max_h.min(self.notifs.len().max(1) as f32 * 84.0 + 44.0)).auto_shrink([false, true]).id_salt("notif_list").show(ui, |ui| {
                            if self.notifs.is_empty() {
                                ui.add_space(16.0);
                                ui.vertical_centered(|ui| match (&self.notif_err, self.notif_loading) {
                                    (_, true) => {
                                        ui.spinner();
                                    }
                                    (Some(e), _) => {
                                        ui.label(RichText::new(format!("⚠ Couldn't load notifications: {e}")).color(tc().error));
                                    }
                                    _ => {
                                        ui.label(RichText::new("Your notifications live here").size(15.0).color(tc().text));
                                        ui.label(RichText::new("Subscribe to your favourite channels to hear about their new videos.").size(13.0).color(tc().sub));
                                    }
                                });
                                ui.add_space(16.0);
                            }
                            for n in &self.notifs {
                                let h = 84.0;
                                let (r, resp) = ui.allocate_exact_size(Vec2::new(width, h), Sense::click());
                                if !ui.is_rect_visible(r) {
                                    continue;
                                }
                                if resp.hovered() {
                                    ui.painter().rect_filled(r, 0.0, tc().hover);
                                }
                                let p = ui.painter().clone();
                                let new = n.id > self.notif_seen_before && !n.read;
                                if new {
                                    p.circle_filled(egui::pos2(r.left() + 10.0, r.center().y), 3.5, rgb(62, 166, 255));
                                }
                                // channel picture
                                let pr = Rect::from_center_size(egui::pos2(r.left() + 38.0, r.top() + 26.0), Vec2::splat(40.0));
                                let tex = if n.photo.is_empty() { None } else { self.thumbs.get_urls(format!("photo:{}", n.photo), vec![n.photo.clone()], 88, 88, now) };
                                match tex {
                                    Some(id) => {
                                        egui::Image::new((id, pr.size())).corner_radius(rr(20)).paint_at(ui, pr);
                                    }
                                    None => {
                                        p.circle_filled(pr.center(), 20.0, tc().text.gamma_multiply(0.1));
                                    }
                                }
                                // video picture on the right
                                let tw = if n.thumb.is_empty() { 0.0 } else { 108.0 };
                                if tw > 0.0 {
                                    let tr = Rect::from_min_size(egui::pos2(r.right() - tw - 14.0, r.top() + 12.0), Vec2::new(tw, 60.0));
                                    match self.thumbs.get_urls(format!("nthumb:{}", n.thumb), vec![n.thumb.clone()], 240, 135, now) {
                                        Some(id) => {
                                            egui::Image::new((id, tr.size())).corner_radius(rr(6)).paint_at(ui, tr);
                                        }
                                        None => {
                                            p.rect_filled(tr, rr(6), tc().text.gamma_multiply(0.08));
                                        }
                                    }
                                }
                                let text_w = width - 70.0 - tw - 26.0;
                                let (mut job, pics) = emoji_job(&n.text, 14.0, tc().text, None, text_w);
                                job.wrap.max_rows = 3;
                                job.wrap.overflow_character = Some('…');
                                let g = ui.fonts(|f| f.layout_job(job));
                                let gh = g.size().y;
                                let at = egui::pos2(r.left() + 68.0, r.top() + 10.0);
                                p.galley(at, g.clone(), tc().text);
                                paint_job_emojis(&p, &g, at, &pics, 14.0);
                                p.text(egui::pos2(r.left() + 68.0, r.top() + 14.0 + gh), Align2::LEFT_TOP, &n.time, FontId::proportional(12.5), tc().sub);
                                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                    match &n.video {
                                        Some(v) => open_video = Some(v.clone()),
                                        None if !n.url.is_empty() => open_url = Some(n.url.clone()),
                                        None => {}
                                    }
                                }
                            }
                            if self.notif_loading && !self.notifs.is_empty() {
                                ui.vertical_centered(|ui| ui.spinner());
                            } else if self.notif_more.is_some() && !self.notifs.is_empty() {
                                ui.add_space(4.0);
                                ui.vertical_centered(|ui| {
                                    if ui.button("  Show older notifications  ").clicked() {
                                        more = true;
                                    }
                                });
                                ui.add_space(4.0);
                            }
                        });
                    });
            });
        // Close it with Escape or a click anywhere else.
        let clicked_out = ctx.input(|i| i.pointer.any_click()) && ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| !area.response.rect.contains(p) && !bell.rect.contains(p));
        if clicked_out || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.notif_open = false;
        }
        if more {
            self.load_notifs(true, ctx);
        }
        if let Some(v) = open_video {
            self.notif_open = false;
            self.play(std::slice::from_ref(&v), 0);
            self.open_watch(v, ctx);
        } else if let Some(u) = open_url {
            self.notif_open = false;
            os::open(u);
        }
    }

    fn account_menu(&mut self, ui: &mut egui::Ui, now: f64, ctx: &egui::Context) {
        let mut action = None;
        let Some(current) = self.config.current().cloned() else {
            let b = egui::Button::new(RichText::new(" 👤 Sign in ").color(tc().link))
                .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(60, 60, 60)));
            if self.config.accounts.is_empty() {
                if ui.add(b).clicked() {
                    action = Some(AccountAction::OpenAdd);
                }
            } else {
                // Saved accounts exist: offer them in a menu.
                let accounts = self.config.accounts.clone();
                egui::menu::menu_custom_button(ui, b, |ui| {
                    ui.set_min_width(260.0);
                    ui.label(RichText::new("Sign in as").color(tc().sub));
                    for (i, a) in accounts.iter().enumerate() {
                        if let Some(x) = self.account_row(ui, i, a, now) {
                            if matches!(x, AccountAction::Switch(_)) {
                                ui.close_menu();
                            }
                            action = Some(x);
                        }
                    }
                    ui.separator();
                    if ui.button("➕  Add another account").clicked() {
                        action = Some(AccountAction::OpenAdd);
                        ui.close_menu();
                    }
                });
            }
            self.do_account_action(action, ctx);
            return;
        };

        // Signed in: show the account's photo and name.
        let name = current.display_name().to_string();
        let row = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let photo = self.avatar(ui, &current, 32.0, now);
            if self.topbar_tiny {
                return photo.on_hover_text(&name);
            }
            let label = ui.add(egui::Label::new(RichText::new(&name).color(tc().text)).sense(Sense::click()));
            photo.union(label)
        });
        let resp = row.inner.on_hover_cursor(egui::CursorIcon::PointingHand);
        let popup_id = ui.make_persistent_id("account_popup");
        if resp.clicked() {
            ui.memory_mut(|m| m.toggle_popup(popup_id));
        }
        egui::popup::popup_below_widget(ui, popup_id, &resp, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| {
            ui.set_min_width(300.0);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                self.avatar(ui, &current, 44.0, now);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(RichText::new(&name).size(16.0).color(tc().text).strong());
                    if !current.handle.is_empty() {
                        ui.label(RichText::new(&current.handle).color(tc().sub));
                    }
                    ui.label(RichText::new(&current.label).size(12.0).color(tc().sub));
                });
            });
            ui.add_space(4.0);
            ui.separator();
            let others: Vec<(usize, Account)> = self
                .config
                .accounts
                .iter()
                .cloned()
                .enumerate()
                .filter(|(i, _)| Some(*i) != self.config.active)
                .collect();
            if !others.is_empty() {
                ui.label(RichText::new("Switch account").color(tc().sub));
                for (i, a) in others {
                    if let Some(x) = self.account_row(ui, i, &a, now) {
                        action = Some(x);
                    }
                }
                ui.separator();
            }
            let mut alerts = self.config.alerts;
            if ui.checkbox(&mut alerts, "🔔  Alert me about new uploads").on_hover_text(
                "Shows a desktop notification when channels you subscribe to upload, even while RustyTube is closed. \
                 Checks every 15 minutes.",
            ).changed() {
                self.config.alerts = alerts;
                self.config.save();
                set_alerts(alerts);
            }
            ui.separator();
            if !cfg!(target_os = "android") && ui.button("📱  Send my login to my Quest").on_hover_text("Sign in RustyTube on your Meta Quest with this account").clicked() {
                self.send_open = true;
                self.send_msg.clear();
                ui.memory_mut(|m| m.close_popup());
            }
            if ui.button("➕  Add another account").clicked() {
                action = Some(AccountAction::OpenAdd);
            }
            if ui.button("🚪  Sign out").clicked() {
                action = Some(AccountAction::SignOut);
            }
            let me = self.config.active.unwrap_or(0);
            if self.confirm_remove == Some(me) {
                if let Some(x) = self.confirm_remove_row(ui, me, &current) {
                    action = Some(x);
                }
            } else if ui.button("🗑  Remove this account from RustyTube").clicked() {
                self.confirm_remove = Some(me);
            }
            if action.is_some() {
                ui.memory_mut(|m| m.close_popup());
            }
        });
        self.do_account_action(action, ctx);
    }

    /// One account line (photo, name, which browser profile) with a ✕ to remove it.
    /// Clicking the line picks the account.
    fn account_row(&mut self, ui: &mut egui::Ui, i: usize, a: &Account, now: f64) -> Option<AccountAction> {
        if self.confirm_remove == Some(i) {
            return self.confirm_remove_row(ui, i, a);
        }
        let mut remove = false;
        let row = ui.horizontal(|ui| {
            let photo = self.avatar(ui, a, 30.0, now);
            let text = ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let n = ui.add(egui::Label::new(RichText::new(a.display_name()).color(tc().text)).sense(Sense::click()));
                let l = ui.add(egui::Label::new(RichText::new(&a.label).size(12.0).color(tc().sub)).sense(Sense::click()));
                n.union(l)
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                remove = ui.small_button("🗙").on_hover_text("Remove this account from RustyTube").clicked();
            });
            photo.union(text.inner)
        });
        ui.add_space(2.0);
        if remove {
            self.confirm_remove = Some(i);
            None
        } else if row.inner.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            Some(AccountAction::Switch(i))
        } else {
            None
        }
    }

    /// "Remove <name>?  [Remove] [Cancel]"
    fn confirm_remove_row(&mut self, ui: &mut egui::Ui, i: usize, a: &Account) -> Option<AccountAction> {
        let mut act = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Remove {}?", a.display_name())).color(tc().text));
            let remove = egui::Button::new(RichText::new(" Remove ").color(Color32::WHITE)).fill(Color32::from_rgb(170, 40, 40));
            if ui.add(remove).clicked() {
                act = Some(AccountAction::Remove(i));
            }
            if ui.button(" Cancel ").clicked() {
                self.confirm_remove = None;
            }
        });
        ui.label(RichText::new("RustyTube deletes its copy of this login. It doesn't sign you out anywhere else.").size(11.5).color(tc().sub));
        act
    }

    fn do_account_action(&mut self, action: Option<AccountAction>, ctx: &egui::Context) {
        match action {
            Some(AccountAction::Switch(i)) => self.switch_to(Some(i), ctx),
            Some(AccountAction::SignOut) => self.switch_to(None, ctx),
            Some(AccountAction::Remove(i)) => {
                self.confirm_remove = None;
                if i >= self.config.accounts.len() {
                    return;
                }
                let gone = self.config.accounts.remove(i);
                let _ = std::fs::remove_file(&gone.cookie_file);
                match self.config.active {
                    Some(a) if a == i => self.switch_to(None, ctx), // removed the one in use: sign out
                    Some(a) if a > i => {
                        self.config.active = Some(a - 1);
                        self.config.save();
                    }
                    _ => self.config.save(),
                }
            }
            Some(AccountAction::OpenAdd) => {
                self.signin_open = true;
                self.signin_msg.clear();
            }
            None => {}
        }
    }
}

/// The window system's display, so the player can use the graphics card directly.
fn native_display(cc: &eframe::CreationContext) -> NativeDisplay {
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    match cc.display_handle().map(|h| h.as_raw()) {
        Ok(RawDisplayHandle::Wayland(h)) => NativeDisplay::Wayland(h.display.as_ptr()),
        Ok(RawDisplayHandle::Xlib(h)) => h.display.map_or(NativeDisplay::Unknown, |d| NativeDisplay::X11(d.as_ptr())),
        _ => NativeDisplay::Unknown,
    }
}

fn setup_style(ctx: &egui::Context, p: &Palette) {
    let mut style = (*ctx.style()).clone();
    let mut v = if p.light { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.panel_fill = p.panel;
    v.window_fill = p.window;
    v.extreme_bg_color = p.field; // text box background
    v.faint_bg_color = p.hover;
    v.hyperlink_color = p.link;
    let border = egui::Stroke::new(1.0_f32, p.border);
    v.window_stroke = border;
    v.widgets.noninteractive.bg_stroke = border;
    v.widgets.noninteractive.fg_stroke.color = p.text;
    v.widgets.noninteractive.bg_fill = p.window;
    v.widgets.noninteractive.weak_bg_fill = p.window;
    v.widgets.inactive.bg_stroke = border;
    v.widgets.inactive.weak_bg_fill = p.raised;
    v.widgets.inactive.bg_fill = p.raised;
    v.widgets.hovered.weak_bg_fill = p.button_hover;
    v.widgets.hovered.bg_fill = p.button_hover;
    v.widgets.active.weak_bg_fill = p.button_active;
    v.widgets.active.bg_fill = p.button_active;
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = rr(18); // pill-shaped buttons (square-ish in the classic theme)
        w.fg_stroke.color = p.text;
    }
    v.selection.bg_fill = p.text;
    v.selection.stroke = egui::Stroke::new(1.0_f32, p.bg);
    style.visuals = v;
    style.interaction.selectable_labels = false;
    style.animation_time = 0.18; // egui's own animations (menus, scroll bars, windows)
    style.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(14.0));
    style.text_styles.insert(TextStyle::Heading, FontId::proportional(22.0));
    // Use RustyTube's theme, not the system's light/dark setting (egui keeps a separate style
    // for each, and would switch to its own plain one when Windows or the desktop is in the other mode).
    ctx.set_theme(if p.light { egui::Theme::Light } else { egui::Theme::Dark });
    ctx.set_style(style);
}

// ---------- Drawing ----------

/// A sidebar entry. Returns true when clicked.
fn nav_item(ui: &mut egui::Ui, text: &str, selected: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::click());
    let id = ui.id().with(("nav", text));
    let hover = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.12);
    let sel = ui.ctx().animate_bool_with_time(id.with("s"), selected, 0.22);
    let p = ui.painter();
    if hover * (1.0 - sel) > 0.0 {
        p.rect_filled(rect, rr(10), tc().hover.gamma_multiply(hover * (1.0 - sel)));
    }
    if sel > 0.0 {
        p.rect_filled(rect, rr(10), tc().raised.gamma_multiply(sel));
        let h = 18.0 * sel;
        let bar = Rect::from_center_size(rect.left_center() + Vec2::new(3.0, 0.0), Vec2::new(3.0, h));
        p.rect_filled(bar, rr(2), tc().accent.gamma_multiply(sel));
    }
    let x = 14.0 + 3.0 * hover.max(sel);
    p.text(rect.left_center() + Vec2::new(x, 0.0), Align2::LEFT_CENTER, text, FontId::proportional(15.0), tc().text);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// One video card. Returns true when clicked.
/// What was clicked in a grid: a video, or a video's channel name.
#[derive(Clone, Copy)]
enum GridClick {
    Video(usize),
    Channel(usize),
}

/// One video card. Returns Some(false) when the video was clicked, Some(true) for its channel name.
fn card(ui: &mut egui::Ui, v: &Video, thumbs: &mut Thumbs, now: f64, w: f32, th: f32, vertical: bool, card_h: f32) -> Option<bool> {
    let card_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(w, card_h));
    let resp = ui.interact(card_rect, ui.id().with(&v.id), Sense::click());
    let pointing = resp.contains_pointer(); // also true over the mute button
    if v.file.is_empty() && ui.clip_rect().contains_rect(card_rect.shrink(4.0)) {
        ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Vec<String>>(egui::Id::new("on_screen")).push(v.id.clone()));
    }
    if pointing && v.file.is_empty() {
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("hover_video"), v.id.clone()));
        ui.ctx().request_repaint_after(Duration::from_millis(400));
    }
    let hover = ui.ctx().animate_bool_with_time(resp.id.with("hover"), pointing, 0.15);
    if hover > 0.0 {
        ui.painter().rect_filled(card_rect.expand(6.0), rr(14), tc().hover.gamma_multiply(hover));
    }

    // Thumbnail (zooms in a little when you point at it)
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, th), Sense::hover());
    let px = (w * ui.ctx().pixels_per_point()).ceil() as u32;
    match thumbs.get_px(v, vertical, px, now) {
        Some(id) => {
            let z = 0.025 * hover;
            fade_image(thumbs, ui, id, rect, now)
                .uv(Rect::from_min_max(egui::pos2(z, z), egui::pos2(1.0 - z, 1.0 - z)))
                .corner_radius(rr(12))
                .paint_at(ui, rect);
        }
        None => {
            ui.painter().rect_filled(rect, rr(12), tc().raised);
        }
    }
    // Pointing at it for a moment: it plays right here (muted unless you unmute it).
    let preview = ui.ctx().data(|d| d.get_temp::<(String, egui::TextureId, f32, bool, u64)>(egui::Id::new("hp_show"))).filter(|s| s.0 == v.id);
    if let Some((_, tex, frac, muted, _)) = &preview {
        let ppp = ui.ctx().pixels_per_point();
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("hp_size"), [(rect.width() * ppp) as i32, (rect.height() * ppp) as i32]));
        ui.painter().rect_filled(rect, rr(12), Color32::BLACK);
        egui::Image::from_texture((*tex, rect.size())).corner_radius(rr(12)).paint_at(ui, rect);
        // Progress (not for live streams, which have no end)
        if !v.live {
            let p = ui.painter().with_clip_rect(rect);
            let bar = Rect::from_min_max(egui::pos2(rect.left() + 3.0, rect.bottom() - 4.0), egui::pos2(rect.right() - 3.0, rect.bottom()));
            p.rect_filled(bar, rr(2), Color32::from_white_alpha(70));
            p.rect_filled(Rect::from_min_max(bar.min, egui::pos2(bar.left() + bar.width() * frac.clamp(0.0, 1.0), bar.bottom())), rr(2), tc().accent);
        }
        // Mute button, top right
        let c = rect.right_top() + Vec2::new(-24.0, 24.0);
        let btn = Rect::from_center_size(c, Vec2::splat(32.0));
        let r = ui.interact(btn, ui.id().with(("hp_mute", &v.id)), Sense::click());
        ui.painter().circle_filled(c, 16.0, Color32::from_black_alpha(if r.hovered() { 220 } else { 160 }));
        speaker_icon(ui.painter(), c, *muted);
        if r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if *muted { "Unmute" } else { "Mute" }).clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("hp_mute_toggle"), true));
        }
    }
    // Live: a red badge instead of a length
    if v.live {
        let p = ui.painter();
        let galley = p.layout_no_wrap("LIVE".into(), FontId::proportional(12.0), Color32::WHITE);
        let pad = Vec2::new(6.0, 2.0);
        let dot = 10.0;
        let corner = rect.right_bottom() - Vec2::new(8.0, 8.0);
        let badge = Rect::from_min_max(corner - galley.size() - pad * 2.0 - Vec2::new(dot, 0.0), corner);
        p.rect_filled(badge, rr(4), rgb(204, 0, 0));
        p.circle_filled(egui::pos2(badge.left() + pad.x + 3.0, badge.center().y), 3.0, Color32::WHITE);
        p.galley(badge.min + pad + Vec2::new(dot, 0.0), galley, Color32::WHITE);
    }
    // Duration badge in the corner (time left while it plays)
    if let (Some(d), false) = (v.duration.filter(|_| !v.live), vertical) {
        let p = ui.painter();
        let d = preview.as_ref().map_or(d, |s| s.4);
        let galley = p.layout_no_wrap(fmt_duration(d), FontId::proportional(12.0), Color32::WHITE);
        let pad = Vec2::new(5.0, 2.0);
        let corner = rect.right_bottom() - Vec2::new(8.0, 8.0);
        let badge = Rect::from_min_max(corner - galley.size() - pad * 2.0, corner);
        p.rect_filled(badge, rr(4), Color32::from_black_alpha(210));
        p.galley(badge.min + pad, galley, Color32::WHITE);
    }

    // How much of it you've watched
    if let Some(f) = watched_fraction(&v.id).filter(|f| *f > 0.02 && !vertical && preview.is_none()) {
        let bar = Rect::from_min_max(egui::pos2(rect.left() + 3.0, rect.bottom() - 4.0), egui::pos2(rect.right() - 3.0, rect.bottom()));
        let p = ui.painter();
        p.rect_filled(bar, rr(2), Color32::from_white_alpha(90));
        p.rect_filled(Rect::from_min_max(bar.min, egui::pos2(bar.left() + bar.width() * f, bar.bottom())), rr(2), tc().accent);
    }

    // Title (max 2 lines) and info line
    ui.add_space(10.0);
    let mut job = LayoutJob::single_section(
        v.title.clone(),
        TextFormat { font_id: FontId::proportional(if vertical { 14.0 } else { 15.0 }), color: title_color(), ..Default::default() },
    );
    job.wrap.max_width = w;
    job.wrap.max_rows = 2;
    job.wrap.overflow_character = Some('…');
    ui.label(job);
    let mut channel_clicked = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if !vertical && !v.channel.is_empty() {
            // The channel name is its own link to the channel page.
            let id = ui.id().with(("chan", &v.id));
            let hovered = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
            let text = RichText::new(&v.channel).size(13.0).color(if hovered { tc().text } else { tc().sub });
            let r = ui.add(egui::Label::new(text).sense(Sense::click()).truncate());
            ui.ctx().data_mut(|d| d.insert_temp(id, r.hovered()));
            channel_clicked = r.on_hover_text("Go to channel").on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
            if v.views.is_some() {
                ui.label(RichText::new("  •  ").size(13.0).color(tc().sub));
            }
        }
        if let Some(n) = v.views {
            let what = if v.live { "watching" } else { "views" };
            ui.add(egui::Label::new(RichText::new(format!("{} {what}", fmt_count(n))).size(13.0).color(tc().sub)).truncate());
        }
    });

    resp.context_menu(|ui| card_menu(ui, v));
    if channel_clicked {
        return Some(true);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text_at_pointer("Right-click for more").clicked().then_some(false)
}

/// A scrolling grid of cards. Only visible rows are drawn. Returns the clicked index.
fn grid(ui: &mut egui::Ui, videos: &[Video], thumbs: &mut Thumbs, now: f64, vertical: bool) -> Option<GridClick> {
    let gap = 16.0;
    let avail = (ui.available_width() - 16.0).max(100.0); // leave room for the scrollbar
    let min_w = if vertical { 180.0 } else { 290.0 };
    let cols = ((avail + gap) / (min_w + gap)).floor().max(1.0) as usize;
    let mut w = (avail - gap * (cols as f32 - 1.0)) / cols as f32;
    if vertical {
        w = w.min(230.0);
    }
    let th = if vertical { w * 16.0 / 9.0 } else { w * 9.0 / 16.0 };
    let card_h = th + if vertical { 64.0 } else { 72.0 };
    let rows = videos.len().div_ceil(cols);
    let mut clicked = None;

    ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, card_h + 24.0, rows, |ui, range| {
        // Hidden test option: RUSTYTUBE_AUTOSCROLL=1 scrolls by itself (to measure smoothness).
        if std::env::var_os("RUSTYTUBE_AUTOSCROLL").is_some() {
            let t = ui.input(|i| i.time);
            let down = std::env::var("RUSTYTUBE_AUTOSCROLL").as_deref() == Ok("down");
            ui.scroll_with_delta(Vec2::new(0.0, if down || (t / 6.0) as i64 % 2 == 0 { -40.0 } else { 9.0 }));
            ui.ctx().request_repaint();
        }
        if range.end + 3 >= rows {
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("grid_end"), true));
        }
        let px = (w * ui.ctx().pixels_per_point()).ceil() as u32;
        for v in videos.iter().skip(range.end * cols).take(cols * 2) {
            thumbs.get_px(v, vertical, px, now);
        }
        for row in range {
            ui.allocate_ui_with_layout(Vec2::new(avail, card_h + 24.0), Layout::left_to_right(Align::TOP), |ui| {
                ui.add_space(6.0);
                for (j, v) in videos[row * cols..].iter().take(cols).enumerate() {
                    ui.allocate_ui_with_layout(Vec2::new(w, card_h), Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(0.0, 4.0);
                        match card(ui, v, thumbs, now, w, th, vertical, card_h) {
                            Some(false) => clicked = Some(GridClick::Video(row * cols + j)),
                            Some(true) => clicked = Some(GridClick::Channel(row * cols + j)),
                            None => {}
                        }
                    });
                }
            });
        }
    });
    clicked
}

/// Page title row with an optional button on the right. Returns true if the button was clicked.
fn header(ui: &mut egui::Ui, title: &str, button: Option<&str>) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        ui.label(RichText::new(title).size(22.0).color(tc().text).strong());
        if let Some(b) = button {
            ui.add_space(12.0);
            clicked = ui.button(b).clicked();
        }
    });
    ui.add_space(12.0);
    clicked
}

/// Draw a feed (spinner / error / grid). Returns the clicked index.
fn feed_view(ui: &mut egui::Ui, feed: &Feed, thumbs: &mut Thumbs, now: f64, vertical: bool) -> Option<GridClick> {
    if let Some(e) = &feed.error {
        ui.label(RichText::new(format!("⚠ {e}")).color(tc().error));
    }
    if feed.loading && feed.videos.is_empty() {
        ui.add_space(80.0);
        ui.vertical_centered(|ui| {
            ui.spinner();
            ui.label(RichText::new("Loading…").color(tc().sub));
        });
        return None;
    }
    grid(ui, &feed.videos, thumbs, now, vertical)
}

/// Hidden test option: RUSTYTUBE_TEST_INPUT="SECS:click:X,Y;SECS:wheel:X,Y,DY;SECS:key:down" sends pretend
/// clicks, wheel turns and keys to RustyTube itself (so tests don't move your real mouse).
fn test_input(ctx: &egui::Context, raw: &mut egui::RawInput) {
    static STEPS: std::sync::OnceLock<Mutex<Vec<(f64, String)>>> = std::sync::OnceLock::new();
    let steps = STEPS.get_or_init(|| {
        // Keep the window drawing while steps are left (a repaint asked for here, between frames, is forgotten).
        let c = ctx.clone();
        thread::spawn(move || loop {
            thread::sleep(Duration::from_millis(100));
            if STEPS.get().is_some_and(|s| s.lock().unwrap().is_empty()) {
                break;
            }
            c.request_repaint();
        });
        let spec = std::env::var("RUSTYTUBE_TEST_INPUT").unwrap_or_default();
        Mutex::new(spec.split(';').filter_map(|s| s.split_once(':').and_then(|(t, a)| Some((t.trim().parse().ok()?, a.trim().to_string())))).collect())
    });
    let mut steps = steps.lock().unwrap();
    if steps.is_empty() {
        return;
    }
    let now = raw.time.unwrap_or(0.0);
    let Some(i) = steps.iter().position(|(t, _)| *t <= now) else { return };
    let (_, what) = steps.remove(i);
    let nums = |s: &str| -> Vec<f32> { s.split(',').filter_map(|n| n.trim().parse().ok()).collect() };
    eprintln!("test input at {now:.1} s: {what}");
    match what.split_once(':') {
        Some(("click", xy)) => {
            let v = nums(xy);
            let pos = egui::pos2(v[0], v[1]);
            raw.events.push(egui::Event::PointerMoved(pos));
            for pressed in [true, false] {
                raw.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
            }
        }
        Some(("wheel", v)) => {
            let v = nums(v);
            raw.events.push(egui::Event::PointerMoved(egui::pos2(v[0], v[1])));
            raw.events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: Vec2::new(0.0, v[2]), modifiers: Default::default() });
        }
        Some(("move", xy)) => {
            let v = nums(xy);
            raw.events.push(egui::Event::PointerMoved(egui::pos2(v[0], v[1])));
        }
        _ => {}
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if std::env::var_os("RUSTYTUBE_TEST_INPUT").is_some() {
            test_input(ctx, raw);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // A downloaded update installs now that RustyTube is closing (Windows).
        if let Upd::OnExit(_, file) = &self.upd {
            let _ = update::install(&self.upd_kind, file, false);
        }
        for d in &self.downloads {
            if let Some(pid) = d.pid {
                os::stop_pid(pid);
            }
        }
        self.remember_spot();
        save_stats(&self.stats);
        *self.remote.lock().unwrap() = None;
        if let Some(t) = self.together.take() {
            t.say("bye", None);
            thread::sleep(Duration::from_millis(400)); // let the goodbye go out
        }
        if let Some(pid) = self.chat.take().and_then(|c| c.pid) {
            os::stop_pid(pid);
        }
        if self.pip.is_some() {
            kde_keep_above(false, Vec2::ZERO);
        }
        // Free the player while the window's OpenGL context still exists.
        if let Some(p) = self.player.take() {
            p.destroy();
        }
        if let Some(p) = self.hp.take() {
            p.destroy();
        }
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let _slow = SlowFrame::start();
        // Hidden test option: RUSTYTUBE_PROFILE=1 prints how long frames take.
        if std::env::var_os("RUSTYTUBE_PROFILE").is_some() {
            static PROF: Mutex<(f64, u32, f32, f32)> = Mutex::new((0.0, 0, 0.0, 0.0));
            let now = ctx.input(|i| i.time);
            let cpu = frame.info().cpu_usage.unwrap_or(0.0);
            let mut p = PROF.lock().unwrap();
            p.1 += 1;
            p.2 += cpu;
            p.3 = p.3.max(cpu);
            if now - p.0 > 3.0 {
                eprintln!("PROFILE fps {:.0}  avg frame cpu {:.1} ms  worst {:.1} ms", p.1 as f64 / (now - p.0), p.2 / p.1 as f32 * 1000.0, p.3 * 1000.0);
                *p = (now, 0, 0.0, 0.0);
            }
        }
        // ----- Theme: blend to the new colours, then paint any animated background -----
        let tnow = ctx.input(|i| i.time);
        let k = ((tnow - self.pal_switch) / 0.35).clamp(0.0, 1.0) as f32;
        if k < 1.0 {
            let p = lerp_palette(&self.pal_from, &self.pal_to, egui::emath::easing::cubic_in_out(k));
            PAL.with(|c| c.set(p));
            setup_style(ctx, &p);
            ctx.request_repaint();
        } else if tc() != self.pal_to {
            let p = self.pal_to;
            PAL.with(|c| c.set(p));
            setup_style(ctx, &p);
        }
        if k < 1.0 && self.anim_from != self.anim {
            paint_background(ctx, self.anim_from, tnow, 1.0 - k);
        }
        if self.look_want != self.look {
            self.apply_look(ctx);
        }
        if self.anim == Anim::None {
            paint_theme_background(ctx, &self.look.bg, self.bg_picture.as_ref().map(|b| &b.1));
        }
        paint_background(ctx, self.anim, tnow, if self.anim_from != self.anim { k } else { 1.0 });
        if self.anim != Anim::None {
            // 24 frames a second (plenty for slow movement), only while RustyTube is the active, visible window.
            let (focused, minimized) = ctx.input(|i| (i.focused, i.viewport().minimized.unwrap_or(false)));
            if focused && !minimized {
                ctx.request_repaint_after(Duration::from_millis(42));
            }
        }

        // Collect results from background work.
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::FeedMore(page, gen, r, key_only) => {
                    if self.gens.get(&page) == Some(&gen) {
                        let feed = self.feeds.get_mut(&page).unwrap();
                        if key_only {
                            feed.more = r.ok().and_then(|(_, t)| t);
                            feed.more_loading = false;
                            feed.more_pages = 0;
                            feed.more_fails = 0;
                            feed.more_local = 0;
                        } else {
                            feed.more_loading = false;
                            match r {
                                Ok((list, token)) => {
                                    let mut seen: HashSet<String> = feed.videos.iter().map(|v| v.id.clone()).collect();
                                    let done: HashMap<String, f32> = WATCHED.with(|w| w.borrow().clone());
                                    let fresh: Vec<Video> = list
                                        .into_iter()
                                        .filter(|v| !v.short && !self.config.is_hidden(v) && done.get(&v.id).is_none_or(|f| *f < 0.9) && seen.insert(v.id.clone()))
                                        .collect();
                                    let mut fresh = fresh;
                                    fresh.truncate(40); // a batch at a time, like scrolling YouTube
                                    feed.more_fails = if fresh.is_empty() { feed.more_fails + 1 } else { 0 };
                                    if std::env::var_os("RUSTYTUBE_PROFILE").is_some() {
                                        eprintln!("PROFILE for you: +{} videos (now {}), next page key: {}", fresh.len(), feed.videos.len() + fresh.len(), token.is_some());
                                    }
                                    feed.videos.extend(fresh);
                                    feed.more = token;
                                }
                                Err(_) => {
                                    feed.more = None; // try the other way next time
                                    feed.more_fails += 1;
                                }
                            }
                        }
                    }
                }
                Msg::GamingChips(c) => self.gaming_chips = c,
                Msg::LiveFollowing(ids) => self.live_following = ids,
                Msg::MovieVideos(name, n, r) => {
                    let hidden: Vec<bool> = match &r {
                        Ok(list) => list.iter().map(|v| self.config.is_hidden(v)).collect(),
                        Err(_) => Vec::new(),
                    };
                    if let Some(f) = self.movie_feeds.get_mut(&name).filter(|f| f.n == n) {
                        f.loading = false;
                        match r {
                            Ok(list) => {
                                let before = f.videos.len();
                                f.videos = list.into_iter().zip(hidden).filter(|(_, h)| !h).map(|(v, _)| v).collect();
                                f.done = f.videos.len() <= before;
                            }
                            Err(e) => {
                                f.error = Some(e);
                                f.done = true;
                            }
                        }
                    }
                }
                Msg::LiveVideos(name, n, r) => {
                    let hidden: Vec<bool> = match &r {
                        Ok(list) => list.iter().map(|v| self.config.is_hidden(v)).collect(),
                        Err(_) => Vec::new(),
                    };
                    if let Some(f) = self.live_feeds.get_mut(&name).filter(|f| f.n == n) {
                        f.loading = false;
                        match r {
                            Ok(list) => {
                                let before = f.videos.len();
                                f.videos = list.into_iter().zip(hidden).filter(|(_, h)| !h).map(|(v, _)| v).collect();
                                f.done = f.videos.len() <= before;
                            }
                            Err(e) => {
                                f.error = Some(e);
                                f.done = true;
                            }
                        }
                    }
                }
                Msg::GameVideos(name, n, r) => {
                    let hidden: Vec<bool> = match &r {
                        Ok(list) => list.iter().map(|v| self.config.is_hidden(v)).collect(),
                        Err(_) => Vec::new(),
                    };
                    if let Some(f) = self.game_feeds.get_mut(&name).filter(|f| f.n == n) {
                        f.loading = false;
                        match r {
                            Ok(list) => {
                                let before = f.videos.len();
                                f.videos = list.into_iter().zip(hidden).filter(|(v, h)| !v.short && !h).map(|(v, _)| v).collect();
                                f.done = f.videos.len() <= before;
                                if std::env::var_os("RUSTYTUBE_PROFILE").is_some() {
                                    eprintln!("PROFILE game {name}: asked {n}, have {} (was {before})", f.videos.len());
                                }
                            }
                            Err(e) => {
                                f.error = Some(e);
                                f.done = true;
                            }
                        }
                    }
                }
                Msg::Feed(page, gen, r) => {
                    if self.gens.get(&page) == Some(&gen) {
                        // Leave out what you said you're not interested in.
                        let r = r.map(|list| match page {
                            Page::Home | Page::Shorts | Page::Search | Page::Gaming | Page::Live => list.into_iter().filter(|v| !self.config.is_hidden(v)).collect(),
                            Page::Subs => list.into_iter().filter(|v| !is_blocked(&v.channel_url, &v.channel)).collect(),
                            _ => list,
                        });
                        if page == Page::Home {
                            if let Ok(list) = &r {
                                save_for_you_cache(&self.config, list);
                            }
                        }
                        let feed = self.feeds.get_mut(&page).unwrap();
                        match r {
                            // You're already looking at last time's list: don't move it under you, add the new ones after it.
                            Ok(list) if page == Page::Home && self.home_cached && self.home_touched => {
                                let seen: HashSet<String> = feed.videos.iter().map(|v| v.id.clone()).collect();
                                feed.videos.extend(list.into_iter().filter(|v| !seen.contains(&v.id)));
                                feed.loading = false;
                                feed.error = None;
                            }
                            // Couldn't load: keep showing last time's list.
                            Err(_) if page == Page::Home && self.home_cached => feed.loading = false,
                            r => feed.set(r),
                        }
                        if page == Page::Home {
                            self.home_cached = false;
                        }
                    }
                }
                Msg::Account(file, r) => self.account_checked(file, r),
                Msg::SignedIn(r) => self.signin_finished(r, ctx),
                Msg::Dislikes(id, n) => {
                    if let Some(w) = self.watch.as_mut().filter(|w| w.video.id == id) {
                        w.dislikes = n;
                    }
                }
                Msg::HistoryRemoved(id, r) => {
                    let now = ctx.input(|i| i.time);
                    match r {
                        Ok(()) => {
                            if let Some(f) = self.feeds.get_mut(&Page::History) {
                                f.videos.retain(|v| v.id != id);
                            }
                            self.snack = Some(("Removed from your YouTube history.".into(), now));
                        }
                        Err(e) => self.snack = Some((format!("Couldn't remove it: {e}"), now)),
                    }
                }
                Msg::UpdateChecked(r, manual) => {
                    self.config.update_checked = today().to_string();
                    self.config.save();
                    self.upd = match r {
                        Err(e) => Upd::CheckFailed(e),
                        Ok(None) => Upd::UpToDate,
                        Ok(Some(rel)) => {
                            let skipped = !manual && self.config.update_skip == rel.version;
                            let auto = self.config.update_mode == "auto" && self.upd_kind.can_update() && !self.upd_kind.needs_password();
                            if skipped {
                                Upd::Found(rel)
                            } else if auto && !manual {
                                // Windows needs RustyTube closed to swap its files: get it ready, install on close.
                                let on_exit = matches!(self.upd_kind, update::Kind::WinSetup { .. } | update::Kind::WinZip);
                                self.start_update(rel, ctx, on_exit);
                                continue;
                            } else {
                                self.upd_banner = true;
                                Upd::Found(rel)
                            }
                        }
                    };
                }
                Msg::UpdateDone(r, file) => {
                    let rel = match &self.upd {
                        Upd::Downloading(r, _) | Upd::Installing(r) => r.clone(),
                        _ => continue,
                    };
                    self.upd_banner = true;
                    self.upd = match (r, file) {
                        // Downloaded and checked; now installing.
                        (Ok(Some(update::After::Restart)), None) => Upd::Installing(rel),
                        (Ok(None), Some(f)) => Upd::OnExit(rel, f),
                        (Ok(Some(update::After::Quit)), _) => {
                            // The installer is waiting for RustyTube to close.
                            tray_quit(ctx.clone());
                            Upd::Installing(rel)
                        }
                        (Ok(_), _) => Upd::Ready(rel),
                        (Err(e), f) => Upd::Failed(rel, e, f),
                    };
                }
                Msg::YtDlp(r) => {
                    self.config.ytdlp_checked = today().to_string();
                    self.config.save();
                    if let Ok(info) = &r {
                        if info.old {
                            let now = ctx.input(|i| i.time);
                            self.snack = Some(("⚠ Your yt-dlp is out of date, so videos may stop loading. See ⚙ Settings to update it.".into(), now));
                        }
                    }
                    self.ytdlp = Some(r);
                    self.ytdlp_checking = false;
                }
                Msg::Comments(id, r, more) => {
                    if let Some(w) = self.watch.as_mut().filter(|w| w.video.id == id) {
                        if !more {
                            if let Some(n) = r.as_ref().ok().and_then(|p| p.up_next.clone()) {
                                if !is_blocked(&n.channel_url, &n.channel) {
                                    w.up_next = Some(n);
                                }
                            }
                            w.comments = Some(r);
                        } else {
                            w.more_loading = false;
                            match (r, w.comments.as_mut()) {
                                (Ok(p), Some(Ok(page))) => {
                                    page.comments.extend(p.comments);
                                    page.more = p.more;
                                }
                                (Err(e), _) => self.status = format!("Couldn't load more comments: {e}"),
                                _ => {}
                            }
                        }
                    }
                }
                Msg::Replies(id, cid, r) => {
                    if let Some(Some(Ok(page))) = self.watch.as_mut().filter(|w| w.video.id == id).map(|w| w.comments.as_mut()) {
                        if let Some(c) = find_comment(&mut page.comments, &cid) {
                            c.replies_loading = false;
                            match r {
                                Ok(p) => {
                                    c.replies.extend(p.comments);
                                    c.more_replies = p.more;
                                }
                                Err(e) => self.status = format!("Couldn't load replies: {e}"),
                            }
                        }
                    }
                }
                Msg::CommentLiked(id, cid, r) => {
                    if let Some(Some(Ok(page))) = self.watch.as_mut().filter(|w| w.video.id == id).map(|w| w.comments.as_mut()) {
                        if let Some(c) = find_comment(&mut page.comments, &cid) {
                            c.busy = false;
                            match r {
                                Ok(l) => c.liked = l,
                                Err(e) => self.status = format!("Couldn't like that comment: {e}"),
                            }
                        }
                    }
                }
                Msg::Replied(id, cid, top, r, text) => {
                    let me = self.config.current().cloned();
                    if let Some(Some(Ok(page))) = self.watch.as_mut().filter(|w| w.video.id == id).map(|w| w.comments.as_mut()) {
                        if let Some(c) = find_comment(&mut page.comments, &cid) {
                            c.busy = false;
                            if r.is_ok() {
                                c.reply_open = false;
                                c.reply_text.clear();
                            }
                        }
                        match r {
                            Ok(()) => {
                                if let Some(t) = page.comments.iter_mut().find(|t| t.id == top) {
                                    let (author, photo) = me.map_or((String::new(), String::new()), |a| {
                                        (if a.handle.is_empty() { a.name.clone() } else { a.handle.clone() }, a.photo.clone())
                                    });
                                    t.replies.push(Comment { author, photo, text, time: "just now".into(), ..Default::default() });
                                    t.replies_open = true;
                                }
                                self.status.clear();
                            }
                            Err(e) => self.status = format!("Couldn't post your reply: {e}"),
                        }
                    }
                }
                Msg::ChatInfo(id, v) => {
                    if let Some(c) = self.chat.as_mut().filter(|c| c.video == id) {
                        if let Some(p) = v["send"]["params"].as_str() {
                            let hint = v["send"]["hint"].as_str().unwrap_or("Chat…").replace("...", "…");
                            c.send = Some((p.to_string(), hint, v["send"]["max"].as_u64().unwrap_or(200) as usize));
                        }
                        c.restricted = v["restricted"].as_str().map(String::from);
                        if let Some(m) = v["emoji_ids"].as_object() {
                            c.emoji_ids = m.iter().filter_map(|(k, i)| Some((k.clone(), i.as_str()?.to_string()))).collect();
                        }
                        if let Ok(list) = serde_json::from_value::<Vec<EmojiItem>>(v["chan_emojis"].clone()) {
                            c.chan_emojis = list;
                        }
                        // Hidden test option: RUSTYTUBE_CHAT_SEND=dry "sends" the typed text without posting it.
                        if std::env::var("RUSTYTUBE_CHAT_SEND").is_ok_and(|s| s == "dry") && !c.draft.is_empty() {
                            let t = c.draft.clone();
                            self.send_chat(t, ctx);
                        }
                    }
                }
                Msg::ChatSent(id, r) => {
                    if let Some(c) = self.chat.as_mut().filter(|c| c.video == id) {
                        c.sending = false;
                        match r {
                            Ok(()) => {
                                c.draft.clear();
                                c.send_error = None;
                            }
                            Err(e) => c.send_error = Some(e),
                        }
                    }
                }
                Msg::Notifs(who, r, append) => {
                    if who == self.notif_for {
                        self.notif_loading = false;
                        match r {
                            Ok((list, more)) => {
                                self.notif_err = None;
                                self.notif_more = more;
                                if append {
                                    self.notifs.extend(list);
                                } else {
                                    self.notifs = list;
                                }
                                if self.notif_open {
                                    self.mark_notifs_seen();
                                }
                            }
                            Err(e) => self.notif_err = Some(e),
                        }
                    }
                }
                Msg::BlockResolved(url, id, handle) => {
                    if let Some(b) = self.config.blocked.iter_mut().find(|b| b.url == url) {
                        b.id = id;
                        b.handle = handle;
                        self.blocked_changed();
                    }
                }
                Msg::Transcript(vid, lang, r) => {
                    if let Some(t) = self.transcript.as_mut().filter(|t| t.video == vid && t.lang == lang) {
                        t.lines = Some(r);
                    }
                }
                Msg::ClipDone(vid, r) => {
                    if let Some(c) = self.clip.as_mut().filter(|c| c.video == vid) {
                        c.busy = false;
                        c.result = Some(r);
                    }
                }
                Msg::TogetherOnline(code, on) => {
                    if let Some(t) = self.together.as_mut().filter(|t| t.code == code) {
                        t.connected = on;
                        if on && !t.said_hello {
                            t.said_hello = true;
                            t.say("hello", None); // asks everyone what they're watching
                        }
                    }
                }
                Msg::TogetherIn(code, m) => self.together_in(code, m, ctx),
                Msg::OpenLive(v) => {
                    self.play(std::slice::from_ref(&v), 0);
                    self.open_watch(v, ctx);
                }
                Msg::GoPage(p) => match p.as_str() {
                    "subs" => self.page = Page::Subs,
                    "live" => self.page = Page::Live,
                    _ => {}
                },
                Msg::OpenLivePage => {
                    self.live_cat = Some("Following".into());
                    self.page = Page::Live;
                }
                Msg::ChannelPosts(url, r, append) => {
                    if let Some(c) = self.channel.as_mut().filter(|c| c.url == url) {
                        c.posts_loading = false;
                        match r {
                            Ok((list, more)) => {
                                c.posts_more = more;
                                match (&mut c.posts, append) {
                                    (Some(Ok(old)), true) => old.extend(list),
                                    _ => c.posts = Some(Ok(list)),
                                }
                            }
                            Err(e) => c.posts = Some(Err(e)),
                        }
                    }
                }
                Msg::Translated(src, r) => {
                    TRANSLATED.with(|t| {
                        if let Some(e) = t.borrow_mut().get_mut(&src) {
                            *e = Some(r);
                        }
                    });
                }
                Msg::ChatReplay(id, mut msgs, at, done) => {
                    msgs.retain(|m| !chat_blocked(m));
                    if let Some(c) = self.chat.as_mut().filter(|c| c.video == id) {
                        c.got_any = true;
                        c.waiting = false;
                        c.done = done;
                        if let Some(at) = at {
                            c.later.clear();
                            c.from_ms = at;
                        }
                        let have: HashSet<String> = c.later.iter().map(|m| m.id.clone()).collect();
                        for m in msgs {
                            if !have.contains(&m.id) && m.t.unwrap_or(0) + 120_000 >= c.from_ms {
                                c.end_ms = c.end_ms.max(m.t.unwrap_or(0));
                                c.later.push_back(m);
                            }
                        }
                        if at.is_some() {
                            c.end_ms = c.end_ms.max(at.unwrap_or(0) + 1);
                        }
                        c.later.make_contiguous().sort_by_key(|m| m.t.unwrap_or(0));
                    }
                }
                Msg::Chat(id, r) => {
                    if let Some(c) = self.chat.as_mut().filter(|c| c.video == id) {
                        match r {
                            Ok(mut msgs) => {
                                msgs.retain(|m| !chat_blocked(m));
                                let now = ctx.input(|i| i.time);
                                let mut ping = false;
                                for m in msgs.iter_mut() {
                                    let low = m.text.to_lowercase();
                                    m.mention = c.me.iter().any(|h| low.contains(h.as_str()));
                                    ping |= m.mention && c.got_any; // not for old messages when you join
                                    if matches!(m.kind.as_str(), "paid" | "sticker" | "member") {
                                        c.pinned.push((m.clone(), now + 120.0));
                                    }
                                }
                                if c.pinned.len() > 8 {
                                    let n = c.pinned.len() - 8;
                                    c.pinned.drain(..n);
                                }
                                if ping && now - self.pinged_at > 3.0 {
                                    self.pinged_at = now;
                                    ping_sound();
                                }
                                c.got_any = true;
                                c.msgs.extend(msgs);
                                while c.msgs.len() > 200 {
                                    c.msgs.pop_front();
                                }
                            }
                            Err(e) => c.error = Some(e),
                        }
                    }
                }
                Msg::Suggest(q, list) => {
                    if q == self.query.trim() {
                        self.suggest = list;
                        self.suggest_sel = None;
                    }
                }
                Msg::TrayNext => {
                    if self.queue_pos + 1 < self.queue.len() {
                        self.step_short(1, ctx);
                    }
                }
                Msg::Sponsor(id, segs) => {
                    self.segments.insert(id, segs);
                }
                Msg::Media(id, m) => {
                    self.media_cache.insert(id, m);
                }
                Msg::ChannelHits(gen, r) => {
                    if self.gens.get(&Page::Search) == Some(&gen) {
                        let f = self.feeds.get_mut(&Page::Search).unwrap();
                        f.loading = false;
                        f.loaded = true;
                        match r {
                            Ok(h) => {
                                self.channel_hits = h;
                                f.error = None;
                            }
                            Err(e) => f.error = Some(e),
                        }
                    }
                }
                Msg::Details(id, r) => {
                    if let Ok(d) = &r {
                        self.media_cache.insert(id.clone(), d.media.clone());
                    }
                    if let Some(w) = self.watch.as_mut().filter(|w| w.video.id == id) {
                        w.details = Some(r);
                    }
                }
                Msg::LikeStatus(id, r) => {
                    if let Some(w) = self.watch.as_mut().filter(|w| w.video.id == id) {
                        match r {
                            Ok((liked, subbed)) => (w.liked, w.subscribed) = (Some(liked), subbed),
                            Err(_) => (w.liked, w.subscribed) = (None, None),
                        }
                    }
                }
                Msg::Dl(id, u) => self.download_update(id, u, ctx),
                Msg::Lists(page, gen, r) => {
                    if self.gens.get(&page) == Some(&gen) {
                        let f = self.feeds.get_mut(&page).unwrap();
                        f.loading = false;
                        f.loaded = true;
                        match r {
                            Ok(l) => {
                                f.lists = l;
                                f.error = None;
                            }
                            Err(e) => f.error = Some(e),
                        }
                    }
                }
                Msg::PlaylistLoaded(id, r) => {
                    if let Some(p) = self.playlist.as_mut().filter(|p| p.id == id) {
                        match r {
                            Ok((info, videos)) => {
                                // Hidden test option: RUSTYTUBE_PLAYALL=1 presses "Play all" once it loads.
                                let auto = std::env::var_os("RUSTYTUBE_PLAYALL").is_some() && self.now_playing.is_none() && !videos.is_empty();
                                let name = info.title.clone();
                                p.info = Some(info);
                                p.feed.set(Ok(videos.clone()));
                                if auto {
                                    self.play_in_playlist(&videos, 0, &name);
                                    self.open_watch(videos[0].clone(), ctx);
                                }
                            }
                            Err(e) => p.feed.set(Err(e)),
                        }
                    }
                }
                Msg::SaveOptions(video, r) => {
                    if let Some(d) = self.save.as_mut().filter(|d| d.video == video) {
                        d.options = Some(r);
                    }
                }
                Msg::SaveEdited(video, pid, r) => {
                    if let Some(d) = self.save.as_mut().filter(|d| d.video == video) {
                        if let Some(Ok(opts)) = d.options.as_mut() {
                            if let Some(o) = opts.iter_mut().find(|o| o.id == pid) {
                                o.busy = false;
                                if let Ok(s) = r {
                                    o.saved = s;
                                }
                            }
                        }
                        if let Err(e) = &r {
                            d.error = format!("Couldn't save: {e}");
                        }
                    }
                    if r.is_ok() {
                        // These lists changed: reload them next time.
                        self.feeds.get_mut(&Page::Playlists).unwrap().loaded = false;
                        if pid == "WL" {
                            self.feeds.get_mut(&Page::Later).unwrap().loaded = false;
                        }
                    }
                }
                Msg::PlaylistCreated(video, r) => {
                    let mut reload = false;
                    if let Some(d) = self.save.as_mut().filter(|d| d.video == video) {
                        d.creating = false;
                        match &r {
                            Ok(_) => {
                                d.show_new = false;
                                d.new_name.clear();
                                reload = true;
                            }
                            Err(e) => d.error = format!("Couldn't create the playlist: {e}"),
                        }
                    }
                    if r.is_ok() {
                        self.feeds.get_mut(&Page::Playlists).unwrap().loaded = false;
                    }
                    if reload {
                        self.open_save(ctx); // show the new playlist (with the video in it)
                    }
                }
                Msg::ChannelFeed(url, tab, r) => {
                    let mut ask_status = false;
                    if let Some(c) = self.channel.as_mut().filter(|c| c.url == url) {
                        let feed = c.feeds.entry(tab).or_default();
                        match r {
                            Ok((info, videos, lists)) => {
                                feed.set(Ok(videos));
                                feed.lists = lists;
                                if !matches!(c.info, Some(Ok(_))) {
                                    c.info = Some(Ok(info));
                                    ask_status = true;
                                }
                            }
                            Err(e) => {
                                if c.info.is_none() {
                                    c.info = Some(Err(e.clone()));
                                }
                                feed.set(Err(e));
                            }
                        }
                    }
                    if ask_status {
                        self.channel_subscription(None, ctx);
                    }
                }
                Msg::ChannelSub(url, r, change) => {
                    if let Some(c) = self.channel.as_mut().filter(|c| c.url == url) {
                        c.sub_busy = false;
                        match r {
                            Ok(now) => {
                                if change && now.is_some() && c.subscribed != now {
                                    if let Some(Ok(i)) = c.info.as_mut() {
                                        i.subs = i.subs.map(|n| if now == Some(true) { n + 1 } else { n.saturating_sub(1) });
                                    }
                                    self.feeds.get_mut(&Page::Subs).unwrap().loaded = false; // reload Subscriptions next time
                                    // Keep the video page's button in step if it shows this channel.
                                    let name = c.info.as_ref().and_then(|i| i.as_ref().ok()).map(|i| i.name.clone());
                                    if let Some(w) = self.watch.as_mut() {
                                        let same = w.details.as_ref().and_then(|d| d.as_ref().ok()).map(|d| d.channel.clone()) == name;
                                        if same {
                                            w.subscribed = now;
                                        }
                                    }
                                }
                                c.subscribed = now;
                                if change {
                                    self.status.clear();
                                }
                            }
                            Err(e) => {
                                if change {
                                    self.status = format!("Couldn't update your subscription: {e}");
                                }
                            }
                        }
                    }
                }
                Msg::Subscribed(id, r) => {
                    if let Some(w) = self.watch.as_mut().filter(|w| w.video.id == id) {
                        w.sub_busy = false;
                        match r {
                            Ok(now) => {
                                if w.subscribed != Some(now) {
                                    if let Some(Ok(d)) = w.details.as_mut() {
                                        d.subs = d.subs.map(|n| if now { n + 1 } else { n.saturating_sub(1) });
                                    }
                                }
                                w.subscribed = Some(now);
                                self.status.clear();
                                self.feeds.get_mut(&Page::Subs).unwrap().loaded = false; // reload Subscriptions next time
                            }
                            Err(e) => self.status = format!("Couldn't update your subscription: {e}"),
                        }
                    }
                }
                Msg::ThemePicture(kind, r) => {
                    if let Some(ed) = self.theme_editor.as_mut() {
                        ed.picking = None;
                        match r {
                            None => {} // cancelled
                            Some(Err(e)) => ed.message = Some(e),
                            Some(Ok(name)) => {
                                ed.message = None;
                                if kind == "logo" {
                                    ed.file.logo.image = name;
                                    ed.logo_picture = true;
                                } else {
                                    ed.file.background.image = name;
                                    ed.file.background.kind = "picture".into();
                                }
                            }
                        }
                    }
                }
                Msg::CommunityThemes(r) => {
                    self.community_loading = false;
                    self.community = Some(r);
                }
                Msg::Liked(id, r) => {
                    if let Some(w) = self.watch.as_mut().filter(|w| w.video.id == id) {
                        w.like_busy = false;
                        match r {
                            Ok(now_liked) => {
                                if let Some(Ok(d)) = w.details.as_mut() {
                                    d.likes = d.likes.map(|n| if now_liked { n + 1 } else { n.saturating_sub(1) });
                                }
                                w.liked = Some(now_liked);
                                self.status.clear();
                                self.feeds.get_mut(&Page::Liked).unwrap().loaded = false; // reload Liked videos next time
                            }
                            Err(e) => self.status = format!("Couldn't update your like: {e}"),
                        }
                    }
                }
                Msg::Commented(id, r, text) => {
                    self.comment_busy = false;
                    match r {
                        Ok(()) => {
                            self.status.clear();
                            self.comment_text.clear();
                            let me = self.config.current().cloned();
                            if let Some(Ok(page)) = self.watch.as_mut().filter(|w| w.video.id == id).and_then(|w| w.comments.as_mut()) {
                                let (author, photo) = me.map_or((String::new(), String::new()), |a| {
                                    (if a.handle.is_empty() { a.name.clone() } else { a.handle.clone() }, a.photo.clone())
                                });
                                page.comments.insert(0, Comment { author, text, time: "just now".into(), photo, ..Default::default() });
                            }
                        }
                        Err(e) => self.status = format!("Couldn't post your comment: {e}"),
                    }
                }
            }
        }
        slow_mark("messages");
        self.thumbs.update(ctx);
        EMOJI_IMGS.with(|t| {
            if let Some(t) = t.borrow_mut().as_mut() {
                t.update(ctx);
            }
        });
        slow_mark("thumbs");
        let now = ctx.input(|i| i.time);
        let signed = self.signed_in();

        // ----- Built-in player -----
        if let Some(v) = self.pending_play.take() {
            self.start_playback(frame, v);
        }
        slow_mark("start");
        if let Some(p) = self.player.as_mut() {
            p.update();
        }
        slow_mark("player draw");
        self.player_tick(ctx);
        self.update_preview(ctx);
        // Hidden test option: RUSTYTUBE_SCREENSHOT=1 saves a screenshot 4 s into the video.
        if std::env::var_os("RUSTYTUBE_SCREENSHOT").is_some() && now > 12.0 && self.player.as_ref().and_then(|p| p.get_f64("time-pos")).is_some_and(|t| t > 4.0) && !QUEUE_TEST_SHOT.swap(true, Ordering::Relaxed) {
            self.player_act(PlayerAct::Screenshot, ctx);
        }
        slow_mark("player tick");
        if let Some((v, a)) = ctx.data_mut(|d| {
            let id = egui::Id::new("card_act");
            let got = d.get_temp::<(Video, u8)>(id);
            d.remove::<(Video, u8)>(id);
            got
        }) {
            self.card_action(v, a, ctx);
        }
        // Hidden test option: RUSTYTUBE_HOVER=ID acts like the mouse resting on that video, then opens it after 8 s.
        if let Ok(mut id) = std::env::var("RUSTYTUBE_HOVER") {
            let t = ctx.input(|i| i.time);
            if id == "first" || id == "seq" {
                // "seq": the first 4 videos in turn, 10 s each, starting at 15 s.
                static FIRST: Mutex<Vec<String>> = Mutex::new(Vec::new());
                let mut f = FIRST.lock().unwrap();
                if f.is_empty() {
                    *f = self.feeds.get(&self.page).unwrap_or(&self.feeds[&Page::Home]).videos.iter().take(4).map(|v| v.id.clone()).collect();
                }
                let i = if id == "seq" { (((t - 15.0) / 10.0).max(0.0) as usize).min(3) } else { 0 };
                id = f.get(i).cloned().unwrap_or_default();
            } else if let Some(pat) = id.strip_prefix("pattern:") {
                // "pattern:0,-,0,1,-,1": card numbers (or "-" for none), 6 s each, starting at 15 s.
                static FIRST: Mutex<Vec<String>> = Mutex::new(Vec::new());
                let mut f = FIRST.lock().unwrap();
                if f.is_empty() {
                    *f = self.feeds.get(&self.page).unwrap_or(&self.feeds[&Page::Home]).videos.iter().take(8).map(|v| v.id.clone()).collect();
                }
                let steps: Vec<&str> = pat.split(',').collect();
                let k = (((t - 15.0) / 6.0).max(0.0) as usize).min(steps.len().saturating_sub(1));
                id = if t < 15.0 { String::new() } else { steps.get(k).and_then(|x| x.parse::<usize>().ok()).and_then(|n| f.get(n).cloned()).unwrap_or_else(|| "-".into()) };
                if id == "-" {
                    ctx.request_repaint_after(Duration::from_millis(200));
                    id.clear();
                }
            }
            let stay = std::env::var_os("RUSTYTUBE_HOVER_STAY").is_some(); // keep pointing, never open it
            if id.is_empty() {
                ctx.request_repaint_after(Duration::from_millis(200)); // For You hasn't loaded yet
            } else if t < std::env::var("RUSTYTUBE_HOVER_OPEN_AT").ok().and_then(|x| x.parse().ok()).unwrap_or(8.0) || stay {
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("hover_video"), id.clone()));
                ctx.request_repaint_after(Duration::from_millis(100));
            } else if !QUEUE_TEST_OPENED.swap(true, Ordering::Relaxed) {
                let v = Video { id, title: String::new(), channel: String::new(), channel_url: String::new(), duration: None, views: None, short: false, file: String::new(), live: false };
                self.play(&[v.clone()], 0);
                self.open_watch(v, ctx);
            }
        }
        // Mouse resting on a video for a moment: start finding its stream so it plays sooner.
        let hovered = ctx.data_mut(|d| {
            let id = egui::Id::new("hover_video");
            let got = d.get_temp::<String>(id);
            d.remove::<String>(id);
            got
        });
        let scrolling = ctx.input(|i| i.raw_scroll_delta != Vec2::ZERO || i.smooth_scroll_delta != Vec2::ZERO);
        if self.home_cached && self.page == Page::Home && (scrolling || hovered.is_some()) {
            self.home_touched = true;
        }
        self.hover_preview(frame, hovered.clone(), scrolling, ctx);
        self.free_idle_players(ctx);
        // Videos on screen: get their streams ready in the background, so pointing at one plays it quickly.
        let on_screen = ctx.data_mut(|d| d.remove_temp::<Vec<String>>(egui::Id::new("on_screen"))).unwrap_or_default();
        if scrolling {
            self.scrolled_at = now;
        }
        let focused = ctx.input(|i| i.focused);
        // Not while a video plays (it would take CPU and memory from it).
        let watching = self.now_playing.is_some() && self.player.as_ref().is_some_and(|p| p.get_flag("pause") == Some(false));
        // Nor while the page is still loading (last time's For You is about to be replaced).
        let watching = watching || self.feeds.get(&self.page).is_some_and(|f| f.loading);
        if !on_screen.is_empty() && focused && !watching && now - self.scrolled_at > 1.5 && now - self.bg_at > 1.0 && !self.config.hover_preview_off && !self.audio_only {
            self.bg_at = now;
            let testing = std::env::var_os("RUSTYTUBE_MUTE").is_some() && std::env::var_os("RUSTYTUBE_TEST_COOKIES").is_none();
            let cookies = if testing { None } else { self.config.current().map(|a| a.cookie_file.clone()) };
            let mut ids = on_screen;
            ids.dedup();
            ids.truncate(4); // the first few on screen: the ones you're most likely to point at
            self.streams.background(&ids, &video_format(self.config.quality), cookies);
        }
        match hovered {
            Some(_) if scrolling && self.hover.1 > 0.0 => self.hover.1 = now, // wait until scrolling stops
            Some(id) if id == self.hover.0 => {
                if self.hover.1 > 0.0 && now - self.hover.1 > 0.35 {
                    self.hover.1 = -1.0; // once per hover
                    self.prefetch_stream(&id);
                    // Set up the player now too (takes a moment the first time), not after the click.
                    if self.player.is_none() && self.player_error.is_none() {
                        match Player::new(frame, &self.egui_ctx, &self.display) {
                            Ok(p) => self.player = Some(p),
                            Err(e) => self.player_error = Some(e),
                        }
                    }
                }
            }
            Some(id) => self.hover = (id, now),
            None => self.hover = (String::new(), 0.0),
        }
        self.manage_chat(ctx);
        self.notif_tick(ctx);
        if let Some((url, name)) = ctx.data_mut(|d| d.remove_temp::<(String, String)>(egui::Id::new("block_req"))) {
            self.block_channel(&url, &name, ctx);
        }
        self.clip_tick(ctx);
        self.discord_tick(ctx);
        self.together_tick(ctx);
        self.together_window(ctx);
        // Hidden test option: RUSTYTUBE_PANELS=1 opens the transcript and clip panels once the video's details are in.
        if std::env::var_os("RUSTYTUBE_PANELS").is_some() && self.watch.as_ref().is_some_and(|w| w.details.as_ref().is_some_and(|d| d.is_ok())) && !QUEUE_TEST_PANELS.swap(true, Ordering::Relaxed) {
            self.open_transcript(Some(String::new()), ctx);
            if let Some(v) = self.watch.as_ref().map(|w| w.video.id.clone()) {
                self.clip = Some(Clip { video: v, start: 12.0, end: 19.5, gif: true, busy: false, result: None, preview: false });
            }
        }
        self.chat_replay_tick();
        self.chat_window(ctx);
        // Hidden test option: RUSTYTUBE_QUEUE=ID,ID adds videos to the queue once one plays.
        static QUEUE_TEST: AtomicBool = AtomicBool::new(false);
        if let (Ok(ids), Some(_)) = (std::env::var("RUSTYTUBE_QUEUE"), &self.now_playing) {
            if !QUEUE_TEST.swap(true, Ordering::Relaxed) {
                for id in ids.split(',') {
                    let v = Video { id: id.into(), title: format!("Test video {id}"), channel: String::new(), channel_url: String::new(), duration: None, views: None, short: false, file: String::new(), live: false };
                    self.card_action(v, CARD_QUEUE, ctx);
                }
                self.queue_open = true;
            }
        }
        // Closing the window hides it in the tray (unless that's switched off, or you chose Quit).
        if ctx.input(|i| i.viewport().close_requested()) && self.tray.is_some() && !self.config.tray_off && !QUITTING.load(Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.pip.is_some() {
                self.set_pip(false, ctx);
            }
            let c = ctx.clone();
            thread::spawn(move || tray_show_window(&c, false));
            if !self.config.tray_told {
                self.config.tray_told = true;
                self.config.save();
                alert(
                    "RustyTube is still running".into(),
                    "It's in the tray, so music keeps playing. Right-click its tray icon and pick Quit to close it, or switch this off in ⚙ Settings.".into(),
                    None,
                );
            }
        }
        // The tray icon's tooltip says what's playing.
        let title = self.now_playing.as_ref().map(|v| v.title.clone()).unwrap_or_default();
        if title != self.tray_title {
            self.tray_title = title.clone();
            #[cfg(target_os = "linux")]
            if let Some(t) = &self.tray {
                t.update(move |t| t.playing = title);
            }
            #[cfg(windows)]
            if let Some(t) = &self.tray {
                let tip = if title.is_empty() { "RustyTube".to_string() } else { format!("RustyTube: {}", title.chars().take(100).collect::<String>()) };
                let _ = t.icon.set_tooltip(Some(tip));
            }
        }
        // Resize a moment after the title bar comes or goes (Wayland ignores it otherwise).
        if let Some((size, at)) = self.pip_resize {
            if now >= at {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
                self.pip_resize = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        // Hidden test option: RUSTYTUBE_PIP=1 switches to picture-in-picture once a video plays.
        static PIP_TEST: AtomicBool = AtomicBool::new(false);
        if self.now_playing.is_some() && std::env::var_os("RUSTYTUBE_PIP").is_some() && !PIP_TEST.swap(true, Ordering::Relaxed) {
            self.set_pip(true, ctx);
            self.pip_test_back = now + 6.0;
        }
        if std::env::var("RUSTYTUBE_PIP").as_deref() == Ok("back") {
            let size = ctx.screen_rect().size();
            if ctx.data(|d| d.get_temp::<Vec2>(egui::Id::new("pip_test_size"))) != Some(size) {
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("pip_test_size"), size));
                eprintln!("window size: {size:?} pip: {}", self.pip.is_some());
            }
        }
        if self.pip_test_back > 0.0 && now > self.pip_test_back && std::env::var("RUSTYTUBE_PIP").as_deref() == Ok("back") {
            self.pip_test_back = 0.0;
            self.set_pip(false, ctx);
        }
        // A video that "ends" long before its real end lost its connection (or its YouTube link stopped
        // working): load it again with a fresh link and carry on from the same spot, instead of moving on.
        if let (Some(p), Some(v)) = (self.player.as_ref(), self.now_playing.clone()) {
            let (t, dur) = (p.get_f64("time-pos").unwrap_or(0.0), p.get_f64("duration").unwrap_or(0.0));
            let early = p.get_flag("eof-reached") == Some(true) && dur > 30.0 && t > 1.0 && t < dur - 15.0;
            if early && v.file.is_empty() && !v.live && now >= self.reviving_until {
                let tries = match &self.revive {
                    Some((id, n, at)) if *id == v.id && now - at < 600.0 => n + 1,
                    _ => 1,
                };
                if tries <= 3 {
                    plog(&format!("{} stopped at {t:.0}/{dur:.0} s: reloading (try {tries})", v.id));
                    self.revive = Some((v.id.clone(), tries, now));
                    self.reviving_until = now + 30.0;
                    for format in ["bestaudio/best".to_string(), video_format(self.config.quality)] {
                        self.streams.forget(&format!("{}|{format}", v.id));
                    }
                    self.next_start = Some((t - 2.0).max(0.0));
                    self.pending_play = Some(v.clone());
                    self.snack = Some(("The video stopped loading, so it's being loaded again from the same spot…".into(), now));
                    ctx.request_repaint();
                } else if tries == 4 {
                    self.revive = Some((v.id.clone(), tries, now));
                    self.snack = Some(("This video keeps stopping. Check your internet, or try again in a while.".into(), now));
                }
            }
        }
        let reviving = now < self.reviving_until;
        // Playlists: when a video ends, play the next one.
        if let (Some(name), Some(p), Some(v), false) = (self.queue_name.clone(), self.player.as_ref(), self.now_playing.clone(), reviving) {
            if p.get_flag("eof-reached") == Some(true) {
                if self.auto_done.as_deref() != Some(v.id.as_str()) && self.queue.get(self.queue_pos).is_some_and(|q| q.id == v.id) {
                    self.auto_done = Some(v.id.clone());
                    let i = self.queue_pos + 1;
                    if i < self.queue.len() {
                        let list = self.queue.clone();
                        let follow = self.page == Page::Watch && self.watch.as_ref().is_some_and(|w| w.video.id == v.id);
                        self.play_in_playlist(&list, i, &name);
                        if follow {
                            self.open_watch(list[i].clone(), ctx);
                        }
                    }
                }
            } else if p.get_flag("pause") != Some(true) {
                ctx.request_repaint_after(Duration::from_millis(500)); // notice when it ends
            }
        }
        // Autoplay: when a video ends (and there's no playlist), count down and play what YouTube suggests next.
        if self.queue_name.is_none() && !reviving {
            if let (Some(p), Some(v)) = (self.player.as_ref(), self.now_playing.clone()) {
                let at_end = p.get_flag("eof-reached") == Some(true);
                if at_end && !v.short && v.file.is_empty() && !self.config.autoplay_off && self.autoplay.is_none() && self.auto_done.as_deref() != Some(v.id.as_str()) {
                    self.auto_done = Some(v.id.clone());
                    if let Some(next) = self.watch.as_ref().filter(|w| w.video.id == v.id).and_then(|w| w.up_next.clone()) {
                        self.autoplay = Some((next.clone(), now + 8.0));
                        self.prefetch_stream(&next.id);
                    }
                } else if !at_end && self.autoplay.is_some() {
                    self.autoplay = None; // you went back into the video
                } else if !at_end && p.get_flag("pause") != Some(true) {
                    ctx.request_repaint_after(Duration::from_millis(500)); // notice when it ends
                }
            }
            if let Some((next, at)) = self.autoplay.clone() {
                if now >= at {
                    self.autoplay = None;
                    self.autoplay_go(next, ctx);
                } else {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            }
        }
        self.player_keys(ctx);
        if self.pip.is_some() {
            if self.now_playing.is_some() && self.player.is_some() {
                self.pip_view(ctx, now);
                return;
            }
            self.set_pip(false, ctx);
        }
        let extras = self.extras(false);
        if self.fullscreen {
            if let (Some(p), true) = (self.player.as_mut(), self.now_playing.is_some()) {
                let mut act = None;
                let extras = extras.clone();
                egui::CentralPanel::default().frame(egui::Frame::default().fill(Color32::BLACK)).show(ctx, |ui| {
                    let cover = None;
                    act = player_view(ui, p, ui.max_rect(), cover, &extras);
                });
                if let Some(a) = act {
                    self.player_act(a, ctx);
                }
                return;
            }
            self.fullscreen = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }

        // Is anything loading? (The logo's gear turns while it is.)
        let busy = self.feeds.values().any(|f| f.loading)
            || self.playlist.as_ref().is_some_and(|p| p.feed.loading)
            || self.channel.as_ref().is_some_and(|c| c.feeds.values().any(|f| f.loading))
            || self.watch.as_ref().is_some_and(|w| w.details.is_none() || w.comments.is_none());

        // ----- Top bar: logo, search box, audio toggle, sign in -----
        egui::TopBottomPanel::top("top")
            .exact_height(60.0)
            .show_separator_line(false)
            .frame(egui::Frame::default().fill(tc().panel).inner_margin(Margin::symmetric(16, 0)))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    // Logo: the gear (turns while something loads, nudges when you point at it).
                    let (badge, badge_resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
                    let step = std::f32::consts::TAU / LOGO_TEETH as f32;
                    let dt = ui.input(|i| i.stable_dt).min(0.1);
                    let busy = busy && self.look.logo.spin;
                    if busy {
                        self.logo_spin += dt * 2.4;
                        ui.ctx().request_repaint();
                    } else {
                        let nudge = if badge_resp.hovered() { step * 0.5 } else { 0.0 };
                        let target = ((self.logo_spin - nudge) / step).round() * step + nudge;
                        let diff = target - self.logo_spin;
                        if diff.abs() > 0.0005 {
                            self.logo_spin += diff * (1.0 - (-dt * 9.0).exp());
                            ui.ctx().request_repaint();
                        } else {
                            self.logo_spin = target;
                        }
                    }
                    // A picture logo stands upright unless something is loading.
                    let spin = if self.logo.picture.is_some() && !busy { 0.0 } else { self.logo_spin };
                    self.logo.paint(ui, badge, spin);
                    ui.add_space(7.0);
                    // A very narrow window: just the gear, no "RustyTube" (and no account name), to make room.
                    let tiny = ctx.screen_rect().width() < 820.0;
                    self.topbar_tiny = tiny;
                    if tiny {
                        if badge_resp.clicked() {
                            self.page = Page::Home;
                        }
                    } else {
                        let l = &self.look.logo;
                        let logo = ui.add(egui::Label::new(RichText::new(&l.word1).size(21.0).strong().color(l.word1_color.unwrap_or(tc().text))).sense(Sense::click())).union(badge_resp);
                        let logo2 = ui.add(egui::Label::new(RichText::new(&l.word2).size(21.0).strong().color(l.word2_color.unwrap_or(tc().accent))).sense(Sense::click()));
                        if logo.clicked() || logo2.clicked() {
                            self.page = Page::Home;
                        }
                    }
                    ui.spacing_mut().item_spacing.x = 8.0;

                    // Leave room for the buttons on the right (measured last frame), so nothing overlaps.
                    let right_w = if self.topbar_right_w > 0.0 { self.topbar_right_w } else { 460.0 };
                    let free = ui.available_width() - right_w - 56.0 - 8.0 * 3.0 - 24.0; // search button, gaps, margin
                    let box_w = (free * 0.85).clamp(90.0, 620.0);
                    ui.add_space(((free - box_w) / 2.0).clamp(12.0, 200.0));
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .hint_text("Search")
                            .desired_width(box_w)
                            .margin(Margin::symmetric(16, 8))
                            .font(FontId::proportional(15.0)),
                    );
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let go = ui.add(egui::Button::new(RichText::new("🔍").size(16.0)).min_size(Vec2::new(56.0, 36.0)));
                    // Hidden test option: RUSTYTUBE_TYPE=words types into the search box on start.
                    if let Ok(t) = std::env::var("RUSTYTUBE_TYPE") {
                        if ctx.data(|d| d.get_temp::<bool>(egui::Id::new("typed"))).is_none() {
                            ctx.data_mut(|d| d.insert_temp(egui::Id::new("typed"), true));
                            self.query = t;
                            self.suggest_at = now;
                            edit.request_focus();
                        }
                    }
                    // Suggestions under the search box while you type.
                    let typing = edit.has_focus();
                    if edit.changed() {
                        self.suggest_at = now;
                        self.suggest_sel = None;
                    }
                    let q = self.query.trim().to_string();
                    if typing && !q.is_empty() && q != self.suggest_for && now - self.suggest_at > 0.2 {
                        self.suggest_for = q.clone();
                        let (tx, c, q) = (self.tx.clone(), ctx.clone(), q.clone());
                        thread::spawn(move || {
                            let list = fetch_suggestions(&q);
                            let _ = tx.send(Msg::Suggest(q, list));
                            c.request_repaint();
                        });
                    } else if typing && q != self.suggest_for {
                        ctx.request_repaint_after(Duration::from_millis(220));
                    }
                    let items: Vec<(String, bool)> = if q.is_empty() {
                        self.history.searches.iter().take(8).map(|s| (s.clone(), true)).collect()
                    } else {
                        self.suggest.iter().map(|s| (s.clone(), false)).collect()
                    };
                    let pointer_on_list = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| self.suggest_rect.contains(p));
                    let mut picked = None;
                    if (typing || pointer_on_list) && !items.is_empty() {
                        if typing {
                            let (down, up) = ui.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)));
                            let n = items.len();
                            if down {
                                self.suggest_sel = Some(self.suggest_sel.map_or(0, |s| (s + 1) % n));
                            }
                            if up {
                                self.suggest_sel = Some(self.suggest_sel.map_or(n - 1, |s| (s + n - 1) % n));
                            }
                        }
                        let area = egui::Area::new(egui::Id::new("suggest"))
                            .order(egui::Order::Foreground)
                            .fixed_pos(edit.rect.left_bottom() + Vec2::new(0.0, 4.0))
                            .show(ctx, |ui| {
                                egui::Frame::default()
                                    .fill(tc().window)
                                    .stroke(egui::Stroke::new(1.0_f32, tc().border))
                                    .corner_radius(rr(12))
                                    .inner_margin(Margin::symmetric(0, 8))
                                    .show(ui, |ui| {
                                        ui.set_width(edit.rect.width());
                                        for (i, (text, recent)) in items.iter().enumerate() {
                                            let (r, resp) = ui.allocate_exact_size(Vec2::new(edit.rect.width(), 32.0), Sense::click());
                                            if resp.hovered() || self.suggest_sel == Some(i) {
                                                ui.painter().rect_filled(r, 0.0, tc().hover);
                                            }
                                            let icon = if *recent { "🕘" } else { "🔍" };
                                            ui.painter().text(r.left_center() + Vec2::new(16.0, 0.0), Align2::LEFT_CENTER, icon, FontId::proportional(14.0), tc().sub);
                                            ui.painter().text(r.left_center() + Vec2::new(44.0, 0.0), Align2::LEFT_CENTER, text, FontId::proportional(15.0), tc().text);
                                            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                                picked = Some(text.clone());
                                            }
                                        }
                                    });
                            });
                        self.suggest_rect = area.response.rect;
                    } else {
                        self.suggest_rect = Rect::NOTHING;
                    }
                    if enter {
                        if let Some((t, _)) = self.suggest_sel.and_then(|i| items.get(i)) {
                            self.query = t.clone();
                        }
                    }
                    if let Some(t) = picked {
                        self.query = t;
                        self.suggest_rect = Rect::NOTHING;
                        self.start_search(ctx);
                    } else if enter || go.clicked() {
                        self.suggest_rect = Rect::NOTHING;
                        self.start_search(ctx);
                    }

                    let compact = ctx.screen_rect().width() < 1180.0;
                    let right = ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.account_menu(ui, now, ctx);
                        ui.add_space(4.0);
                        if self.signed_in() {
                            self.notif_bell(ui, now, ctx);
                            ui.add_space(2.0);
                        }
                        let label = match &self.together {
                            Some(t) => format!(" 👥 {} ", t.members.len() + 1),
                            None => " 👥 ".to_string(),
                        };
                        let b = egui::Button::new(RichText::new(label).color(if self.together.is_some() { tc().bg } else { tc().text }));
                        let b = if self.together.is_some() { b.fill(rgb(62, 166, 255)) } else { b };
                        if ui.add(b).on_hover_text("Watch together").clicked() {
                            self.together_open = !self.together_open;
                        }
                        if ui.selectable_label(self.audio_only, if compact { " 🎧 " } else { " 🎧 Audio only " }).on_hover_text("Audio only: play just the sound (saves data)").clicked() {
                            self.audio_only = !self.audio_only;
                        }
                        ui.add_space(4.0);
                        if ui.button(" ⚙ ").on_hover_text("Settings").clicked() {
                            self.settings_open = !self.settings_open;
                            if self.settings_open {
                                self.shortcut_on_desktop = os::desktop_shortcut_path().exists();
                            }
                        }
                        if ui.button(" 🎨 ").on_hover_text("Themes").clicked() {
                            self.themes_open = !self.themes_open;
                        }
                        let (icon, tip) = if self.pal_to.light { ("🌙", "Switch to dark") } else { ("☀", "Switch to light") };
                        if ui.button(format!(" {icon} ")).on_hover_text(tip).clicked() {
                            self.toggle_light(now);
                        }
                        ui.min_rect().width()
                    });
                    // Remember how wide the buttons were, for sizing the search box next frame.
                    if (right.inner - self.topbar_right_w).abs() > 1.0 {
                        self.topbar_right_w = right.inner;
                        ctx.request_repaint();
                    }
                });
            });

        // ----- Mini-player at the bottom (when you leave the watch page) -----
        let watching_it = self.page == Page::Watch && self.watch.as_ref().map(|w| &w.video.id) == self.now_playing.as_ref().map(|v| &v.id);
        if let (Some(v), false) = (self.now_playing.clone(), watching_it) {
            let mut open = false;
            let mut close = false;
            egui::TopBottomPanel::bottom("mini")
                .exact_height(76.0)
                .frame(egui::Frame::default().fill(tc().window).inner_margin(Margin::symmetric(12, 6)))
                .show(ctx, |ui| {
                    ui.horizontal_centered(|ui| {
                        if let Some(p) = self.player.as_mut() {
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(112.0, 63.0), Sense::click());
                            let ppp = ctx.pixels_per_point();
                            p.want_size = [(112.0 * ppp) as i32, (63.0 * ppp) as i32];
                            ui.painter().rect_filled(rect, rr(6), Color32::BLACK);
                            ui.painter().image(p.texture_id, rect, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                            open |= resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                        }
                        ui.add_space(6.0);
                        let text = ui.vertical(|ui| {
                            ui.set_max_width((ui.available_width() - 120.0).max(100.0));
                            let t = ui.add(egui::Label::new(RichText::new(&v.title).color(tc().text)).truncate().sense(Sense::click()));
                            let c = ui.add(egui::Label::new(RichText::new(&v.channel).size(12.5).color(tc().sub)).truncate().sense(Sense::click()));
                            t.union(c)
                        });
                        open |= text.inner.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(egui::Button::new(RichText::new("🗙").size(18.0)).frame(false)).on_hover_text("Stop").clicked() {
                                close = true;
                            }
                            if let Some(p) = &self.player {
                                let paused = p.get_flag("pause").unwrap_or(false);
                                if ui.add(egui::Button::new(RichText::new(if paused { "▶" } else { "⏸" }).size(20.0)).frame(false)).clicked() {
                                    p.command(&["cycle", "pause"]);
                                }
                            }
                        });
                    });
                });
            if close {
                self.stop_playback();
            } else if open {
                if self.watch.as_ref().map(|w| &w.video.id) == Some(&v.id) {
                    self.prev_page = self.page;
                    self.page = Page::Watch;
                } else {
                    self.open_watch(v, ctx);
                }
            }
        }

        // ----- Left sidebar -----
        let mut search_again = None;
        egui::SidePanel::left("nav")
            .exact_width(210.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::default().fill(tc().panel).inner_margin(Margin::symmetric(12, 8)))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let mut items = vec![(Page::Home, "🏠   For You"), (Page::Shorts, "⚡   Shorts"), (Page::Gaming, "🎮   Gaming"), (Page::Live, "🔴   Live"), (Page::Movies, "🎬   Movies")];
                if signed {
                    items.push((Page::Subs, "📺   Subscriptions"));
                }
                for (page, label) in items {
                    if nav_item(ui, label, self.page == page) {
                        self.page = page;
                    }
                }
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);
                ui.label(RichText::new("  You").size(15.0).color(tc().text));
                ui.add_space(4.0);
                let mut you = vec![(Page::History, "🕘   History")];
                if signed {
                    you.push((Page::Liked, "👍   Liked videos"));
                    you.push((Page::Later, "⏰   Watch later"));
                    you.push((Page::Playlists, "☰   Playlists"));
                }
                you.push((Page::Downloads, "⬇   Downloads"));
                you.push((Page::Offline, "📁   Watch offline"));
                you.push((Page::Stats, "📊   Your stats"));
                for (page, label) in you {
                    if nav_item(ui, label, self.page == page) {
                        self.page = page;
                    }
                }
                if !signed {
                    ui.add_space(6.0);
                    ui.label(RichText::new("  Sign in to see your subscriptions,\n  likes and recommendations.").size(12.5).color(tc().sub));
                }
                if !self.history.searches.is_empty() {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(RichText::new("  Recent searches").size(15.0).color(tc().text));
                    ui.add_space(4.0);
                    for q in self.history.searches.iter().take(8) {
                        if nav_item(ui, &format!("🔎  {q}"), false) {
                            search_again = Some(q.clone());
                        }
                    }
                }
            });
        if let Some(q) = search_again {
            self.query = q;
            self.start_search(ctx);
        }

        // Load a page the first time you open it. (Shorts waits for For You, which it uses.)
        let page = self.page;
        let local_history = page == Page::History && !signed;
        let needs_load = !matches!(page, Page::Watch | Page::Channel | Page::Playlist | Page::Downloads | Page::Offline | Page::Stats | Page::Movies) && {
            let f = &self.feeds[&page];
            !f.loaded && !f.loading && page != Page::Search && !local_history
        };
        if needs_load && !(page == Page::Shorts && self.feeds[&Page::Home].loading && self.feeds[&Page::Home].videos.is_empty()) {
            self.load(page, ctx);
        }

        if self.signin_open {
            if cfg!(target_os = "android") {
                self.quest_signin_window(ctx);
            } else {
                self.signin_window(ctx);
            }
        } else if let Some(stop) = self.link_stop.take() {
            let _ = stop.send(()); // the window was closed: stop waiting for a PC
            self.link_rx = None;
            self.link_code.clear();
        }
        if self.send_open {
            self.send_login_window(ctx);
        }
        if self.save.is_some() {
            self.save_window(ctx);
        }
        if self.themes_open {
            self.themes_window(ctx, now);
        }
        if self.theme_editor.is_some() {
            self.theme_editor_window(ctx, now);
        }
        if self.settings_open {
            self.settings_window(ctx);
            self.update_notes_window(ctx);
        }
        // For You: near the bottom? Load more.
        let near_end = ctx.data_mut(|d| {
            let id = egui::Id::new("grid_end");
            let got = d.get_temp::<bool>(id).unwrap_or(false);
            d.remove::<bool>(id);
            got
        });
        if near_end {
            match self.page {
                Page::Home => self.load_more(Page::Home, ctx),
                Page::Gaming if self.gaming_game.is_some() => self.game_more(ctx),
                Page::Gaming => self.load_more(Page::Gaming, ctx),
                Page::Live if self.live_cat.as_deref() == Some("Following") => {}
                Page::Live if self.live_cat.is_some() => self.live_more(ctx),
                Page::Movies => self.movie_more(ctx),
                Page::Live => self.load_more(Page::Live, ctx),
                _ => {}
            }
        }
        let more_loading = match self.page {
            Page::Home => self.feeds[&Page::Home].more_loading,
            Page::Gaming => match &self.gaming_game {
                Some(g) => self.game_feeds.get(g).is_some_and(|f| f.loading && !f.videos.is_empty()),
                None => self.feeds[&Page::Gaming].more_loading,
            },
            Page::Movies => self.movie_feeds.get(&self.movie_cat).is_some_and(|f| f.loading && !f.videos.is_empty()),
            Page::Live => match &self.live_cat {
                Some(c) => self.live_feeds.get(c).is_some_and(|f| f.loading && !f.videos.is_empty()),
                None => self.feeds[&Page::Live].more_loading,
            },
            _ => false,
        };
        if more_loading {
            egui::Area::new(egui::Id::new("more_loading"))
                .order(egui::Order::Foreground)
                .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, if self.now_playing.is_some() { -96.0 } else { -20.0 }))
                .interactable(false)
                .show(ctx, |ui| {
                    egui::Frame::default().fill(Color32::from_gray(30)).corner_radius(rr(10)).inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().color(Color32::WHITE));
                            ui.label(RichText::new("Loading more videos…").color(Color32::WHITE));
                        });
                    });
                });
        }
        // A short message at the bottom ("Added to queue: ...").
        if let Some((text, at)) = self.snack.clone() {
            let age = now - at;
            if age > 4.0 {
                self.snack = None;
            } else {
                let fade = (((4.0 - age) / 0.3).min(age / 0.2)).clamp(0.0, 1.0) as f32;
                egui::Area::new(egui::Id::new("snack"))
                    .order(egui::Order::Foreground)
                    .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -96.0))
                    .interactable(false)
                    .show(ctx, |ui| {
                        ui.multiply_opacity(fade);
                        egui::Frame::default().fill(Color32::from_gray(30)).corner_radius(rr(10)).inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
                            ui.label(RichText::new(text).color(Color32::WHITE));
                        });
                    });
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }

        // Pages fade and slide in when you open one.
        let view_key = format!(
            "{:?}|{}|{}|{}",
            page,
            if page == Page::Watch { self.watch.as_ref().map_or("", |w| w.video.id.as_str()) } else { "" },
            if page == Page::Channel { self.channel.as_ref().map_or("", |c| c.url.as_str()) } else { "" },
            if page == Page::Playlist { self.playlist.as_ref().map_or("", |p| p.id.as_str()) } else { "" },
        );
        if view_key != self.view_key {
            self.view_key = view_key;
            self.view_changed = now;
        }
        let enter = (((now - self.view_changed) / 0.25).clamp(0.0, 1.0)) as f32;
        if enter < 1.0 {
            ctx.request_repaint();
        }
        let enter = egui::emath::easing::cubic_out(enter);

        // ----- Main area -----
        egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(tc().panel).inner_margin(Margin { left: 8, right: 8, top: 8, bottom: 0 }))
            .show(ctx, |ui| {
                ui.multiply_opacity(0.15 + 0.85 * enter);
                ui.add_space(12.0 * (1.0 - enter));
                if page == Page::Watch {
                    self.watch_view(ui, now, ctx);
                    return;
                }
                if !self.status.is_empty() {
                    ui.label(RichText::new(&self.status).color(tc().error));
                }
                self.update_banner(ui, ctx);
                if !self.account_warning.is_empty() {
                    ui.label(RichText::new(format!("⚠ {}", self.account_warning)).color(Color32::from_rgb(255, 190, 90)));
                }
                if page == Page::Channel {
                    self.channel_view(ui, now, ctx);
                    return;
                }
                if page == Page::Playlist {
                    self.playlist_view(ui, now, ctx);
                    return;
                }
                if page == Page::Downloads {
                    self.downloads_view(ui, now, ctx);
                    return;
                }
                if page == Page::Offline {
                    self.offline_view(ui, now, ctx);
                    return;
                }
                if page == Page::Stats {
                    self.stats_view(ui);
                    return;
                }
                let search_title = format!("Results for “{}”", self.search_title);
                let (title, button) = match page {
                    Page::Home => ("For You", Some("⟳ Refresh")),
                    Page::Shorts => ("Shorts", Some("⟳ Refresh")),
                    Page::Gaming => ("Gaming", Some("⟳ Refresh")),
                    Page::Live => ("Live", Some("⟳ Refresh")),
                    Page::Movies => ("Movies", Some("⟳ Refresh")),
                    Page::Subs => ("Subscriptions", Some("⟳ Refresh")),
                    Page::Liked => ("Liked videos", Some("⟳ Refresh")),
                    Page::Later => ("Watch later", Some("⟳ Refresh")),
                    Page::History if signed => ("YouTube history", Some("⟳ Refresh")),
                    Page::History => ("History", Some("🗑 Clear history")),
                    Page::Search => (search_title.as_str(), None),
                    Page::Playlists => ("Playlists", Some("⟳ Refresh")),
                    Page::Watch | Page::Channel | Page::Playlist | Page::Downloads | Page::Offline | Page::Stats => ("", None),
                };
                if header(ui, title, button) {
                    if local_history {
                        self.history = History::default();
                        self.history.save();
                    } else if !self.feeds[&page].loading {
                        if page == Page::Gaming {
                            self.game_feeds.clear(); // fresh videos for the game you picked, too
                        }
                        if page == Page::Live {
                            self.live_feeds.clear(); // who's live changes all the time
                        }
                        if page == Page::Movies {
                            self.movie_feeds.clear();
                        }
                        self.load(page, ctx);
                    }
                }
                if page == Page::Search {
                    let mut f = self.search_filter;
                    let mut changed = false;
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        ui.label(RichText::new("Filters:").color(tc().sub));
                        changed |= filter_menu(ui, &mut f.date, &DATE_NAMES);
                        changed |= filter_menu(ui, &mut f.kind, &KIND_NAMES);
                        changed |= filter_menu(ui, &mut f.dur, &DUR_NAMES);
                        ui.label(RichText::new("   Sort by:").color(tc().sub));
                        changed |= filter_menu(ui, &mut f.sort, &SORT_NAMES);
                        if f != SearchFilter::default() && ui.button(" ✖ Clear ").clicked() {
                            f = SearchFilter::default();
                            changed = true;
                        }
                    });
                    ui.add_space(8.0);
                    if changed {
                        self.search_filter = f;
                        self.load(Page::Search, ctx);
                    }
                    if f.kind >= 2 {
                        let feed = &self.feeds[&page];
                        if let Some(e) = &feed.error {
                            ui.label(RichText::new(format!("⚠ {e}")).color(tc().error));
                        }
                        if feed.loading {
                            ui.add_space(80.0);
                            ui.vertical_centered(|ui| {
                                ui.spinner();
                                ui.label(RichText::new("Searching…").color(tc().sub));
                            });
                            return;
                        }
                        if f.kind == 3 {
                            if let Some(i) = playlist_grid(ui, &feed.lists, &mut self.thumbs, now) {
                                let p = self.feeds[&page].lists[i].clone();
                                self.open_playlist(&p.id, &p.title, ctx);
                            }
                            return;
                        }
                        let mut open = None;
                        let (hits, thumbs) = (&self.channel_hits, &mut self.thumbs);
                        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                            if hits.is_empty() {
                                ui.label(RichText::new("  No channels found.").color(tc().sub));
                            }
                            for (i, h) in hits.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.add_space(16.0);
                                    let photo = round_photo(ui, thumbs, &h.photo, &h.name, 88.0, now);
                                    ui.add_space(16.0);
                                    let name = ui.vertical(|ui| {
                                        ui.add_space(22.0);
                                        let r = ui.add(egui::Label::new(RichText::new(&h.name).size(17.0).strong().color(tc().text)).sense(Sense::click()));
                                        if let Some(n) = h.subs {
                                            ui.label(RichText::new(format!("{} subscribers", fmt_count(n))).size(13.0).color(tc().sub));
                                        }
                                        r
                                    });
                                    if photo.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() || name.inner.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                        open = Some(i);
                                    }
                                });
                                ui.add_space(12.0);
                            }
                        });
                        if let Some(i) = open {
                            let h = self.channel_hits[i].clone();
                            self.open_channel(&h.url, &h.name, ctx);
                        }
                        return;
                    }
                }
                if page == Page::Playlists {
                    let feed = &self.feeds[&page];
                    if let Some(e) = &feed.error {
                        ui.label(RichText::new(format!("⚠ {e}")).color(tc().error));
                    }
                    if feed.loading && feed.lists.is_empty() {
                        ui.add_space(80.0);
                        ui.vertical_centered(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Loading…").color(tc().sub));
                        });
                        return;
                    }
                    if let Some(i) = playlist_grid(ui, &feed.lists, &mut self.thumbs, now) {
                        let p = self.feeds[&page].lists[i].clone();
                        self.open_playlist(&p.id, &p.title, ctx);
                    }
                    return;
                }
                if page == Page::Home && !signed && self.history.watched.is_empty() {
                    ui.label(RichText::new("  Sign in, or watch a few videos, and this page will learn what you like.").color(tc().sub));
                    ui.add_space(8.0);
                }
                if page == Page::Shorts {
                    ui.label(RichText::new("  Tip: in the player press  >  or Enter for the next short,  <  to go back.").color(tc().sub));
                    ui.add_space(8.0);
                }

                // History: search it, pause it.
                let mut found: Option<Vec<Video>> = None;
                if page == Page::Gaming {
                    found = self.gaming_bar(ui, ctx);
                }
                if page == Page::Live {
                    found = self.live_bar(ui, ctx);
                }
                if page == Page::Movies {
                    found = Some(self.movies_bar(ui, ctx));
                }
                if page == Page::History {
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        ui.add(egui::TextEdit::singleline(&mut self.history_query).hint_text("🔍  Search your history").desired_width(280.0));
                        if !self.history_query.is_empty() && ui.button(" ✖ ").on_hover_text("Clear the search").clicked() {
                            self.history_query.clear();
                        }
                        ui.add_space(12.0);
                        let paused = self.config.history_paused;
                        let label = if paused { "▶  Turn history back on" } else { "⏸  Pause history" };
                        let tip = "While history is paused, videos you watch aren't added to your history, here or on YouTube.";
                        if ui.button(label).on_hover_text(tip).clicked() {
                            self.config.history_paused = !paused;
                            self.config.save();
                        }
                    });
                    if self.config.history_paused {
                        ui.label(RichText::new("   ⏸  History is paused: videos you watch now aren't added, here or on YouTube.").color(tc().accent));
                    }
                    ui.label(RichText::new("   Right-click a video to remove it from your history.").size(12.5).color(tc().sub));
                    ui.add_space(6.0);
                    let q = self.history_query.trim().to_lowercase();
                    if !q.is_empty() {
                        let src = if local_history { &self.history.watched } else { &self.feeds[&page].videos };
                        found = Some(src.iter().filter(|v| v.title.to_lowercase().contains(&q) || v.channel.to_lowercase().contains(&q)).cloned().collect());
                    }
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("history_page"), true));
                }
                let clicked = if let Some(f) = &found {
                    if f.is_empty() && page == Page::History {
                        let more = if local_history { "" } else { " (only your most recent videos are searched)" };
                        ui.label(RichText::new(format!("  Nothing matches “{}”{more}.", self.history_query.trim())).color(tc().sub));
                    }
                    grid(ui, f, &mut self.thumbs, now, false)
                } else if local_history {
                    if self.history.watched.is_empty() {
                        ui.label(RichText::new("  Nothing here yet.").color(tc().sub));
                    }
                    grid(ui, &self.history.watched, &mut self.thumbs, now, false)
                } else {
                    feed_view(ui, &self.feeds[&page], &mut self.thumbs, now, page == Page::Shorts)
                };
                ctx.data_mut(|d| d.remove::<bool>(egui::Id::new("history_page")));
                let list = || found.clone().unwrap_or_else(|| if local_history { self.history.watched.clone() } else { self.feeds[&page].videos.clone() });
                match clicked {
                    Some(GridClick::Video(i)) => {
                        let list = list();
                        self.play(&list, i);
                        self.open_watch(list[i].clone(), ctx);
                    }
                    Some(GridClick::Channel(i)) => {
                        let v = list()[i].clone();
                        self.open_channel(&v.channel_url, &v.channel, ctx);
                    }
                    None => {}
                }
            });
    }
}

/// RustyTube for Meta Quest starts here (see quest/).
#[cfg(target_os = "android")]
pub fn android_run(a: winit::platform::android::activity::AndroidApp) {
    android::setup(&a);
    let options = eframe::NativeOptions { android_app: Some(a), ..Default::default() };
    if let Err(e) = eframe::run_native("RustyTube", options, Box::new(|cc| Ok(Box::new(App::new(cc))))) {
        eprintln!("RustyTube stopped: {e}");
    }
}

#[cfg_attr(target_os = "android", allow(dead_code))]
fn main() -> eframe::Result {
    os::setup();
    // Hidden test mode: `rustytube --test-details VIDEO_ID` prints what the watch page would load.
    let args: Vec<String> = std::env::args().collect();
    // Hidden test: `rustytube --test-clip VIDEO_ID START END gif|mp4` saves a clip and prints where.
    if args.get(1).map(String::as_str) == Some("--test-clip") && args.len() >= 6 {
        let v = Video { id: args[2].clone(), title: String::new(), channel: String::new(), channel_url: String::new(), duration: None, views: None, short: false, file: String::new(), live: false };
        let (a, b) = (args[3].parse().unwrap_or(0.0), args[4].parse().unwrap_or(5.0));
        println!("{:?}", make_clip(&v, "RustyTube test clip", a, b, args[5] == "gif", None));
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--version") {
        println!("RustyTube {}", update::current());
        return Ok(());
    }
    // `rustytube --finish-update …`: the last step of updating the Windows zip version (see update.rs).
    if args.get(1).map(String::as_str) == Some("--finish-update") {
        std::process::exit(update::finish_update_cli(&args[2..]));
    }
    // `rustytube --update-now`: update RustyTube without opening it (also used by the automatic tests).
    if args.get(1).map(String::as_str) == Some("--update-now") {
        std::process::exit(update::update_now_cli());
    }
    // `rustytube --write-icons DIR` writes the logo as PNG icons (for the app menu).
    if args.get(1).map(String::as_str) == Some("--write-icons") {
        match write_icons(args.get(2).map_or(".", String::as_str)) {
            Ok(()) => println!("icons written"),
            Err(e) => println!("ERROR: {e}"),
        }
        return Ok(());
    }
    // `rustytube --alerts`: the small background checker for new uploads (started by the setting).
    if args.get(1).map(String::as_str) == Some("--alerts") {
        alerts_loop();
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--alerts-once") {
        println!("new uploads: {}", alerts_check());
        thread::sleep(Duration::from_secs(2));
        return Ok(());
    }
    // `rustytube --open VIDEO_ID` (from a notification) / `--page subs`.
    match (args.get(1).map(String::as_str), args.get(2)) {
        (Some("--open"), Some(id)) => {
            std::env::set_var("RUSTYTUBE_OPEN", id);
            std::env::set_var("RUSTYTUBE_AUTOPLAY", "1");
        }
        (Some("--page"), Some(p)) => std::env::set_var("RUSTYTUBE_PAGE", p),
        _ => {}
    }
    if args.get(1).map(String::as_str) == Some("--check-ytdlp") {
        match ytdlp_info() {
            Ok(i) => println!("installed {} latest {} old {} update with: {}", i.installed, i.latest, i.old, i.how),
            Err(e) => println!("ERROR: {e}"),
        }
        return Ok(());
    }
    if args.get(1).map(String::as_str) == Some("--test-details") {
        let (config, _) = Config::load();
        let id = args.get(2).map_or("5C_HPTJg5ek", String::as_str);
        match fetch_details(id) {
            Ok(d) => println!(
                "details OK: {:?} by {}; chapters {}, subtitles {:?}, qualities {:?}",
                d.title,
                d.channel,
                d.media.chapters.len(),
                d.media.subs.iter().map(|t| &t.name).collect::<Vec<_>>(),
                d.media.heights
            ),
            Err(e) => println!("details ERROR: {e}"),
        }
        match fetch_comments(config.current().map(|a| a.cookie_file.clone()), id, None) {
            Ok(p) => println!(
                "comments OK: {} (more: {}), first: {:?}, can like: {}, can reply: {}",
                p.comments.len(),
                p.more.is_some(),
                p.comments.first().map(|c| (&c.author, &c.text)),
                p.comments.first().is_some_and(|c| c.like_action.is_some()),
                p.comments.first().is_some_and(|c| c.reply_params.is_some())
            ),
            Err(e) => println!("comments ERROR: {e}"),
        }
        let segs = fetch_segments(id);
        println!("sponsorblock: {:?}", segs.iter().map(|s| (s.cat.as_str(), s.start as u32, s.end as u32)).collect::<Vec<_>>());
        if let Some(q) = args.get(3) {
            println!("search url: {}", search_url(q, &SearchFilter { date: 3, kind: 1, dur: 2, sort: 2 }));
        }
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(
                // Hidden test option: RUSTYTUBE_SIZE=WxH
                std::env::var("RUSTYTUBE_SIZE").ok().and_then(|v| v.split_once('x').and_then(|(w, h)| Some([w.parse::<f32>().ok()?, h.parse::<f32>().ok()?]))).unwrap_or([1280.0, 800.0]),
            )
            .with_min_inner_size([640.0, 420.0])
            .with_app_id("rustytube")
            .with_icon(logo_icon()),
        ..Default::default()
    };
    // Already running? Show that window instead of opening a second RustyTube (test copies skip this).
    let cmd = match (args.get(1).map(String::as_str), args.get(2)) {
        (Some("--open"), Some(id)) => format!("open {id}"),
        (Some("--page"), Some(p)) => format!("page {p}"),
        _ => "show".to_string(),
    };
    if single_instance() && wake_running_copy(&cmd) {
        return Ok(());
    }
    let r = eframe::run_native("RustyTube", options, Box::new(|cc| Ok(Box::new(App::new(cc)))));
    // Everything is saved by now. Skip the libraries' clean-up, which can get stuck.
    if single_instance() {
        os::instance_done();
    }
    if let Err(e) = r {
        eprintln!("{e}");
        end_now(1);
    }
    end_now(0)
}

// ---------- Faster video start: find the stream before you click ----------

/// Where a video's picture and sound can be downloaded from (found by yt-dlp ahead of time).
#[derive(Clone)]
struct Stream {
    video: String,
    audio: Option<String>,
    ua: Option<String>, // the browser name YouTube expects with these links
    found: std::time::Instant,
    live: bool, // a live stream (only used for previews: the player looks live streams up fresh)
}

type StreamJob = (String, String, String, Option<String>); // key, id, format, cookies

#[derive(Default)]
struct StreamJobs {
    now: Option<StreamJob>,  // the video you're pointing at (always first)
    later: Vec<StreamJob>,   // videos on screen, looked up while nothing else is wanted
    failed: HashMap<String, std::time::Instant>,
    busy: HashSet<String>, // being looked up right now
}

/// Last time's For You (saved so it shows at once next time).
#[derive(Serialize, Deserialize)]
struct ForYouCache {
    account: String, // whose it is ("" = signed out)
    saved: u64,
    videos: Vec<Video>,
}

fn for_you_cache_path() -> PathBuf {
    os::cache_base().join("rustytube").join("for-you.json")
}

fn load_for_you_cache(config: &Config) -> Option<Vec<Video>> {
    let c: ForYouCache = serde_json::from_slice(&std::fs::read(for_you_cache_path()).ok()?).ok()?;
    let account = config.current().map(|a| a.cookie_file.clone()).unwrap_or_default();
    // A day old at most, and only the same account's.
    (c.account == account && seconds_now().saturating_sub(c.saved) < 24 * 3600).then_some(c.videos)
}

fn save_for_you_cache(config: &Config, videos: &[Video]) {
    let c = ForYouCache {
        account: config.current().map(|a| a.cookie_file.clone()).unwrap_or_default(),
        saved: seconds_now(),
        videos: videos.iter().take(60).cloned().collect(),
    };
    if let Ok(json) = serde_json::to_vec(&c) {
        let path = for_you_cache_path();
        let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(tmp, path);
        }
    }
}

/// A short note in preview.log (in RustyTube's data folder), to see later why a preview was slow.
/// It only holds video ids and timings, and is restarted when it gets big.
fn plog(msg: &str) {
    use std::io::Write;
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let t = START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64();
    let path = data_dir().join("preview.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 300_000) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{} +{t:.1}s {msg}", std::process::id());
    }
    if std::env::var_os("RUSTYTUBE_PROFILE").is_some() {
        eprintln!("PROFILE {msg}");
    }
}

/// Looks up streams in the background, two at a time: one helper only ever does the video you point at,
/// so it never waits behind the videos on screen.
#[derive(Clone)]
struct Streams {
    found: Arc<Mutex<HashMap<String, Stream>>>,
    jobs: Arc<(Mutex<StreamJobs>, std::sync::Condvar)>,
}

impl Streams {
    fn new() -> Self {
        let s = Streams { found: Arc::new(Mutex::new(HashMap::new())), jobs: Arc::new((Mutex::new(StreamJobs::default()), std::sync::Condvar::new())) };
        // Each lookup runs yt-dlp, which takes about 1.5 s of CPU and briefly ~350 MB: two at a time at most.
        for worker in 0..2 {
            let me = s.clone();
            thread::spawn(move || loop {
                let (job, urgent) = {
                    let (lock, cv) = &*me.jobs;
                    let mut j = lock.lock().unwrap();
                    loop {
                        if let Some(x) = j.now.take() {
                            if j.busy.contains(&x.0) {
                                continue; // another helper is already on it
                            }
                            break (x, true);
                        }
                        // Helper 0 is kept free for the video you point at.
                        if worker > 0 {
                            if let Some(i) = j.later.iter().position(|x| !j.busy.contains(&x.0)) {
                                break (j.later.remove(i), false);
                            }
                        }
                        j = cv.wait(j).unwrap();
                    }
                };
                let (key, id, format, cookies) = job;
                if me.get(&key).is_some() {
                    continue;
                }
                me.jobs.0.lock().unwrap().busy.insert(key.clone());
                let t0 = std::time::Instant::now();
                let found = look_up_stream(&id, &format, cookies.as_deref());
                plog(&format!("stream {id} looked up in {:.1} s ({}, {})", t0.elapsed().as_secs_f64(), if found.is_some() { "ok" } else { "failed" }, if urgent { "pointed at" } else { "on screen" }));
                if let Some(s) = found {
                    me.found.lock().unwrap().insert(key.clone(), s);
                }
                let (lock, cv) = &*me.jobs;
                let mut j = lock.lock().unwrap();
                j.busy.remove(&key);
                if me.get(&key).is_none() {
                    j.failed.insert(key, std::time::Instant::now());
                }
                cv.notify_all(); // a job might have been waiting for this one to finish
            });
        }
        s
    }

    /// A stream found less than 3 hours ago (YouTube's links stop working after about 6).
    fn get(&self, key: &str) -> Option<Stream> {
        let mut m = self.found.lock().unwrap();
        // Live streams can end, so their links are kept for 20 minutes only.
        m.retain(|_, s| s.found.elapsed() < Duration::from_secs(if s.live { 20 * 60 } else { 3 * 3600 }));
        m.get(key).cloned()
    }

    /// This link didn't play after all: look it up again next time.
    fn forget(&self, key: &str) {
        self.found.lock().unwrap().remove(key);
    }

    /// Start finding a stream now (replaces any urgent lookup that hasn't started yet).
    fn prefetch(&self, id: &str, format: &str, cookies: Option<String>) {
        let key = format!("{id}|{format}");
        if self.get(&key).is_some() {
            return;
        }
        let (lock, cv) = &*self.jobs;
        let mut j = lock.lock().unwrap();
        j.failed.remove(&key);
        j.now = Some((key, id.to_string(), format.to_string(), cookies));
        cv.notify_all();
    }

    /// Did looking this up fail (and nothing is trying again right now)?
    fn has_failed(&self, key: &str) -> bool {
        let j = self.jobs.0.lock().unwrap();
        j.failed.contains_key(key) && !j.busy.contains(key) && j.now.as_ref().is_none_or(|n| n.0 != key)
    }

    /// The videos on screen now: look them up when there's nothing more urgent (replaces the old list).
    fn background(&self, ids: &[String], format: &str, cookies: Option<String>) {
        let (lock, cv) = &*self.jobs;
        let mut j = lock.lock().unwrap();
        j.failed.retain(|_, t| t.elapsed() < Duration::from_secs(120));
        let list: Vec<StreamJob> = ids
            .iter()
            .map(|id| (format!("{id}|{format}"), id.clone(), format.to_string(), cookies.clone()))
            .filter(|(k, ..)| self.get(k).is_none() && !j.failed.contains_key(k))
            .collect();
        j.later = list;
        cv.notify_one();
    }
}

/// A private copy of a cookie file, so two yt-dlp runs never write to the same file at once.
fn cookie_copy(cookies: &str) -> Option<PathBuf> {
    let dir = os::runtime_dir();
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let path = dir.join(format!("rustytube-cookies-{}-{n}.txt", std::process::id()));
    std::fs::copy(cookies, &path).ok()?;
    os::make_private(&path);
    Some(path)
}

/// Ask yt-dlp for a video's stream links, and check YouTube really serves them.
/// YouTube hands out several kinds of link and some are refused (error 403) unless yt-dlp itself
/// downloads them, so if one kind is refused we ask for another.
fn look_up_stream(id: &str, format: &str, cookies: Option<&str>) -> Option<Stream> {
    // Since December 2026 YouTube refuses the normal web links unless they carry an extra proof token,
    // so the embedded player's links (which still work, up to 1080p) come first; android_vr (360p) is the last resort.
    let clients: &[&str] = if cookies.is_some() { &["web_embedded", "web_safari", "", "android_vr"] } else { &["web_embedded", "", "android_vr", "web_safari"] };
    let jar = cookies.and_then(cookie_copy);
    let mut result = None;
    for client in clients {
        // A lookup that hangs (slow network, a fussy video) gives up after 30 s instead of blocking.
        let mut cmd = os::tool("yt-dlp");
        cmd.args(["--socket-timeout", "10", "--no-warnings", "--no-playlist", "-f", format, "-O", "%(.{is_live,url,requested_formats,http_headers})j"]);
        let tc0 = std::time::Instant::now();
        let cname = if client.is_empty() { "default" } else { client };
        if !client.is_empty() {
            cmd.arg("--extractor-args").arg(format!("youtube:player_client={client}"));
        }
        if let Some(j) = &jar {
            cmd.arg("--cookies").arg(j);
        }
        cmd.arg(format!("https://www.youtube.com/watch?v={id}"));
        let Some(v) = os::output_timeout(cmd, 30).ok().and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok()) else {
            plog(&format!("  {id} {cname}: no links ({:.1} s)", tc0.elapsed().as_secs_f64()));
            continue;
        };
        let live = v["is_live"].as_bool() == Some(true);
        let found = std::time::Instant::now();
        let url = |f: &serde_json::Value| f["url"].as_str().map(String::from);
        let (video, audio, headers) = match v["requested_formats"].as_array() {
            Some(parts) => {
                let Some(video) = parts.iter().find(|f| f["vcodec"].as_str() != Some("none")).or(parts.first()).and_then(url) else { continue };
                let audio = parts.iter().find(|f| f["vcodec"].as_str() == Some("none") && f["url"].as_str() != Some(&video)).and_then(url);
                (video, audio, parts[0]["http_headers"].clone())
            }
            None => match url(&v) {
                Some(u) => (u, None, v["http_headers"].clone()),
                None => continue,
            },
        };
        let ua = headers["User-Agent"].as_str().map(String::from);
        if link_works(&video, ua.as_deref()) {
            result = Some(Stream { video, audio, ua, found, live });
            break;
        }
        plog(&format!("  {id} {cname}: link refused ({:.1} s)", tc0.elapsed().as_secs_f64()));
    }
    if let Some(j) = jar {
        let _ = std::fs::remove_file(j);
    }
    result
}

/// Does YouTube serve this link? (Asks for the first kilobyte only.)
fn link_works(url: &str, ua: Option<&str>) -> bool {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(5)).build();
    let mut req = agent.get(url).set("Range", "bytes=0-1023");
    if let Some(ua) = ua {
        req = req.set("User-Agent", ua);
    }
    req.call().is_ok_and(|r| r.status() < 300)
}

/// Load a found stream into a player.
fn load_stream(p: &Player, s: &Stream) {
    p.command(&["change-list", "audio-files", "clr", ""]);
    if let Some(a) = &s.audio {
        p.command(&["change-list", "audio-files", "append", a]);
    }
    if let Some(ua) = &s.ua {
        p.set("user-agent", ua);
    }
    p.command(&["loadfile", &s.video, "replace"]);
}

/// Add a video to your YouTube history (what the player does by itself when it looks the video up).
fn mark_watched_later(id: &str, cookies: &str) {
    let (id, cookies) = (id.to_string(), cookies.to_string());
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(5)); // after the video has started
        let Some(jar) = cookie_copy(&cookies) else { return };
        let _ = os::tool("yt-dlp")
            .args(["--no-warnings", "--no-playlist", "--simulate", "--mark-watched", "-f", "bestaudio/best", "--cookies"])
            .arg(&jar)
            .arg(format!("https://www.youtube.com/watch?v={id}"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = std::fs::remove_file(jar);
    });
}

// ---------- Thumbnails saved on disk ----------

fn thumb_dir() -> PathBuf {
    os::cache_base().join("rustytube").join("thumbs")
}

/// Keep the thumbnail folder small: past 2500 pictures, delete the oldest down to 2000.
fn trim_thumb_dir() {
    thread::spawn(|| {
        let Ok(rd) = std::fs::read_dir(thumb_dir()) else { return };
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
            .flatten()
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        if files.len() <= 2500 {
            return;
        }
        files.sort();
        let extra = files.len() - 2000;
        for (_, p) in files.into_iter().take(extra) {
            let _ = std::fs::remove_file(p);
        }
    });
}

static PLAY_T0: Mutex<Option<(String, std::time::Instant)>> = Mutex::new(None);

// Hidden test option: with RUSTYTUBE_PROFILE, frames slower than 30 ms say which part was slow.
thread_local! {
    static SLOW: std::cell::RefCell<Vec<(&'static str, std::time::Instant)>> = const { std::cell::RefCell::new(Vec::new()) };
}
struct SlowFrame(bool);
impl SlowFrame {
    fn start() -> Self {
        let on = std::env::var_os("RUSTYTUBE_PROFILE").is_some();
        if on {
            SLOW.with(|s| {
                let mut s = s.borrow_mut();
                s.clear();
                s.push(("begin", std::time::Instant::now()));
            });
        }
        SlowFrame(on)
    }
}
fn slow_mark(what: &'static str) {
    SLOW.with(|s| {
        let mut s = s.borrow_mut();
        if !s.is_empty() {
            s.push((what, std::time::Instant::now()));
        }
    });
}
impl Drop for SlowFrame {
    fn drop(&mut self) {
        if !self.0 {
            return;
        }
        slow_mark("pages");
        SLOW.with(|s| {
            let s = s.borrow();
            let total = s.last().unwrap().1 - s[0].1;
            if total > Duration::from_millis(30) {
                let parts: Vec<String> = s.windows(2).map(|w| format!("{} {:.0}", w[1].0, (w[1].1 - w[0].1).as_secs_f64() * 1000.0)).collect();
                eprintln!("PROFILE slow frame {:.0} ms: {}", total.as_secs_f64() * 1000.0, parts.join(", "));
            }
        });
    }
}

static QUEUE_TEST_OPENED: AtomicBool = AtomicBool::new(false);

// ---------- Return YouTube Dislike ----------

/// Estimated dislikes for a video, from returnyoutubedislikeapi.com (only the video id is sent).
fn fetch_dislikes(id: &str) -> Option<u64> {
    let body = ureq::get(&format!("https://returnyoutubedislikeapi.com/votes?videoId={id}")).timeout(Duration::from_secs(8)).call().ok()?.into_string().ok()?;
    let v: serde_json::Value = serde_json::from_str(&body).ok()?;
    v["dislikes"].as_u64()
}

// ---------- Screenshots ----------

fn pictures_dir() -> PathBuf {
    os::user_dir("PICTURES", "Pictures")
}

// ---------- Is yt-dlp up to date? ----------

#[derive(Clone)]
struct YtDlpInfo {
    installed: String,
    latest: String,
    how: String, // the command that updates it
    old: bool,
}

fn version_parts(v: &str) -> Vec<u64> {
    v.trim().split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect()
}

fn ytdlp_info() -> Result<YtDlpInfo, String> {
    let out = os::tool("yt-dlp").arg("--version").stdin(Stdio::null()).output().map_err(|_| "yt-dlp isn't installed".to_string())?;
    let installed = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let body = ureq::get("https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest")
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(10))
        .call()
        .map_err(|_| "no connection to GitHub".to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let latest = v["tag_name"].as_str().ok_or("GitHub gave no version")?.to_string();
    // How was it installed? (pacman, pipx, or yt-dlp's own file)
    let path = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).map(|d| d.join("yt-dlp")).find(|f| f.exists()))
        .flatten()
        .unwrap_or_default();
    let by_pacman = Command::new("pacman").arg("-Qqo").arg(&path).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    let how = if cfg!(windows) {
        "yt-dlp -U".to_string() // the copy RustyTube brings along updates itself (the "Update now" button)
    } else if by_pacman {
        "sudo pacman -Syu".to_string()
    } else if path.to_string_lossy().contains("pipx") || std::fs::read_link(&path).is_ok_and(|l| l.to_string_lossy().contains("pipx")) {
        "pipx upgrade yt-dlp".to_string()
    } else {
        "yt-dlp -U".to_string()
    };
    let old = version_parts(&installed) < version_parts(&latest);
    Ok(YtDlpInfo { installed, latest, how, old })
}

static QUEUE_TEST_SHOT: AtomicBool = AtomicBool::new(false);

static QUEUE_TEST_SCROLLED: AtomicBool = AtomicBool::new(false);

/// A small white speaker (with an ✕ when muted, sound waves when not), centred on `c`.
fn speaker_icon(p: &egui::Painter, c: egui::Pos2, muted: bool) {
    let o = c + Vec2::new(-4.0, 0.0);
    let white = Color32::WHITE;
    let pts = vec![
        o + Vec2::new(-5.0, -3.0),
        o + Vec2::new(-2.0, -3.0),
        o + Vec2::new(2.5, -7.0),
        o + Vec2::new(2.5, 7.0),
        o + Vec2::new(-2.0, 3.0),
        o + Vec2::new(-5.0, 3.0),
    ];
    p.add(egui::Shape::convex_polygon(pts, white, egui::Stroke::NONE));
    let stroke = egui::Stroke::new(1.8_f32, white);
    if muted {
        let x = o + Vec2::new(9.0, 0.0);
        p.line_segment([x + Vec2::new(-3.5, -3.5), x + Vec2::new(3.5, 3.5)], stroke);
        p.line_segment([x + Vec2::new(-3.5, 3.5), x + Vec2::new(3.5, -3.5)], stroke);
    } else {
        for r in [5.5_f32, 9.5] {
            let arc: Vec<egui::Pos2> = (0..=8).map(|i| {
                let a = -0.8 + 1.6 * i as f32 / 8.0;
                o + Vec2::new(2.5 + r * a.cos(), r * a.sin())
            }).collect();
            p.add(egui::Shape::line(arc, stroke));
        }
    }
}
