// Embedded video player.
//
// mpv (through libmpv) decodes the video, using the graphics card when it can, and
// draws each frame into an OpenGL texture. RustyTube shows that texture inside its
// own window like any other image. mpv tells us when a new frame is ready, so the
// window only redraws as often as the video needs.

use eframe::egui;
use eframe::glow::{self, HasContext};
use std::ffi::{c_char, c_int, c_void, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

// ----- The parts of libmpv's C interface we use (see /usr/include/mpv/*.h) -----

#[repr(C)]
struct RenderParam {
    kind: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct GlInitParams {
    get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    ctx: *mut c_void,
}

#[repr(C)]
struct GlFbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    internal_format: c_int,
}

#[repr(C)]
struct Event {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

const PARAM_INVALID: c_int = 0;
const PARAM_API_TYPE: c_int = 1;
const PARAM_OPENGL_INIT_PARAMS: c_int = 2;
const PARAM_OPENGL_FBO: c_int = 3;
const PARAM_FLIP_Y: c_int = 4;
const PARAM_X11_DISPLAY: c_int = 8;
const PARAM_WL_DISPLAY: c_int = 9;
const PARAM_BLOCK_FOR_TARGET_TIME: c_int = 12;
const FORMAT_FLAG: c_int = 3;
const FORMAT_DOUBLE: c_int = 5;
const EVENT_END_FILE: c_int = 7;
const EVENT_FILE_LOADED: c_int = 8;
const EVENT_PROPERTY_CHANGE: c_int = 22;

#[repr(C)]
struct EventProperty {
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
}

/// Values mpv sends us whenever they change, so reading them never waits for a busy player.
const WATCHED_NUMBERS: [&str; 5] = ["time-pos", "duration", "speed", "volume", "demuxer-cache-time"];
const WATCHED_FLAGS: [&str; 4] = ["pause", "eof-reached", "mute", "paused-for-cache"];
const UPDATE_FRAME: u64 = 1;

// libmpv is loaded when the first player starts (not linked at build time), so one build works with
// whichever version a Linux distro ships (libmpv.so.2 or the older .so.1), and on Windows with the
// libmpv-2.dll that sits next to rustytube.exe.

macro_rules! mpv_api {
    ($($name:ident($($arg:ident: $ty:ty),*) $(-> $ret:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct MpvLib {
            _lib: libloading::Library,
            $($name: unsafe extern "C" fn($($ty),*) $(-> $ret)?,)*
        }
        impl MpvLib {
            unsafe fn load(lib: libloading::Library) -> Result<MpvLib, String> {
                $(let $name = *lib.get::<unsafe extern "C" fn($($ty),*) $(-> $ret)?>(concat!(stringify!($name), "\0").as_bytes())
                    .map_err(|e| format!("libmpv is too old ({}: {e})", stringify!($name)))?;)*
                Ok(MpvLib { _lib: lib, $($name,)* })
            }
        }
        $(
            #[allow(clippy::too_many_arguments)]
            unsafe fn $name($($arg: $ty),*) $(-> $ret)? {
                (mpv_lib().expect("libmpv was checked when the player started").$name)($($arg),*)
            }
        )*
    };
}

mpv_api! {
    mpv_create() -> *mut c_void;
    mpv_initialize(h: *mut c_void) -> c_int;
    mpv_set_option_string(h: *mut c_void, name: *const c_char, data: *const c_char) -> c_int;
    mpv_set_property_string(h: *mut c_void, name: *const c_char, data: *const c_char) -> c_int;
    mpv_get_property(h: *mut c_void, name: *const c_char, format: c_int, data: *mut c_void) -> c_int;
    mpv_command(h: *mut c_void, args: *mut *const c_char) -> c_int;
    mpv_error_string(error: c_int) -> *const c_char;
    mpv_wait_event(h: *mut c_void, timeout: f64) -> *mut Event;
    mpv_observe_property(h: *mut c_void, reply_userdata: u64, name: *const c_char, format: c_int) -> c_int;
    mpv_terminate_destroy(h: *mut c_void);
    mpv_render_context_create(res: *mut *mut c_void, mpv: *mut c_void, params: *mut RenderParam) -> c_int;
    mpv_render_context_set_update_callback(ctx: *mut c_void, cb: unsafe extern "C" fn(*mut c_void), cb_ctx: *mut c_void);
    mpv_render_context_update(ctx: *mut c_void) -> u64;
    mpv_render_context_render(ctx: *mut c_void, params: *mut RenderParam) -> c_int;
    mpv_render_context_free(ctx: *mut c_void);
}

/// Open the first library that exists out of `names` (next to the program first, on Windows).
fn open_lib(names: &[&str]) -> Result<libloading::Library, String> {
    let mut last = String::new();
    let here = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
    for name in names {
        if cfg!(windows) {
            if let Some(dir) = &here {
                if let Ok(l) = unsafe { libloading::Library::new(dir.join(name)) } {
                    return Ok(l);
                }
            }
        }
        match unsafe { libloading::Library::new(name) } {
            Ok(l) => return Ok(l),
            Err(e) => last = e.to_string(),
        }
    }
    Err(last)
}

/// libmpv, loaded once. An error here means mpv isn't installed.
fn mpv_lib() -> Result<&'static MpvLib, String> {
    static LIB: std::sync::OnceLock<Result<MpvLib, String>> = std::sync::OnceLock::new();
    LIB.get_or_init(|| {
        let names: &[&str] = if cfg!(windows) { &["libmpv-2.dll", "mpv-2.dll", "mpv-1.dll"] } else { &["libmpv.so.2", "libmpv.so.1", "libmpv.so"] };
        let lib = open_lib(names).map_err(|e| format!("The video player (libmpv) isn't installed: {e}"))?;
        unsafe { MpvLib::load(lib) }
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Is libmpv there? (Checked before the first player starts.)
pub fn mpv_available() -> Result<(), String> {
    mpv_lib().map(|_| ())
}

/// mpv asks for OpenGL functions by name; we ask the system's OpenGL loader for them.
unsafe extern "C" fn get_proc_address(_ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    type GetProc = unsafe extern "system" fn(*const c_char) -> *mut c_void;
    struct Gl {
        get: Option<GetProc>,
        lib: Option<libloading::Library>,
    }
    unsafe impl Send for Gl {}
    unsafe impl Sync for Gl {}
    static GL: std::sync::OnceLock<Gl> = std::sync::OnceLock::new();
    let gl = GL.get_or_init(|| {
        // Linux: the window uses EGL. Windows: WGL (wglGetProcAddress, plus opengl32.dll itself for the oldest functions).
        let (names, getter): (&[&str], &[u8]) = if cfg!(windows) { (&["opengl32.dll"], b"wglGetProcAddress\0") } else { (&["libEGL.so.1", "libEGL.so"], b"eglGetProcAddress\0") };
        let lib = open_lib(names).ok();
        let get = lib.as_ref().and_then(|l| l.get::<GetProc>(getter).ok().map(|f| *f));
        Gl { get, lib }
    });
    let mut p = gl.get.map_or(std::ptr::null_mut(), |f| f(name));
    // wglGetProcAddress gives 0, 1, 2, 3 or -1 for functions it doesn't handle.
    if (p as isize) >= -1 && (p as isize) <= 3 {
        p = std::ptr::null_mut();
    }
    if p.is_null() {
        if let Some(l) = &gl.lib {
            let n = std::ffi::CStr::from_ptr(name).to_bytes_with_nul();
            p = l.get::<*mut c_void>(n).map(|s| *s).unwrap_or(std::ptr::null_mut());
        }
    }
    p
}

/// Shared with mpv's thread: "a new frame is ready, please redraw".
struct Shared {
    egui: egui::Context,
    dirty: AtomicBool,
}

unsafe extern "C" fn on_update(ptr: *mut c_void) {
    let shared = &*(ptr as *const Shared);
    shared.dirty.store(true, Ordering::Release);
    // A tiny delay rather than "now": egui draws twice for every "now" request, which would draw the
    // whole window two times for each video frame.
    shared.egui.request_repaint_after(std::time::Duration::from_micros(1));
}

/// The native display of the window (lets mpv use hardware decoding without copies).
pub enum NativeDisplay {
    Wayland(*mut c_void),
    X11(*mut c_void),
    Unknown,
}

pub struct Player {
    mpv: *mut c_void,
    render: *mut c_void,
    shared: Box<Shared>,
    gl: Arc<glow::Context>,
    tex: glow::Texture,
    fbo: glow::Framebuffer,
    /// Show this in egui to see the video.
    pub texture_id: egui::TextureId,
    size: [i32; 2],
    /// Size (in pixels) the video is shown at; set by the UI every frame.
    pub want_size: [i32; 2],
    /// True once the current video has finished.
    pub ended: bool,
    /// Goes up by one each time a new video has loaded.
    pub loaded: u64,
    /// Goes up by one each time a video stops (finished, stopped, or failed to open).
    pub ends: u64,
    /// A tiny copy of the picture (for ambient mode), updated a few times a second when wanted.
    ambient_tex: glow::Texture,
    ambient_fbo: glow::Framebuffer,
    mip_fbo: glow::Framebuffer,
    pub ambient_id: egui::TextureId,
    /// Set by the UI each frame it shows the ambient glow.
    pub want_ambient: bool,
    ambient_at: Instant,
    numbers: std::collections::HashMap<&'static str, f64>,
    flags: std::collections::HashMap<&'static str, bool>,
}

/// Lets another thread (the tray icon) control playback. libmpv allows this.
pub struct Remote(*mut c_void);
unsafe impl Send for Remote {}
unsafe impl Sync for Remote {}

impl Remote {
    pub fn command(&self, args: &[&str]) {
        let owned: Vec<CString> = args.iter().map(|a| cstr(a)).collect();
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        unsafe {
            mpv_command(self.0, ptrs.as_mut_ptr());
        }
    }
}

fn cstr(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap()
}

impl Player {
    pub fn new(frame: &mut eframe::Frame, egui_ctx: &egui::Context, display: &NativeDisplay) -> Result<Player, String> {
        let gl = frame.gl().cloned().ok_or("This window has no OpenGL context")?;
        mpv_available()?;
        unsafe {
            let t0 = Instant::now();
            let mpv = mpv_create();
            if mpv.is_null() {
                return Err("Could not start mpv".into());
            }
            let opts = [
                ("vo", "libmpv"),
                ("hwdec", "auto-safe"), // decode on the graphics card when possible
                ("keep-open", "yes"),
                ("idle", "yes"),
                ("osc", "no"),
                ("input-default-bindings", "no"),
                ("terminal", "no"),
                ("ytdl", "yes"),
                ("audio-client-name", "RustyTube"),
                // Keep less video in memory than mpv's default (still about a minute ahead at 1080p).
                ("demuxer-max-bytes", "32MiB"),
                ("demuxer-max-back-bytes", "8MiB"),
                // If the connection drops for a moment, reconnect instead of treating it as the end of the video.
                ("stream-lavf-o", "reconnect=1,reconnect_streamed=1,reconnect_on_network_error=1,reconnect_delay_max=5"),
                // Subtitles a bit higher, clear of the player's control bar.
                ("sub-margin-y", "64"),
                ("sub-font-size", "40"),
            ];
            for (k, v) in opts {
                mpv_set_option_string(mpv, cstr(k).as_ptr(), cstr(v).as_ptr());
            }
            // Android (Meta Quest): mpv's secure connections need the list of trusted certificates the app brings.
            #[cfg(target_os = "android")]
            if let Ok(ca) = std::env::var("SSL_CERT_FILE") {
                mpv_set_option_string(mpv, cstr("tls-ca-file").as_ptr(), cstr(&ca).as_ptr());
                mpv_set_option_string(mpv, cstr("tls-verify").as_ptr(), cstr("yes").as_ptr());
            }
            // Android: there's no yt-dlp on the system, so point mpv at the app's own (libytdlp.so).
            #[cfg(target_os = "android")]
            if let Ok(libs) = std::env::var("RUSTYTUBE_ANDROID_LIBS") {
                let o = format!("ytdl_hook-ytdl_path={libs}/libytdlp.so");
                mpv_set_option_string(mpv, cstr("script-opts").as_ptr(), cstr(&o).as_ptr());
            }
            // Hidden test option: RUSTYTUBE_MPV_OPTS="hwdec=no;vo=..." sets more mpv options (for testing on new devices).
            for (k, v) in std::env::var("RUSTYTUBE_MPV_OPTS").unwrap_or_default().split(';').filter_map(|kv| kv.split_once('=')) {
                mpv_set_option_string(mpv, cstr(k.trim()).as_ptr(), cstr(v.trim()).as_ptr());
            }
            // Hidden test option: RUSTYTUBE_MPV_LOG=FILE makes mpv write what it's doing there.
            if let Ok(f) = std::env::var("RUSTYTUBE_MPV_LOG") {
                mpv_set_option_string(mpv, cstr("log-file").as_ptr(), cstr(&f).as_ptr());
            }
            if mpv_initialize(mpv) < 0 {
                mpv_terminate_destroy(mpv);
                return Err("Could not start mpv".into());
            }
            for name in WATCHED_NUMBERS {
                mpv_observe_property(mpv, 1, cstr(name).as_ptr(), FORMAT_DOUBLE);
            }
            for name in WATCHED_FLAGS {
                mpv_observe_property(mpv, 2, cstr(name).as_ptr(), FORMAT_FLAG);
            }

            let t1 = t0.elapsed();
            let api = cstr("opengl");
            let mut init = GlInitParams { get_proc_address, ctx: std::ptr::null_mut() };
            let mut params = vec![
                RenderParam { kind: PARAM_API_TYPE, data: api.as_ptr() as *mut c_void },
                RenderParam { kind: PARAM_OPENGL_INIT_PARAMS, data: &mut init as *mut _ as *mut c_void },
            ];
            match display {
                NativeDisplay::Wayland(d) => params.push(RenderParam { kind: PARAM_WL_DISPLAY, data: *d }),
                NativeDisplay::X11(d) => params.push(RenderParam { kind: PARAM_X11_DISPLAY, data: *d }),
                NativeDisplay::Unknown => {}
            }
            params.push(RenderParam { kind: PARAM_INVALID, data: std::ptr::null_mut() });
            let mut render = std::ptr::null_mut();
            if mpv_render_context_create(&mut render, mpv, params.as_mut_ptr()) < 0 {
                mpv_terminate_destroy(mpv);
                return Err("mpv could not draw into this window".into());
            }

            if std::env::var_os("RUSTYTUBE_PROFILE").is_some() {
                eprintln!("PROFILE player: mpv start {:.0} ms, drawing setup {:.0} ms", t1.as_secs_f64() * 1000.0, (t0.elapsed() - t1).as_secs_f64() * 1000.0);
            }
            let shared = Box::new(Shared { egui: egui_ctx.clone(), dirty: AtomicBool::new(true) });
            mpv_render_context_set_update_callback(render, on_update, &*shared as *const Shared as *mut c_void);

            // The texture mpv draws into, and the framebuffer that points at it.
            let tex = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, 16, 16, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(None));
            let fbo = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(tex), 0);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            let texture_id = frame.register_native_glow_texture(tex);

            // The tiny ambient copy (32×18 pixels: stretched out, it's a soft blur of colours).
            let ambient_tex = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(ambient_tex));
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, 32, 18, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(None));
            let ambient_fbo = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(ambient_fbo));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(ambient_tex), 0);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            let ambient_id = frame.register_native_glow_texture(ambient_tex);
            let mip_fbo = gl.create_framebuffer()?;

            Ok(Player { mpv, render, shared, gl, tex, fbo, texture_id, size: [16, 16], want_size: [16, 16], ended: false, loaded: 0, ends: 0, ambient_tex, ambient_fbo, mip_fbo, ambient_id, want_ambient: false, ambient_at: Instant::now(), numbers: Default::default(), flags: Default::default() })
        }
    }

    /// Handle mpv's messages and draw a new video frame if there is one. Call once per frame.
    pub fn update(&mut self) {
        unsafe {
            loop {
                let e = &*mpv_wait_event(self.mpv, 0.0);
                match e.event_id {
                    0 => break,
                    EVENT_END_FILE => {
                        self.ended = true;
                        self.ends += 1;
                    }
                    EVENT_FILE_LOADED => {
                        self.ended = false;
                        self.loaded += 1;
                    }
                    EVENT_PROPERTY_CHANGE if !e.data.is_null() => {
                        let p = &*(e.data as *const EventProperty);
                        let name = std::ffi::CStr::from_ptr(p.name).to_str().unwrap_or("");
                        if let Some(&n) = WATCHED_NUMBERS.iter().find(|&&n| n == name) {
                            if p.format == FORMAT_DOUBLE && !p.data.is_null() {
                                self.numbers.insert(n, *(p.data as *const f64));
                            } else {
                                self.numbers.remove(n);
                            }
                        } else if let Some(&n) = WATCHED_FLAGS.iter().find(|&&n| n == name) {
                            if p.format == FORMAT_FLAG && !p.data.is_null() {
                                self.flags.insert(n, *(p.data as *const c_int) != 0);
                            } else {
                                self.flags.remove(n);
                            }
                        }
                    }
                    _ => {}
                }
            }
            let [w, h] = [self.want_size[0].clamp(16, 7680), self.want_size[1].clamp(16, 4320)];
            let resized = [w, h] != self.size;
            if resized {
                self.gl.bind_texture(glow::TEXTURE_2D, Some(self.tex));
                self.gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, w, h, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(None));
                self.gl.bind_texture(glow::TEXTURE_2D, None);
                self.size = [w, h];
            }
            let new_frame = self.shared.dirty.swap(false, Ordering::AcqRel) && mpv_render_context_update(self.render) & UPDATE_FRAME != 0;
            if new_frame || resized {
                let mut fbo = GlFbo { fbo: self.fbo.0.get() as c_int, w, h, internal_format: 0 };
                let mut flip: c_int = 0;
                let mut block: c_int = 0; // never make the window wait for the video
                let mut params = [
                    RenderParam { kind: PARAM_OPENGL_FBO, data: &mut fbo as *mut _ as *mut c_void },
                    RenderParam { kind: PARAM_FLIP_Y, data: &mut flip as *mut _ as *mut c_void },
                    RenderParam { kind: PARAM_BLOCK_FOR_TARGET_TIME, data: &mut block as *mut _ as *mut c_void },
                    RenderParam { kind: PARAM_INVALID, data: std::ptr::null_mut() },
                ];
                // Leave mpv a clean slate: the window's own drawing can leave settings behind that
                // some graphics chips (the Meta Quest's) apply to the video too.
                {
                    let gl = &self.gl;
                    gl.disable(glow::SCISSOR_TEST);
                    gl.disable(glow::BLEND);
                    gl.disable(glow::CULL_FACE);
                    gl.disable(glow::DEPTH_TEST);
                    gl.disable(glow::STENCIL_TEST);
                    gl.color_mask(true, true, true, true);
                    gl.use_program(None);
                    gl.bind_vertex_array(None);
                    gl.bind_buffer(glow::ARRAY_BUFFER, None);
                    gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, None);
                    gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, None);
                    gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
                    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
                    gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, 0);
                    gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
                    for unit in 0..8 {
                        gl.active_texture(glow::TEXTURE0 + unit);
                        gl.bind_sampler(unit, None);
                        gl.bind_texture(glow::TEXTURE_2D, None);
                    }
                    gl.active_texture(glow::TEXTURE0);
                }
                mpv_render_context_render(self.render, params.as_mut_ptr());
                self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            }
            // Ambient copy: at most ~8 times a second, only while it's shown.
            // The graphics card shrinks the picture it already has (mipmaps), instead of mpv drawing it twice.
            if self.want_ambient && self.ambient_at.elapsed() > Duration::from_millis(120) && (new_frame || self.ambient_at.elapsed() > Duration::from_secs(1)) {
                self.ambient_at = Instant::now();
                let gl = &self.gl;
                gl.bind_texture(glow::TEXTURE_2D, Some(self.tex));
                gl.generate_mipmap(glow::TEXTURE_2D);
                gl.bind_texture(glow::TEXTURE_2D, None);
                // The smallest level that's still at least 32 wide.
                let mut level = 0;
                while (w >> (level + 1)) >= 32 && (h >> (level + 1)) >= 18 {
                    level += 1;
                }
                let (lw, lh) = ((w >> level).max(1), (h >> level).max(1));
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.mip_fbo));
                gl.framebuffer_texture_2d(glow::READ_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(self.tex), level);
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.ambient_fbo));
                gl.blit_framebuffer(0, 0, lw, lh, 0, 0, 32, 18, glow::COLOR_BUFFER_BIT, glow::LINEAR);
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, None);
            }
            self.want_ambient = false;
        }
    }

    pub fn remote(&self) -> Remote {
        Remote(self.mpv)
    }

    pub fn command(&self, args: &[&str]) {
        let _ = self.try_command(args);
    }

    /// Run an mpv command; Err has mpv's reason if it failed.
    pub fn try_command(&self, args: &[&str]) -> Result<(), String> {
        let owned: Vec<CString> = args.iter().map(|a| cstr(a)).collect();
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        let r = unsafe { mpv_command(self.mpv, ptrs.as_mut_ptr()) };
        if r < 0 {
            return Err(unsafe { std::ffi::CStr::from_ptr(mpv_error_string(r)) }.to_string_lossy().into_owned());
        }
        Ok(())
    }

    pub fn set(&self, name: &str, value: &str) {
        unsafe {
            mpv_set_property_string(self.mpv, cstr(name).as_ptr(), cstr(value).as_ptr());
        }
    }

    pub fn get_f64(&self, name: &str) -> Option<f64> {
        if WATCHED_NUMBERS.contains(&name) {
            return self.numbers.get(name).copied();
        }
        let mut v: f64 = 0.0;
        let ok = unsafe { mpv_get_property(self.mpv, cstr(name).as_ptr(), FORMAT_DOUBLE, &mut v as *mut f64 as *mut c_void) };
        (ok >= 0).then_some(v)
    }

    pub fn get_flag(&self, name: &str) -> Option<bool> {
        if WATCHED_FLAGS.contains(&name) {
            return self.flags.get(name).copied();
        }
        let mut v: c_int = 0;
        let ok = unsafe { mpv_get_property(self.mpv, cstr(name).as_ptr(), FORMAT_FLAG, &mut v as *mut c_int as *mut c_void) };
        (ok >= 0).then_some(v != 0)
    }

    /// Free everything. Must run while the window's OpenGL context is active (see `on_exit`).
    pub fn destroy(self) {
        unsafe {
            mpv_render_context_free(self.render);
            mpv_terminate_destroy(self.mpv);
            self.gl.delete_framebuffer(self.fbo);
            self.gl.delete_texture(self.tex);
            self.gl.delete_framebuffer(self.ambient_fbo);
            self.gl.delete_framebuffer(self.mip_fbo);
            self.gl.delete_texture(self.ambient_tex);
        }
        drop(self.shared);
    }
}
