//! mpv, drawn under the Slint window. mpv fills whatever it draws into, so it draws into a texture of the video's size, which is then
//! copied to its place in the window before Slint draws on top.

use std::cell::{Cell, RefCell};
use std::ffi::{CStr, CString, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use glow::HasContext;
use libmpv2::Mpv;
use libmpv2::render::{OpenGLInitParams, RenderContext, RenderParam, RenderParamApiType, mpv_render_update};
use slint::{ComponentHandle, GraphicsAPI, RenderingState};

use crate::layout::{Rect, video_rect};
use crate::{MainWindow, Mode};

#[derive(Clone)]
pub struct Player {
    mpv: &'static Mpv,
}

impl Player {
    pub fn new() -> Result<Player, String> {
        let mpv = Mpv::with_initializer(|o| {
            o.set_option("config", "no")?;
            if let Some(file) = crate::arg("--mpv-log") {
                o.set_option("log-file", file.as_str())?;
            }
            o.set_option("vo", "libmpv")?;
            o.set_option("hwdec", "auto-safe")?;
            o.set_option("idle", "yes")?;
            // Otherwise drawing waits for each picture's moment, and the window with it.
            o.set_option("video-timing-offset", "0")?;
            o.set_option("network-timeout", "15")?;
            o.set_option("demuxer-max-bytes", "32MiB")?;
            o.set_option("demuxer-max-back-bytes", "0")
        })
        .map_err(|e| format!("mpv didn't start: {e}"))?;
        // One for the whole run: the render context below borrows it for as long as Slint keeps the callback.
        Ok(Player { mpv: Box::leak(Box::new(mpv)) })
    }

    /// The first one waits for the window to draw, which sets up `Surface`: mpv drops the video of anything it opens without somewhere to
    /// draw. The caller asks for that drawing.
    pub fn play(&self, url: &str) {
        if SURFACE.with_borrow(Option::is_none) {
            WAITING.set(Some(url.into()));
            return;
        }
        if let Err(e) = self.mpv.command("loadfile", &[url, "replace"]) {
            eprintln!("loadfile: {e}");
        }
    }

    pub fn stop(&self) {
        WAITING.set(None);
        let _ = self.mpv.command("stop", &[]);
    }

    pub fn text(&self, property: &str) -> Option<String> {
        self.mpv.get_property::<String>(property).ok()
    }

    pub fn number(&self, property: &str) -> Option<i64> {
        self.mpv.get_property::<i64>(property).ok()
    }
}

pub enum FrameKind {
    /// Slint drew the window.
    Drawn,
    /// The same, with a new picture from mpv in it.
    Video,
}

struct Surface {
    gl: glow::Context,
    mpv: RenderContext<'static>,
    fbo: glow::Framebuffer,
    texture: glow::Texture,
    size: (i32, i32),
}

thread_local! {
    static SURFACE: RefCell<Option<Surface>> = const { RefCell::new(None) };
    /// The address to play once there is a surface.
    static WAITING: RefCell<Option<String>> = const { RefCell::new(None) };
    /// mpv has a picture that isn't in the texture yet.
    static NEW_PICTURE: Cell<bool> = const { Cell::new(false) };
    /// Drawing that mpv or OpenGL said went wrong.
    static ERRORS: Cell<u32> = const { Cell::new(0) };
    /// The video's pixels, as last asked for with `look`.
    static LOOK: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

pub fn errors() -> u32 {
    ERRORS.get()
}

/// Asks for the pixels in the window at the next drawing; `looked` gives them.
pub fn look() {
    LOOK.set(Some(Vec::new()));
}

pub fn looked() -> Vec<u8> {
    LOOK.take().unwrap_or_default()
}

/// Slint's loader, only used while the render context is being made.
struct Loader(*const dyn Fn(&CStr) -> *const c_void);

fn load(loader: &Loader, name: &str) -> *mut c_void {
    let Ok(name) = CString::new(name) else { return std::ptr::null_mut() };
    unsafe { (*loader.0)(&name) as *mut c_void }
}

/// VA-API on Linux needs the window system's connection.
#[cfg(target_os = "linux")]
fn display_param(window: &MainWindow) -> Option<RenderParam<Loader>> {
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    let handle = window.window().window_handle();
    match handle.display_handle().ok()?.as_raw() {
        RawDisplayHandle::Wayland(d) => Some(RenderParam::WaylandDisplay(d.display.as_ptr())),
        RawDisplayHandle::Xlib(d) => Some(RenderParam::X11Display(d.display?.as_ptr())),
        _ => None,
    }
}

#[cfg(not(target_os = "linux"))]
fn display_param(_: &MainWindow) -> Option<RenderParam<Loader>> {
    None
}

impl Surface {
    fn new(window: &MainWindow, player: &Player, get_proc_address: &dyn Fn(&CStr) -> *const c_void) -> Result<Surface, String> {
        let loader = unsafe { std::mem::transmute::<*const dyn Fn(&CStr) -> *const c_void, *const (dyn Fn(&CStr) -> *const c_void + 'static)>(get_proc_address) };
        let mut params = vec![
            RenderParam::ApiType(RenderParamApiType::OpenGl),
            RenderParam::InitParams(OpenGLInitParams { get_proc_address: load, ctx: Loader(loader) }),
        ];
        params.extend(display_param(window));
        let mut mpv = player.mpv.create_render_context(params).map_err(|e| format!("mpv can't draw here: {e}"))?;

        // mpv calls this from its own threads and must not be called back from it.
        let weak = window.as_weak();
        let waiting = Arc::new(AtomicBool::new(false));
        mpv.set_update_callback(move || {
            if waiting.swap(true, Ordering::AcqRel) {
                return;
            }
            let (weak, done) = (weak.clone(), waiting.clone());
            let asked = slint::invoke_from_event_loop(move || {
                done.store(false, Ordering::Release);
                let flags = SURFACE.with_borrow(|s| s.as_ref().and_then(|s| s.mpv.update().ok()).unwrap_or(0));
                if flags & mpv_render_update::Frame != 0
                    && let Some(window) = weak.upgrade()
                {
                    NEW_PICTURE.set(true);
                    window.window().request_redraw();
                }
            });
            if asked.is_err() {
                waiting.store(false, Ordering::Release);
            }
        });

        unsafe {
            let gl = glow::Context::from_loader_function_cstr(|name| get_proc_address(name));
            let fbo = gl.create_framebuffer()?;
            let texture = gl.create_texture()?;
            Ok(Surface { gl, mpv, fbo, texture, size: (0, 0) })
        }
    }

    fn resize(&mut self, size: (i32, i32)) {
        let gl = &self.gl;
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
            // No alpha: a see-through pixel would show the desktop behind the window.
            gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGB8 as i32, size.0, size.1, 0, glow::RGB, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(None));
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(self.texture), 0);
        }
        self.size = size;
    }

    fn draw(&mut self, rect: Rect, new_picture: bool) {
        let gl = &self.gl;
        unsafe {
            let target = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let read = gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING);
            let program = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            let vertices = gl.get_parameter_vertex_array(glow::VERTEX_ARRAY_BINDING);
            let unit = gl.get_parameter_i32(glow::ACTIVE_TEXTURE) as u32;
            let texture = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
            let (blend, scissor) = (gl.is_enabled(glow::BLEND), gl.is_enabled(glow::SCISSOR_TEST));
            let mut view = [0; 4];
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut view);

            // mpv expects OpenGL as it starts out; Slint leaves blending on.
            gl.disable(glow::BLEND);
            gl.disable(glow::SCISSOR_TEST);
            let resized = self.size != (rect.w, rect.h);
            if resized {
                self.resize((rect.w, rect.h));
            }
            if (resized || new_picture)
                && let Err(e) = self.mpv.render::<Loader>(self.fbo.0.get() as i32, rect.w, rect.h, true)
            {
                eprintln!("mpv draw: {e}");
                ERRORS.set(ERRORS.get() + 1);
            }
            let gl = &self.gl;
            gl.disable(glow::SCISSOR_TEST);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, target);
            gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.fbo));
            gl.blit_framebuffer(0, 0, rect.w, rect.h, rect.x, rect.y, rect.x + rect.w, rect.y + rect.h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
            LOOK.with_borrow_mut(|line| {
                if let Some(line) = line.as_mut().filter(|l| l.is_empty()) {
                    line.resize((rect.w * rect.h) as usize * 4, 0);
                    gl.bind_framebuffer(glow::READ_FRAMEBUFFER, target);
                    gl.read_pixels(rect.x, rect.y, rect.w, rect.h, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(line)));
                }
            });
            let error = gl.get_error();
            if error != glow::NO_ERROR {
                eprintln!("OpenGL error {error:#x}");
                ERRORS.set(ERRORS.get() + 1);
            }

            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, read);
            gl.use_program(program);
            gl.bind_vertex_array(vertices);
            gl.active_texture(unit);
            gl.bind_texture(glow::TEXTURE_2D, texture);
            gl.viewport(view[0], view[1], view[2], view[3]);
            for (what, on) in [(glow::BLEND, blend), (glow::SCISSOR_TEST, scissor)] {
                if on { gl.enable(what) } else { gl.disable(what) }
            }
        }
    }
}

fn place(window: &MainWindow) -> Option<Rect> {
    let size = window.window().size();
    let hole = (window.get_mode() == Mode::Preview)
        .then(|| (window.get_preview_x(), window.get_preview_y(), window.get_preview_w(), window.get_preview_h()));
    video_rect((size.width, size.height), hole, window.window().scale_factor())
}

/// Draws `player` under `window` from now on. Problems found once drawing starts go to `on_error`.
pub fn attach(window: &MainWindow, player: &Player, mut on_frame: impl FnMut(FrameKind) + 'static, mut on_error: impl FnMut(String) + 'static) -> Result<(), String> {
    let (weak, player) = (window.as_weak(), player.clone());
    let mut had_picture = false;
    window
        .window()
        .set_rendering_notifier(move |state, api| {
            // The window can already be gone by now, and mpv has to let go while OpenGL is still there.
            if let RenderingState::RenderingTeardown = state {
                if let Some(mut s) = SURFACE.take() {
                    // libmpv2 frees the callback before it stops mpv calling it; this one has nothing to free.
                    s.mpv.set_update_callback(|| {});
                    unsafe {
                        s.gl.delete_framebuffer(s.fbo);
                        s.gl.delete_texture(s.texture);
                    }
                }
                return;
            }
            let Some(window) = weak.upgrade() else { return };
            match state {
                RenderingState::BeforeRendering => {
                    // Not before the first channel: the graphics driver's decoder support takes about 100 MB.
                    if let Some(url) = WAITING.take() {
                        let GraphicsAPI::NativeOpenGL { get_proc_address } = api else { return on_error("not OpenGL".into()) };
                        match Surface::new(&window, &player, get_proc_address) {
                            Ok(s) => SURFACE.set(Some(s)),
                            Err(e) => return on_error(e),
                        }
                        player.play(&url);
                    }
                    SURFACE.with_borrow_mut(|s| {
                        let (Some(s), Some(rect)) = (s.as_mut(), place(&window)) else { return };
                        had_picture = NEW_PICTURE.take();
                        s.draw(rect, had_picture);
                    });
                }
                RenderingState::AfterRendering => {
                    SURFACE.with_borrow(|s| {
                        if let Some(s) = s {
                            s.mpv.report_swap();
                        }
                    });
                    on_frame(if std::mem::take(&mut had_picture) { FrameKind::Video } else { FrameKind::Drawn });
                }
                _ => {}
            }
        })
        .map_err(|e| e.to_string())
}
