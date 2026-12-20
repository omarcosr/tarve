//! `TarveGL` surfaces (Linux, Vulkan renderer): each frame is drawn at the surface's size into a
//! texture of this library and blitted into the surface's framebuffer under Tarve's GL context of
//! the capture thread (`tarve_surface_gl_begin`/`_end`), which hands it to the UI on the GPU.

use crate::convert::{Image, Order, Placement, Scaler, Target};
use crate::present::{Presenter, Status};
use crate::runtime::Gl as Entry;
use crate::session::TargetSpec;
use std::ffi::{CStr, c_void};
use std::thread::ThreadId;

const TEXTURE_2D: u32 = 0x0DE1;
const RGBA: u32 = 0x1908;
const RGBA8: u32 = 0x8058;
const UNSIGNED_BYTE: u32 = 0x1401;
const TEXTURE_MIN_FILTER: u32 = 0x2801;
const TEXTURE_MAG_FILTER: u32 = 0x2800;
const NEAREST: i32 = 0x2600;
const READ_FRAMEBUFFER: u32 = 0x8CA8;
const DRAW_FRAMEBUFFER: u32 = 0x8CA9;
const COLOR_ATTACHMENT0: u32 = 0x8CE0;
const COLOR_BUFFER_BIT: u32 = 0x4000;
const UNPACK_ALIGNMENT: u32 = 0x0CF5;

struct Functions {
    gen_textures: unsafe extern "C" fn(i32, *mut u32),
    delete_textures: unsafe extern "C" fn(i32, *const u32),
    bind_texture: unsafe extern "C" fn(u32, u32),
    tex_parameteri: unsafe extern "C" fn(u32, u32, i32),
    tex_image_2d: unsafe extern "C" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void),
    tex_sub_image_2d: unsafe extern "C" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void),
    pixel_storei: unsafe extern "C" fn(u32, i32),
    gen_framebuffers: unsafe extern "C" fn(i32, *mut u32),
    delete_framebuffers: unsafe extern "C" fn(i32, *const u32),
    bind_framebuffer: unsafe extern "C" fn(u32, u32),
    framebuffer_texture_2d: unsafe extern "C" fn(u32, u32, u32, u32, i32),
    blit_framebuffer: unsafe extern "C" fn(i32, i32, i32, i32, i32, i32, i32, i32, u32, u32),
}

impl Functions {
    fn load(entry: &Entry) -> Result<Functions, String> {
        let get = |name: &CStr| -> Result<usize, String> {
            // SAFETY: eglGetProcAddress through Tarve's entry point, with Tarve's context current.
            let address = unsafe { (entry.get_proc_address)(std::ptr::null_mut(), name.as_ptr()) };
            if address.is_null() {
                Err(format!(
                    "no {} in Tarve's GL context",
                    name.to_string_lossy()
                ))
            } else {
                Ok(address as usize)
            }
        };
        macro_rules! load {
            ($name:literal) => {
                // SAFETY: each GL function has the signature the GL specification gives it.
                unsafe { crate::runtime::function(get($name)?) }
            };
        }
        Ok(Functions {
            gen_textures: load!(c"glGenTextures"),
            delete_textures: load!(c"glDeleteTextures"),
            bind_texture: load!(c"glBindTexture"),
            tex_parameteri: load!(c"glTexParameteri"),
            tex_image_2d: load!(c"glTexImage2D"),
            tex_sub_image_2d: load!(c"glTexSubImage2D"),
            pixel_storei: load!(c"glPixelStorei"),
            gen_framebuffers: load!(c"glGenFramebuffers"),
            delete_framebuffers: load!(c"glDeleteFramebuffers"),
            bind_framebuffer: load!(c"glBindFramebuffer"),
            framebuffer_texture_2d: load!(c"glFramebufferTexture2D"),
            blit_framebuffer: load!(c"glBlitFramebuffer"),
        })
    }
}

pub struct GlPresenter {
    handle: u64,
    entry: Entry,
    gl: Functions,
    texture: u32,
    framebuffer: u32,
    size: (u32, u32),
    pixels: Vec<u8>,
    scaler: Scaler,
    /// GL objects belong to the context of the thread that made them.
    thread: ThreadId,
}

impl GlPresenter {
    pub fn new(spec: &TargetSpec) -> Result<GlPresenter, String> {
        let entry = crate::runtime::get().gl.ok_or(
            "the Tarve runtime's tarve_surface_gl_* entry points were not found (camera_init)",
        )?;
        // SAFETY: Tarve's entry point; it makes this thread's context current.
        if unsafe { (entry.make_current)() } != 0 {
            return Err("tarve_surface_gl_make_current failed".into());
        }
        let gl = Functions::load(&entry)?;
        let (mut texture, mut framebuffer) = (0, 0);
        // SAFETY: GL calls with this thread's context current.
        unsafe {
            (gl.gen_textures)(1, &mut texture);
            (gl.gen_framebuffers)(1, &mut framebuffer);
        }
        Ok(GlPresenter {
            handle: spec.handle,
            entry,
            gl,
            texture,
            framebuffer,
            size: (0, 0),
            pixels: Vec::new(),
            scaler: Scaler::default(),
            thread: std::thread::current().id(),
        })
    }

    /// Sizes the texture (and its framebuffer) to the surface's framebuffer.
    ///
    /// # Safety
    /// This thread's context is current.
    unsafe fn fit(&mut self, width: u32, height: u32) {
        if self.size == (width, height) {
            return;
        }
        self.size = (width, height);
        self.pixels.resize(width as usize * height as usize * 4, 0);
        let gl = &self.gl;
        // SAFETY: the caller's promise.
        unsafe {
            (gl.bind_texture)(TEXTURE_2D, self.texture);
            (gl.tex_parameteri)(TEXTURE_2D, TEXTURE_MIN_FILTER, NEAREST);
            (gl.tex_parameteri)(TEXTURE_2D, TEXTURE_MAG_FILTER, NEAREST);
            (gl.tex_image_2d)(
                TEXTURE_2D,
                0,
                RGBA8 as i32,
                width as i32,
                height as i32,
                0,
                RGBA,
                UNSIGNED_BYTE,
                std::ptr::null(),
            );
            (gl.bind_framebuffer)(READ_FRAMEBUFFER, self.framebuffer);
            (gl.framebuffer_texture_2d)(
                READ_FRAMEBUFFER,
                COLOR_ATTACHMENT0,
                TEXTURE_2D,
                self.texture,
                0,
            );
        }
    }
}

impl Presenter for GlPresenter {
    fn present(&mut self, image: &Image<'_>, placement: Placement) -> Status {
        let (mut fbo, mut width, mut height) = (0, 0, 0);
        // SAFETY: Tarve's entry points with out pointers to locals; GL calls between begin and end
        // run with this thread's context current.
        unsafe {
            match (self.entry.begin)(self.handle, &mut fbo, &mut width, &mut height) {
                0 => {}
                -1 => return Status::Gone,
                // No image free yet: this frame is skipped, the next one tries again.
                -4 => return Status::Skipped,
                code => return Status::Failed(format!("tarve_surface_gl_begin returned {code}")),
            }
            if width == 0 || height == 0 {
                (self.entry.end)(self.handle);
                return Status::Skipped;
            }
            self.fit(width, height);
            let mut target = Target {
                data: &mut self.pixels,
                width,
                height,
                stride: width as usize * 4,
                order: Order::Rgba,
            };
            self.scaler.draw(image, placement, &mut target);
            let gl = &self.gl;
            (gl.bind_texture)(TEXTURE_2D, self.texture);
            (gl.pixel_storei)(UNPACK_ALIGNMENT, 4);
            (gl.tex_sub_image_2d)(
                TEXTURE_2D,
                0,
                0,
                0,
                width as i32,
                height as i32,
                RGBA,
                UNSIGNED_BYTE,
                self.pixels.as_ptr().cast(),
            );
            (gl.bind_framebuffer)(READ_FRAMEBUFFER, self.framebuffer);
            (gl.bind_framebuffer)(DRAW_FRAMEBUFFER, fbo);
            // Both first rows are the picture's top: a straight copy.
            (gl.blit_framebuffer)(
                0,
                0,
                width as i32,
                height as i32,
                0,
                0,
                width as i32,
                height as i32,
                COLOR_BUFFER_BIT,
                NEAREST as u32,
            );
            match (self.entry.end)(self.handle) {
                0 => Status::Shown,
                -1 => Status::Gone,
                // The surface changed size meanwhile: that picture is dropped.
                -4 => Status::Skipped,
                code => Status::Failed(format!("tarve_surface_gl_end returned {code}")),
            }
        }
    }

    fn resize(&mut self, _width: u32, _height: u32) {
        // Each frame takes the framebuffer's size from tarve_surface_gl_begin.
    }
}

impl Drop for GlPresenter {
    fn drop(&mut self) {
        // On another thread they are freed with the capture thread's context when it exits.
        if std::thread::current().id() != self.thread {
            return;
        }
        // SAFETY: this thread's objects, with its context made current.
        unsafe {
            if (self.entry.make_current)() == 0 {
                (self.gl.delete_framebuffers)(1, &self.framebuffer);
                (self.gl.delete_textures)(1, &self.texture);
            }
        }
    }
}
