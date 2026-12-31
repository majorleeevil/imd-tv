//! mpv, drawn under a Slint window. mpv fills whatever it draws into, so it draws into a texture of the video's size, which is then
//! copied to its place in the window before Slint draws on top, or given to Slint as a picture to draw where it likes. All of this runs on the screen thread.
use crate::{Player, layout::Rect};
use glow::HasContext;
use libmpv2::render::{OpenGLInitParams, RenderContext, RenderParam, RenderParamApiType, mpv_render_update};
use slint::{ComponentHandle, GraphicsAPI, RenderingState};
use std::{cell::{Cell, RefCell}, ffi::{CStr, CString, c_void}, sync::{Arc, atomic::{AtomicBool, Ordering}}};

struct Surface {
    gl: glow::Context,
    mpv: RenderContext<'static>,
    fbo: glow::Framebuffer,
    texture: glow::Texture,
    size: (i32, i32),
    /// Slint has the texture, at this size.
    given: Option<(i32, i32)>,
    /// mpv has a picture that isn't in the texture yet.
    fresh: bool,
    player: Player,
}

/// The main player, and four side by side.
pub const PLACES: usize = 5;

thread_local! {
    static SURFACES: RefCell<[Option<Surface>; PLACES]> = const { RefCell::new([const { None }; PLACES]) };
    /// Pictures shown, and drawing that mpv or OpenGL said went wrong.
    static COUNTS: Cell<(u64, u32)> = const { Cell::new((0, 0)) };
    /// Whose pixels were asked for with `look`, and those.
    static LOOK: RefCell<(usize, Option<Vec<u8>>)> = const { RefCell::new((0, None)) };
}

/// (pictures shown, drawing errors), for tests.
pub fn counts() -> (u64, u32) { COUNTS.get() }
/// Asks for the video's pixels at the next drawing; `looked` gives them. For tests.
pub fn look(place: usize) { LOOK.set((place, Some(Vec::new()))); }
pub fn looked() -> Vec<u8> { LOOK.take().1.unwrap_or_default() }
fn failed(what: std::fmt::Arguments) { log::warn!("{what}"); let (n, e) = COUNTS.get(); COUNTS.set((n, e + 1)); }

/// Slint's loader, only used while the render context is being made.
struct Loader(*const dyn Fn(&CStr) -> *const c_void);

fn load(loader: &Loader, name: &str) -> *mut c_void {
    let Ok(name) = CString::new(name) else { return std::ptr::null_mut() };
    // SAFETY: the pointer is to Slint's loader, alive for the call that makes the context.
    unsafe { (*loader.0)(&name) as *mut c_void }
}

/// VA-API on Linux needs the window system's connection.
#[cfg(target_os = "linux")]
fn display_param(window: &slint::Window) -> Option<RenderParam<Loader>> {
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    let handle = window.window_handle();
    match handle.display_handle().ok()?.as_raw() {
        RawDisplayHandle::Wayland(d) => Some(RenderParam::WaylandDisplay(d.display.as_ptr())),
        RawDisplayHandle::Xlib(d) => Some(RenderParam::X11Display(d.display?.as_ptr())),
        _ => None,
    }
}
#[cfg(not(target_os = "linux"))]
fn display_param(_: &slint::Window) -> Option<RenderParam<Loader>> { None }

impl Surface {
    fn new<C: ComponentHandle + 'static>(component: &C, at: usize, player: &Player, get_proc_address: &dyn Fn(&CStr) -> *const c_void) -> Result<Surface, String> {
        let loader = unsafe { std::mem::transmute::<*const dyn Fn(&CStr) -> *const c_void, *const (dyn Fn(&CStr) -> *const c_void + 'static)>(get_proc_address) };
        let mut params = vec![
            RenderParam::ApiType(RenderParamApiType::OpenGl),
            RenderParam::InitParams(OpenGLInitParams { get_proc_address: load, ctx: Loader(loader) }),
        ];
        params.extend(display_param(component.window()));
        let mut mpv = player.mpv.create_render_context(params).map_err(|e| format!("mpv can't draw here: {e}"))?;

        // mpv calls this from its own threads and must not be called back from it.
        let weak = component.as_weak();
        let waiting = Arc::new(AtomicBool::new(false));
        mpv.set_update_callback(move || {
            if waiting.swap(true, Ordering::AcqRel) {
                return;
            }
            let (weak, done) = (weak.clone(), waiting.clone());
            let asked = slint::invoke_from_event_loop(move || {
                done.store(false, Ordering::Release);
                let new = SURFACES.with_borrow_mut(|s| s[at].as_mut().is_some_and(|s| { let new = s.mpv.update().unwrap_or(0) & mpv_render_update::Frame != 0; s.fresh |= new; new }));
                if new && let Some(c) = weak.upgrade() { c.window().request_redraw(); }
            });
            if asked.is_err() {
                waiting.store(false, Ordering::Release);
            }
        });

        unsafe {
            let gl = glow::Context::from_loader_function_cstr(|name| get_proc_address(name));
            let fbo = gl.create_framebuffer()?;
            let texture = gl.create_texture()?;
            Ok(Surface { gl, mpv, fbo, texture, size: (0, 0), given: None, fresh: false, player: player.clone() })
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

    /// `inset`: only into the texture; the window's own pixels stay black.
    fn draw(&mut self, at: usize, rect: Rect, inset: bool) {
        let new_picture = std::mem::take(&mut self.fresh);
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
            if new_picture { let (n, e) = COUNTS.get(); COUNTS.set((n + 1, e)); }
            let resized = self.size != (rect.w, rect.h);
            if resized {
                self.resize((rect.w, rect.h));
            }
            if (resized || new_picture)
                && let Err(e) = self.mpv.render::<Loader>(self.fbo.0.get() as i32, rect.w, rect.h, true)
            {
                failed(format_args!("mpv draw: {e}"));
            }
            let gl = &self.gl;
            gl.disable(glow::SCISSOR_TEST);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, target);
            if at == 0 {
                gl.clear_color(0.0, 0.0, 0.0, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
            }
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.fbo));
            if !inset { gl.blit_framebuffer(0, 0, rect.w, rect.h, rect.x, rect.y, rect.x + rect.w, rect.y + rect.h, glow::COLOR_BUFFER_BIT, glow::NEAREST); }
            LOOK.with_borrow_mut(|(whose, line)| {
                if *whose == at && let Some(line) = line.as_mut().filter(|l| l.is_empty()) {
                    line.resize((rect.w * rect.h) as usize * 4, 0);
                    gl.bind_framebuffer(glow::READ_FRAMEBUFFER, if inset { Some(self.fbo) } else { target });
                    gl.read_pixels(if inset { 0 } else { rect.x }, if inset { 0 } else { rect.y }, rect.w, rect.h, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(line)));
                }
            });
            let error = gl.get_error();
            if error != glow::NO_ERROR {
                failed(format_args!("OpenGL error {error:#x}"));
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
    /// The texture as a picture, when Slint hasn't got this one yet.
    fn picture(&mut self) -> Option<slint::Image> {
        if self.given.replace(self.size) == Some(self.size) { return None; }
        // SAFETY: the texture lives as long as the window's OpenGL context, and is only drawn into before Slint draws.
        Some(unsafe { slint::BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(self.texture.0, (self.size.0 as u32, self.size.1 as u32).into()) }.origin(slint::BorrowedOpenGLTextureOrigin::BottomLeft).build())
    }
}

/// Draws the players under `component` from now on: `players` gives those there are (0 the main one), `place` where each goes; none = there is no video
/// to see now. With `true` it isn't drawn there, but given to `picture`, for the window to show. A stream asked for
/// before the window has drawn waits for it. Problems found once drawing starts go to `on_error`.
pub fn attach<C: ComponentHandle + 'static>(component: &C, players: impl Fn(usize) -> Option<Player> + 'static, place: impl Fn(&C, usize) -> Option<(Rect, bool)> + 'static, picture: impl Fn(&C, usize, slint::Image) + 'static, mut on_error: impl FnMut(String) + 'static) -> Result<(), String> {
    let weak = component.as_weak();
    let mut broken = false;
    component.window().set_rendering_notifier(move |state, api| {
        // The window can already be gone by now, and mpv has to let go while OpenGL is still there.
        if let RenderingState::RenderingTeardown = state {
            for mut s in SURFACES.take().into_iter().flatten() {
                s.player.surface(false);
                // libmpv2 frees the callback before it stops mpv calling it; this one has nothing to free.
                s.mpv.set_update_callback(|| {});
                // SAFETY: Slint has its OpenGL context current here.
                unsafe { s.gl.delete_framebuffer(s.fbo); s.gl.delete_texture(s.texture); }
            }
            return;
        }
        let Some(c) = weak.upgrade() else { return };
        match state {
            RenderingState::BeforeRendering => for at in 0..PLACES {
                // Not before the first stream: the graphics driver's decoder support takes about 100 MB.
                if !broken && SURFACES.with_borrow(|s| s[at].is_none()) && let Some(player) = players(at) {
                    let again = weak.clone();
                    let _ = player.redraw.set(Box::new(move || { let _ = again.upgrade_in_event_loop(|c| c.window().request_redraw()); }));
                    if player.wants_surface() {
                        let made = match api { GraphicsAPI::NativeOpenGL { get_proc_address } => Surface::new(&c, at, &player, get_proc_address), _ => Err("the window isn't drawn with OpenGL".into()) };
                        match made { Ok(s) => { SURFACES.with_borrow_mut(|l| l[at] = Some(s)); player.surface(true); } Err(e) => { broken = true; return on_error(e); } }
                    }
                }
                SURFACES.with_borrow_mut(|s| { if let (Some(s), Some((rect, inset))) = (s[at].as_mut(), place(&c, at)) { s.draw(at, rect, inset); if inset && let Some(p) = s.picture() { picture(&c, at, p); } } });
            },
            RenderingState::AfterRendering => SURFACES.with_borrow(|s| for s in s.iter().flatten() { s.mpv.report_swap(); }),
            _ => {}
        }
    }).map_err(|e| e.to_string())
}
