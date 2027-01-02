//! Minimal runtime-loaded EGL + GLES2 layer via `libloading` for DMA-BUF FBO rendering.

#![allow(unsafe_code)]

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::{c_char, c_int, c_uint, c_void, CStr, CString},
    os::fd::AsRawFd,
    ptr,
    rc::Rc,
};

use libloading::Library;
use tapdraw::tiny_skia::{BlendMode, Pixmap};

use super::{
    atlas::{AtlasSlot, TexLoc, TextureIndex, ATLAS_SIZE, MAX_ATLAS_SPRITE},
    commands::{
        path_fingerprint, picture_crop, rasterize_step, step_to_rounded, GpuBlend, RoundedQuad,
        Scissor,
    },
    dmabuf::ARGB8888_FOURCC,
    shaders::{
        push_rounded_quad, push_texture_quad, ROUNDED_FLOATS, ROUNDED_FRAG, ROUNDED_VERT,
        TEX_FLOATS, TEX_FRAG, TEX_VERT,
    },
    RedrawPlan,
};
use crate::draw::{DrawStep, DrawWhat};

type EglDisplay = *mut c_void;
type EglContext = *mut c_void;
type EglSurface = *mut c_void;
type EglConfig = *mut c_void;
type EglImage = *mut c_void;

type GLenum = c_uint;
type GLint = c_int;
type GLuint = c_uint;
type GLsizei = c_int;
type GLsizeiptr = isize;
type GLbitfield = c_uint;
type GLboolean = u8;
type GLfloat = f32;

const EGL_NO_DISPLAY: EglDisplay = ptr::null_mut();
const EGL_NO_CONTEXT: EglContext = ptr::null_mut();
const EGL_NO_SURFACE: EglSurface = ptr::null_mut();
const EGL_NO_IMAGE_KHR: EglImage = ptr::null_mut();
const EGL_NO_CONFIG_KHR: EglConfig = ptr::null_mut();

const EGL_TRUE: c_uint = 1;
const EGL_NONE: c_int = 0x3038;
const EGL_RED_SIZE: c_int = 0x3024;
const EGL_GREEN_SIZE: c_int = 0x3023;
const EGL_BLUE_SIZE: c_int = 0x3022;
const EGL_ALPHA_SIZE: c_int = 0x3021;
const EGL_SURFACE_TYPE: c_int = 0x3033;
const EGL_RENDERABLE_TYPE: c_int = 0x3040;
const EGL_OPENGL_ES2_BIT: c_int = 0x0004;
const EGL_OPENGL_ES_API: c_uint = 0x30A0;
const EGL_CONTEXT_CLIENT_VERSION: c_int = 0x3098;
const EGL_EXTENSIONS: c_int = 0x3055;
const EGL_PLATFORM_GBM_KHR: c_uint = 0x31D7;

const EGL_LINUX_DMA_BUF_EXT: c_uint = 0x3270;
const EGL_WIDTH: c_int = 0x3057;
const EGL_HEIGHT: c_int = 0x3056;
const EGL_LINUX_DRM_FOURCC_EXT: c_int = 0x3271;

const PLANE_ATTRS: [(c_int, c_int, c_int, c_int, c_int); 4] = [
    (0x3272, 0x3273, 0x3274, 0x3443, 0x3444),
    (0x3275, 0x3276, 0x3277, 0x3445, 0x3446),
    (0x3278, 0x3279, 0x327A, 0x3447, 0x3448),
    (0x3440, 0x3441, 0x3442, 0x3449, 0x344A),
];

const DRM_FORMAT_MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

const GL_FALSE: GLboolean = 0;
const GL_COLOR_BUFFER_BIT: GLbitfield = 0x4000;
const GL_BLEND: GLenum = 0x0BE2;
const GL_SCISSOR_TEST: GLenum = 0x0C11;
const GL_ZERO: GLenum = 0;
const GL_ONE: GLenum = 1;
const GL_ONE_MINUS_SRC_ALPHA: GLenum = 0x0303;
const GL_TEXTURE_2D: GLenum = 0x0DE1;
const GL_TEXTURE0: GLenum = 0x84C0;
const GL_TEXTURE_MAG_FILTER: GLenum = 0x2800;
const GL_TEXTURE_MIN_FILTER: GLenum = 0x2801;
const GL_TEXTURE_WRAP_S: GLenum = 0x2802;
const GL_TEXTURE_WRAP_T: GLenum = 0x2803;
const GL_NEAREST: GLint = 0x2600;
const GL_LINEAR: GLint = 0x2601;
const GL_CLAMP_TO_EDGE: GLint = 0x812F;
const GL_RGBA: GLenum = 0x1908;
const GL_UNSIGNED_BYTE: GLenum = 0x1401;
const GL_UNPACK_ALIGNMENT: GLenum = 0x0CF5;
const GL_ARRAY_BUFFER: GLenum = 0x8892;
const GL_STREAM_DRAW: GLenum = 0x88E0;
const GL_FRAMEBUFFER: GLenum = 0x8D40;
const GL_COLOR_ATTACHMENT0: GLenum = 0x8CE0;
const GL_FRAMEBUFFER_COMPLETE: GLenum = 0x8CD5;
const GL_VERTEX_SHADER: GLenum = 0x8B31;
const GL_FRAGMENT_SHADER: GLenum = 0x8B30;
const GL_COMPILE_STATUS: GLenum = 0x8B81;
const GL_LINK_STATUS: GLenum = 0x8B82;
const GL_FLOAT: GLenum = 0x1406;
const GL_TRIANGLES: GLenum = 0x0004;
const GL_EXTENSIONS: GLenum = 0x1F03;

/// One exported plane from a GBM buffer object ready for `EGL_LINUX_DMA_BUF_EXT` import.
pub struct DmaPlane<'a> {
    pub fd: &'a std::os::fd::OwnedFd,
    pub offset: u32,
    pub stride: u32,
    pub modifier: u64,
}

/// GPU target backing one swapchain buffer (`EGLImageKHR` + GL texture + FBO).
pub struct GpuTarget {
    image: EglImage,
    tex: GLuint,
    fbo: GLuint,
}

struct EglFns {
    _lib: Library,
    get_proc_address: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    get_display: unsafe extern "C" fn(*mut c_void) -> EglDisplay,
    initialize: unsafe extern "C" fn(EglDisplay, *mut c_int, *mut c_int) -> c_uint,
    terminate: unsafe extern "C" fn(EglDisplay) -> c_uint,
    query_string: unsafe extern "C" fn(EglDisplay, c_int) -> *const c_char,
    bind_api: unsafe extern "C" fn(c_uint) -> c_uint,
    choose_config:
        unsafe extern "C" fn(EglDisplay, *const c_int, *mut EglConfig, c_int, *mut c_int) -> c_uint,
    create_context:
        unsafe extern "C" fn(EglDisplay, EglConfig, EglContext, *const c_int) -> EglContext,
    destroy_context: unsafe extern "C" fn(EglDisplay, EglContext) -> c_uint,
    make_current: unsafe extern "C" fn(EglDisplay, EglSurface, EglSurface, EglContext) -> c_uint,
    get_platform_display_ext:
        Option<unsafe extern "C" fn(c_uint, *mut c_void, *const c_int) -> EglDisplay>,
    create_image_khr:
        unsafe extern "C" fn(EglDisplay, EglContext, c_uint, *mut c_void, *const c_int) -> EglImage,
    destroy_image_khr: unsafe extern "C" fn(EglDisplay, EglImage) -> c_uint,
}

struct GlFns {
    _lib: Library,
    get_string: unsafe extern "C" fn(GLenum) -> *const u8,
    viewport: unsafe extern "C" fn(GLint, GLint, GLsizei, GLsizei),
    scissor: unsafe extern "C" fn(GLint, GLint, GLsizei, GLsizei),
    enable: unsafe extern "C" fn(GLenum),
    disable: unsafe extern "C" fn(GLenum),
    blend_func: unsafe extern "C" fn(GLenum, GLenum),
    clear_color: unsafe extern "C" fn(GLfloat, GLfloat, GLfloat, GLfloat),
    clear: unsafe extern "C" fn(GLbitfield),
    flush: unsafe extern "C" fn(),
    pixel_storei: unsafe extern "C" fn(GLenum, GLint),
    gen_textures: unsafe extern "C" fn(GLsizei, *mut GLuint),
    delete_textures: unsafe extern "C" fn(GLsizei, *const GLuint),
    bind_texture: unsafe extern "C" fn(GLenum, GLuint),
    active_texture: unsafe extern "C" fn(GLenum),
    tex_parameteri: unsafe extern "C" fn(GLenum, GLenum, GLint),
    tex_image_2d: unsafe extern "C" fn(
        GLenum,
        GLint,
        GLint,
        GLsizei,
        GLsizei,
        GLint,
        GLenum,
        GLenum,
        *const c_void,
    ),
    tex_sub_image_2d: unsafe extern "C" fn(
        GLenum,
        GLint,
        GLint,
        GLint,
        GLsizei,
        GLsizei,
        GLenum,
        GLenum,
        *const c_void,
    ),
    gen_buffers: unsafe extern "C" fn(GLsizei, *mut GLuint),
    delete_buffers: unsafe extern "C" fn(GLsizei, *const GLuint),
    bind_buffer: unsafe extern "C" fn(GLenum, GLuint),
    buffer_data: unsafe extern "C" fn(GLenum, GLsizeiptr, *const c_void, GLenum),
    gen_framebuffers: unsafe extern "C" fn(GLsizei, *mut GLuint),
    delete_framebuffers: unsafe extern "C" fn(GLsizei, *const GLuint),
    bind_framebuffer: unsafe extern "C" fn(GLenum, GLuint),
    framebuffer_texture_2d: unsafe extern "C" fn(GLenum, GLenum, GLenum, GLuint, GLint),
    check_framebuffer_status: unsafe extern "C" fn(GLenum) -> GLenum,
    create_shader: unsafe extern "C" fn(GLenum) -> GLuint,
    shader_source: unsafe extern "C" fn(GLuint, GLsizei, *const *const c_char, *const GLint),
    compile_shader: unsafe extern "C" fn(GLuint),
    get_shaderiv: unsafe extern "C" fn(GLuint, GLenum, *mut GLint),
    delete_shader: unsafe extern "C" fn(GLuint),
    create_program: unsafe extern "C" fn() -> GLuint,
    attach_shader: unsafe extern "C" fn(GLuint, GLuint),
    bind_attrib_location: unsafe extern "C" fn(GLuint, GLuint, *const c_char),
    link_program: unsafe extern "C" fn(GLuint),
    get_programiv: unsafe extern "C" fn(GLuint, GLenum, *mut GLint),
    use_program: unsafe extern "C" fn(GLuint),
    delete_program: unsafe extern "C" fn(GLuint),
    get_uniform_location: unsafe extern "C" fn(GLuint, *const c_char) -> GLint,
    uniform1i: unsafe extern "C" fn(GLint, GLint),
    uniform2f: unsafe extern "C" fn(GLint, GLfloat, GLfloat),
    enable_vertex_attrib_array: unsafe extern "C" fn(GLuint),
    disable_vertex_attrib_array: unsafe extern "C" fn(GLuint),
    vertex_attrib_pointer:
        unsafe extern "C" fn(GLuint, GLint, GLenum, GLboolean, GLsizei, *const c_void),
    draw_arrays: unsafe extern "C" fn(GLenum, GLint, GLsizei),
    image_target_texture_2d_oes: unsafe extern "C" fn(GLenum, EglImage),
}

struct RoundedProgram {
    program: GLuint,
    u_viewport: GLint,
}

struct TexProgram {
    program: GLuint,
    u_viewport: GLint,
    u_tex: GLint,
}

#[derive(Default)]
struct GlState {
    bound_fbo: GLuint,
    viewport: Option<(u32, u32)>,
    program: GLuint,
    blend: Option<GpuBlend>,
    scissor_enabled: Option<bool>,
    scissor: Option<Scissor>,
    bound_tex: GLuint,
    active_unit_zero: bool,
    bound_vbo: GLuint,
    rounded_viewport: Option<(f32, f32)>,
    tex_viewport: Option<(f32, f32)>,
    tex_sampler_bound: bool,
    tex_filters: HashMap<GLuint, GLint>,
    enabled_attribs: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BatchKind {
    None,
    Rounded(GpuBlend),
    Texture {
        tex: GLuint,
        blend: GpuBlend,
        filter: GLint,
    },
}

#[derive(Clone, Copy)]
enum PreparedCmd {
    Rounded {
        scissor: Scissor,
        geom: RoundedQuad,
    },
    Texture {
        scissor: Scissor,
        quad: [f32; 4],
        uv: [f32; 4],
        tex: TexRef,
        alpha: f32,
        filter: GLint,
        blend: GpuBlend,
    },
}

#[derive(Clone, Copy)]
enum TexRef {
    Id(GLuint),
    Fallback(usize),
}

/// Active EGL/GLES2 context with batched shaders, dynamic VBO, and shelf-packed texture atlas.
pub struct EglRenderer {
    egl: EglFns,
    gl: GlFns,
    display: EglDisplay,
    context: EglContext,
    is_current: Cell<bool>,
    state: RefCell<GlState>,
    has_import_modifiers: bool,
    vbo: GLuint,
    rounded: RoundedProgram,
    textured: TexProgram,
    atlas_tex: GLuint,
    textures: TextureIndex,
    scratch_tex: GLuint,
    batch: BatchKind,
    rounded_verts: Vec<f32>,
    tex_verts: Vec<f32>,
    prepared_buf: Vec<PreparedCmd>,
}

fn load_lib(names: &[&str]) -> Result<Library, String> {
    let mut last = String::new();
    for name in names {
        // SAFETY: Loading standard system EGL/GLES2 shared libraries by soname.
        match unsafe { Library::new(name) } {
            Ok(lib) => return Ok(lib),
            Err(err) => last = format!("{name}: {err}"),
        }
    }
    Err(last)
}

fn load_sym<T: Copy>(lib: &Library, name: &[u8]) -> Result<T, String> {
    // SAFETY: Caller specifies the exact C ABI function pointer type for the named EGL/GL symbol.
    let sym = unsafe { lib.get::<T>(name) }
        .map_err(|err| format!("{}: {err}", String::from_utf8_lossy(name)))?;
    Ok(*sym)
}

fn egl_proc<T: Copy>(
    get_proc: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    name: &'static [u8],
) -> Option<T> {
    if std::mem::size_of::<T>() != std::mem::size_of::<*mut c_void>() {
        return None;
    }
    let cname = CStr::from_bytes_with_nul(name).ok()?;
    // SAFETY: `cname` is a valid NUL-terminated static byte literal.
    let ptr = unsafe { get_proc(cname.as_ptr()) };
    if ptr.is_null() {
        return None;
    }
    // SAFETY: `size_of::<T>() == size_of::<*mut c_void>()`, and `ptr` is a non-null EGL/GL entry
    // point whose signature matches `T`.
    Some(unsafe { std::mem::transmute_copy(&ptr) })
}

fn has_ext(exts: &str, wanted: &str) -> bool {
    exts.split_whitespace().any(|ext| ext == wanted)
}

fn egl_extensions(egl: &EglFns, display: EglDisplay) -> String {
    // SAFETY: `display` is either `EGL_NO_DISPLAY` (client extensions) or an initialized display.
    let ptr = unsafe { (egl.query_string)(display, EGL_EXTENSIONS) };
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: EGL returns a static NUL-terminated ASCII string when non-null.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

fn compile_shader(gl: &GlFns, kind: GLenum, src: &str) -> Result<GLuint, String> {
    let csrc = CString::new(src).map_err(|err| err.to_string())?;
    let ptr = csrc.as_ptr();
    // SAFETY: `csrc` outlives `shader_source`, and `gl` calls run on the current EGL context.
    unsafe {
        let shader = (gl.create_shader)(kind);
        if shader == 0 {
            return Err("glCreateShader returned 0".into());
        }
        (gl.shader_source)(shader, 1, &ptr, ptr::null());
        (gl.compile_shader)(shader);
        let mut ok: GLint = 0;
        (gl.get_shaderiv)(shader, GL_COMPILE_STATUS, &mut ok);
        if ok == 0 {
            (gl.delete_shader)(shader);
            return Err(format!("shader compile failed (kind {kind:#x})"));
        }
        Ok(shader)
    }
}

fn link_program(
    gl: &GlFns,
    vert_src: &str,
    frag_src: &str,
    attribs: &[(GLuint, &str)],
) -> Result<GLuint, String> {
    let vert = compile_shader(gl, GL_VERTEX_SHADER, vert_src)?;
    let frag = match compile_shader(gl, GL_FRAGMENT_SHADER, frag_src) {
        Ok(id) => id,
        Err(err) => {
            // SAFETY: Deleting valid shader handle on the current EGL context.
            unsafe { (gl.delete_shader)(vert) };
            return Err(err);
        }
    };
    let mut c_attribs = Vec::with_capacity(attribs.len());
    for &(loc, name) in attribs {
        match CString::new(name) {
            Ok(cname) => c_attribs.push((loc, cname)),
            Err(err) => {
                // SAFETY: Deleting valid shader handles on the current EGL context.
                unsafe {
                    (gl.delete_shader)(vert);
                    (gl.delete_shader)(frag);
                }
                return Err(err.to_string());
            }
        }
    }
    // SAFETY: Both shader handles are compiled and attached to a newly created program handle.
    unsafe {
        let program = (gl.create_program)();
        if program == 0 {
            (gl.delete_shader)(vert);
            (gl.delete_shader)(frag);
            return Err("glCreateProgram returned 0".into());
        }
        (gl.attach_shader)(program, vert);
        (gl.attach_shader)(program, frag);
        for (loc, cname) in &c_attribs {
            (gl.bind_attrib_location)(program, *loc, cname.as_ptr());
        }
        (gl.link_program)(program);
        (gl.delete_shader)(vert);
        (gl.delete_shader)(frag);
        let mut ok: GLint = 0;
        (gl.get_programiv)(program, GL_LINK_STATUS, &mut ok);
        if ok == 0 {
            (gl.delete_program)(program);
            return Err("program link failed".into());
        }
        Ok(program)
    }
}

fn uniform_loc(gl: &GlFns, program: GLuint, name: &str) -> Result<GLint, String> {
    let cname = CString::new(name).map_err(|err| err.to_string())?;
    // SAFETY: `program` is a linked program on the current EGL context and `cname` is NUL-terminated.
    Ok(unsafe { (gl.get_uniform_location)(program, cname.as_ptr()) })
}

impl EglRenderer {
    /// Initialize EGL + GLES2 on a raw `gbm_device` pointer.
    pub fn new(gbm_device_ptr: *mut c_void) -> Result<Self, String> {
        let egl_lib = load_lib(&["libEGL.so.1", "libEGL.so"])?;
        let get_proc_address = load_sym(&egl_lib, b"eglGetProcAddress\0")?;
        let create_image_khr = egl_proc(get_proc_address, b"eglCreateImageKHR\0")
            .ok_or("missing eglCreateImageKHR")?;
        let destroy_image_khr = egl_proc(get_proc_address, b"eglDestroyImageKHR\0")
            .ok_or("missing eglDestroyImageKHR")?;
        let get_platform_display_ext = egl_proc(get_proc_address, b"eglGetPlatformDisplayEXT\0");
        let egl = EglFns {
            get_proc_address,
            get_display: load_sym(&egl_lib, b"eglGetDisplay\0")?,
            initialize: load_sym(&egl_lib, b"eglInitialize\0")?,
            terminate: load_sym(&egl_lib, b"eglTerminate\0")?,
            query_string: load_sym(&egl_lib, b"eglQueryString\0")?,
            bind_api: load_sym(&egl_lib, b"eglBindAPI\0")?,
            choose_config: load_sym(&egl_lib, b"eglChooseConfig\0")?,
            create_context: load_sym(&egl_lib, b"eglCreateContext\0")?,
            destroy_context: load_sym(&egl_lib, b"eglDestroyContext\0")?,
            make_current: load_sym(&egl_lib, b"eglMakeCurrent\0")?,
            get_platform_display_ext,
            create_image_khr,
            destroy_image_khr,
            _lib: egl_lib,
        };

        let client_exts = egl_extensions(&egl, EGL_NO_DISPLAY);
        // SAFETY: `gbm_device_ptr` is a live `gbm_device` outliving `EglRenderer`.
        let display = match (
            has_ext(&client_exts, "EGL_KHR_platform_gbm")
                || has_ext(&client_exts, "EGL_MESA_platform_gbm"),
            egl.get_platform_display_ext,
        ) {
            (true, Some(get_plat)) => unsafe {
                get_plat(EGL_PLATFORM_GBM_KHR, gbm_device_ptr, ptr::null())
            },
            _ => unsafe { (egl.get_display)(gbm_device_ptr) },
        };
        if display == EGL_NO_DISPLAY {
            return Err("eglGetDisplay(GBM) failed".into());
        }

        let mut major = 0;
        let mut minor = 0;
        // SAFETY: `display` is valid and non-null.
        if unsafe { (egl.initialize)(display, &mut major, &mut minor) } != EGL_TRUE {
            return Err("eglInitialize failed".into());
        }

        let dpy_exts = egl_extensions(&egl, display);
        let init_err = |msg: &str| {
            // SAFETY: Terminating the initialized display before returning error.
            unsafe { (egl.terminate)(display) };
            Err(msg.to_string())
        };
        if !has_ext(&dpy_exts, "EGL_KHR_surfaceless_context") {
            return init_err("missing EGL_KHR_surfaceless_context");
        }
        if !has_ext(&dpy_exts, "EGL_EXT_image_dma_buf_import") {
            return init_err("missing EGL_EXT_image_dma_buf_import");
        }
        let has_import_modifiers = has_ext(&dpy_exts, "EGL_EXT_image_dma_buf_import_modifiers");

        // SAFETY: Valid initialized EGL display requesting OpenGL ES 2.0 context.
        if unsafe { (egl.bind_api)(EGL_OPENGL_ES_API) } != EGL_TRUE {
            return init_err("eglBindAPI(GLES) failed");
        }
        let config = if has_ext(&dpy_exts, "EGL_KHR_no_config_context") {
            EGL_NO_CONFIG_KHR
        } else {
            let mut chosen: EglConfig = ptr::null_mut();
            let mut count: c_int = 0;
            let attrs = [
                EGL_SURFACE_TYPE,
                0,
                EGL_RENDERABLE_TYPE,
                EGL_OPENGL_ES2_BIT,
                EGL_RED_SIZE,
                8,
                EGL_GREEN_SIZE,
                8,
                EGL_BLUE_SIZE,
                8,
                EGL_ALPHA_SIZE,
                8,
                EGL_NONE,
            ];
            let fallback_attrs = [
                EGL_RENDERABLE_TYPE,
                EGL_OPENGL_ES2_BIT,
                EGL_RED_SIZE,
                8,
                EGL_GREEN_SIZE,
                8,
                EGL_BLUE_SIZE,
                8,
                EGL_ALPHA_SIZE,
                8,
                EGL_NONE,
            ];
            // SAFETY: Attribute arrays are EGL_NONE-terminated and `chosen` holds 1 entry.
            let ok =
                unsafe { (egl.choose_config)(display, attrs.as_ptr(), &mut chosen, 1, &mut count) };
            if ok != EGL_TRUE || count == 0 {
                let ok = unsafe {
                    (egl.choose_config)(
                        display,
                        fallback_attrs.as_ptr(),
                        &mut chosen,
                        1,
                        &mut count,
                    )
                };
                if ok != EGL_TRUE || count == 0 {
                    return init_err("eglChooseConfig failed");
                }
            }
            chosen
        };
        let ctx_attrs = [EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE];
        // SAFETY: `display` is initialized, `config` is valid or `EGL_NO_CONFIG_KHR`.
        let context =
            unsafe { (egl.create_context)(display, config, EGL_NO_CONTEXT, ctx_attrs.as_ptr()) };
        if context == EGL_NO_CONTEXT {
            return init_err("eglCreateContext(GLES2) failed");
        }
        // SAFETY: Making the newly created surfaceless context current.
        if unsafe { (egl.make_current)(display, EGL_NO_SURFACE, EGL_NO_SURFACE, context) }
            != EGL_TRUE
        {
            unsafe {
                (egl.destroy_context)(display, context);
                (egl.terminate)(display);
            }
            return Err("eglMakeCurrent failed".into());
        }

        let gl_lib = match load_lib(&["libGLESv2.so.2", "libGLESv2.so"]) {
            Ok(lib) => lib,
            Err(err) => {
                unsafe {
                    (egl.make_current)(display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
                    (egl.destroy_context)(display, context);
                    (egl.terminate)(display);
                }
                return Err(err);
            }
        };
        let image_target_texture_2d_oes =
            match egl_proc(egl.get_proc_address, b"glEGLImageTargetTexture2DOES\0") {
                Some(f) => f,
                None => {
                    unsafe {
                        (egl.make_current)(display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
                        (egl.destroy_context)(display, context);
                        (egl.terminate)(display);
                    }
                    return Err("missing glEGLImageTargetTexture2DOES".into());
                }
            };
        let gl = (|| -> Result<GlFns, String> {
            Ok(GlFns {
                get_string: load_sym(&gl_lib, b"glGetString\0")?,
                viewport: load_sym(&gl_lib, b"glViewport\0")?,
                scissor: load_sym(&gl_lib, b"glScissor\0")?,
                enable: load_sym(&gl_lib, b"glEnable\0")?,
                disable: load_sym(&gl_lib, b"glDisable\0")?,
                blend_func: load_sym(&gl_lib, b"glBlendFunc\0")?,
                clear_color: load_sym(&gl_lib, b"glClearColor\0")?,
                clear: load_sym(&gl_lib, b"glClear\0")?,
                flush: load_sym(&gl_lib, b"glFlush\0")?,
                pixel_storei: load_sym(&gl_lib, b"glPixelStorei\0")?,
                gen_textures: load_sym(&gl_lib, b"glGenTextures\0")?,
                delete_textures: load_sym(&gl_lib, b"glDeleteTextures\0")?,
                bind_texture: load_sym(&gl_lib, b"glBindTexture\0")?,
                active_texture: load_sym(&gl_lib, b"glActiveTexture\0")?,
                tex_parameteri: load_sym(&gl_lib, b"glTexParameteri\0")?,
                tex_image_2d: load_sym(&gl_lib, b"glTexImage2D\0")?,
                tex_sub_image_2d: load_sym(&gl_lib, b"glTexSubImage2D\0")?,
                gen_buffers: load_sym(&gl_lib, b"glGenBuffers\0")?,
                delete_buffers: load_sym(&gl_lib, b"glDeleteBuffers\0")?,
                bind_buffer: load_sym(&gl_lib, b"glBindBuffer\0")?,
                buffer_data: load_sym(&gl_lib, b"glBufferData\0")?,
                gen_framebuffers: load_sym(&gl_lib, b"glGenFramebuffers\0")?,
                delete_framebuffers: load_sym(&gl_lib, b"glDeleteFramebuffers\0")?,
                bind_framebuffer: load_sym(&gl_lib, b"glBindFramebuffer\0")?,
                framebuffer_texture_2d: load_sym(&gl_lib, b"glFramebufferTexture2D\0")?,
                check_framebuffer_status: load_sym(&gl_lib, b"glCheckFramebufferStatus\0")?,
                create_shader: load_sym(&gl_lib, b"glCreateShader\0")?,
                shader_source: load_sym(&gl_lib, b"glShaderSource\0")?,
                compile_shader: load_sym(&gl_lib, b"glCompileShader\0")?,
                get_shaderiv: load_sym(&gl_lib, b"glGetShaderiv\0")?,
                delete_shader: load_sym(&gl_lib, b"glDeleteShader\0")?,
                create_program: load_sym(&gl_lib, b"glCreateProgram\0")?,
                attach_shader: load_sym(&gl_lib, b"glAttachShader\0")?,
                bind_attrib_location: load_sym(&gl_lib, b"glBindAttribLocation\0")?,
                link_program: load_sym(&gl_lib, b"glLinkProgram\0")?,
                get_programiv: load_sym(&gl_lib, b"glGetProgramiv\0")?,
                use_program: load_sym(&gl_lib, b"glUseProgram\0")?,
                delete_program: load_sym(&gl_lib, b"glDeleteProgram\0")?,
                get_uniform_location: load_sym(&gl_lib, b"glGetUniformLocation\0")?,
                uniform1i: load_sym(&gl_lib, b"glUniform1i\0")?,
                uniform2f: load_sym(&gl_lib, b"glUniform2f\0")?,
                enable_vertex_attrib_array: load_sym(&gl_lib, b"glEnableVertexAttribArray\0")?,
                disable_vertex_attrib_array: load_sym(&gl_lib, b"glDisableVertexAttribArray\0")?,
                vertex_attrib_pointer: load_sym(&gl_lib, b"glVertexAttribPointer\0")?,
                draw_arrays: load_sym(&gl_lib, b"glDrawArrays\0")?,
                image_target_texture_2d_oes,
                _lib: gl_lib,
            })
        })();
        let gl = match gl {
            Ok(gl) => gl,
            Err(err) => {
                unsafe {
                    (egl.make_current)(display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
                    (egl.destroy_context)(display, context);
                    (egl.terminate)(display);
                }
                return Err(err);
            }
        };

        // SAFETY: EGL context is current; reading GL_EXTENSIONS string if non-null.
        let gl_exts = unsafe {
            let ptr = (gl.get_string)(GL_EXTENSIONS);
            if ptr.is_null() {
                String::new()
            } else {
                CStr::from_ptr(ptr.cast()).to_string_lossy().into_owned()
            }
        };
        if !has_ext(&gl_exts, "GL_OES_EGL_image") {
            unsafe {
                (egl.make_current)(display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
                (egl.destroy_context)(display, context);
                (egl.terminate)(display);
            }
            return Err("missing GL_OES_EGL_image".into());
        }

        let rounded_prog = link_program(
            &gl,
            ROUNDED_VERT,
            ROUNDED_FRAG,
            &[
                (0, "a_pos"),
                (1, "a_local"),
                (2, "a_half"),
                (3, "a_radii"),
                (4, "a_color"),
                (5, "a_border"),
            ],
        )?;
        let rounded = RoundedProgram {
            program: rounded_prog,
            u_viewport: uniform_loc(&gl, rounded_prog, "u_viewport")?,
        };
        let tex_prog = link_program(
            &gl,
            TEX_VERT,
            TEX_FRAG,
            &[(0, "a_pos"), (1, "a_uv"), (2, "a_alpha")],
        )?;
        let textured = TexProgram {
            program: tex_prog,
            u_viewport: uniform_loc(&gl, tex_prog, "u_viewport")?,
            u_tex: uniform_loc(&gl, tex_prog, "u_tex")?,
        };

        let mut vbo: GLuint = 0;
        let mut atlas_tex: GLuint = 0;
        let mut scratch_tex: GLuint = 0;
        let zero_atlas = vec![0u8; ATLAS_SIZE as usize * ATLAS_SIZE as usize * 4];
        // SAFETY: EGL context is current; creating dynamic batch VBO, atlas texture, and scratch texture.
        unsafe {
            (gl.pixel_storei)(GL_UNPACK_ALIGNMENT, 4);
            (gl.gen_buffers)(1, &mut vbo);
            (gl.bind_buffer)(GL_ARRAY_BUFFER, vbo);
            (gl.gen_textures)(1, &mut atlas_tex);
            (gl.bind_texture)(GL_TEXTURE_2D, atlas_tex);
            (gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            (gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            (gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
            (gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
            (gl.tex_image_2d)(
                GL_TEXTURE_2D,
                0,
                GL_RGBA as GLint,
                ATLAS_SIZE as GLsizei,
                ATLAS_SIZE as GLsizei,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                zero_atlas.as_ptr().cast(),
            );
            (gl.gen_textures)(1, &mut scratch_tex);
            (gl.bind_texture)(GL_TEXTURE_2D, scratch_tex);
            (gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            (gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            (gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
            (gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
        }

        let mut tex_filters = HashMap::new();
        tex_filters.insert(atlas_tex, GL_NEAREST);
        tex_filters.insert(scratch_tex, GL_NEAREST);
        let state = GlState {
            bound_tex: scratch_tex,
            bound_vbo: vbo,
            tex_filters,
            ..GlState::default()
        };

        Ok(Self {
            egl,
            gl,
            display,
            context,
            is_current: Cell::new(true),
            state: RefCell::new(state),
            has_import_modifiers,
            vbo,
            rounded,
            textured,
            atlas_tex,
            textures: TextureIndex::new(ATLAS_SIZE),
            scratch_tex,
            batch: BatchKind::None,
            rounded_verts: Vec::with_capacity(6 * ROUNDED_FLOATS * 32),
            tex_verts: Vec::with_capacity(6 * TEX_FLOATS * 64),
            prepared_buf: Vec::new(),
        })
    }

    fn make_current(&self) -> Result<(), String> {
        if self.is_current.get() {
            return Ok(());
        }
        // SAFETY: `display` and `context` are live and owned by `self`.
        if unsafe {
            (self.egl.make_current)(self.display, EGL_NO_SURFACE, EGL_NO_SURFACE, self.context)
        } != EGL_TRUE
        {
            return Err("eglMakeCurrent failed".into());
        }
        self.is_current.set(true);
        Ok(())
    }

    /// Import a multi-plane `DRM_FORMAT_ARGB8888` DMA-BUF as an `EGLImageKHR` + FBO target.
    pub fn import_target(
        &self,
        width: u32,
        height: u32,
        planes: &[DmaPlane<'_>],
    ) -> Result<GpuTarget, String> {
        if planes.is_empty() || planes.len() > 4 {
            return Err(format!("unsupported plane count {}", planes.len()));
        }
        self.make_current()?;
        let mut attrs = vec![
            EGL_WIDTH,
            width as c_int,
            EGL_HEIGHT,
            height as c_int,
            EGL_LINUX_DRM_FOURCC_EXT,
            ARGB8888_FOURCC as c_int,
        ];
        for (i, plane) in planes.iter().enumerate() {
            let (fd_a, off_a, pitch_a, mod_lo_a, mod_hi_a) = PLANE_ATTRS[i];
            attrs.extend_from_slice(&[
                fd_a,
                plane.fd.as_raw_fd(),
                off_a,
                plane.offset as c_int,
                pitch_a,
                plane.stride as c_int,
            ]);
            if self.has_import_modifiers && plane.modifier != DRM_FORMAT_MOD_INVALID {
                attrs.extend_from_slice(&[
                    mod_lo_a,
                    plane.modifier as c_int,
                    mod_hi_a,
                    (plane.modifier >> 32) as c_int,
                ]);
            }
        }
        attrs.push(EGL_NONE);

        // SAFETY: `attrs` is EGL_NONE-terminated and all plane fds stay valid during the call.
        let image = unsafe {
            (self.egl.create_image_khr)(
                self.display,
                EGL_NO_CONTEXT,
                EGL_LINUX_DMA_BUF_EXT,
                ptr::null_mut(),
                attrs.as_ptr(),
            )
        };
        if image == EGL_NO_IMAGE_KHR {
            return Err("eglCreateImageKHR(DMA_BUF) failed".into());
        }

        let mut tex: GLuint = 0;
        let mut fbo: GLuint = 0;
        // SAFETY: EGL context is current and `image` is a valid `EGLImageKHR`.
        let status = unsafe {
            (self.gl.gen_textures)(1, &mut tex);
            (self.gl.bind_texture)(GL_TEXTURE_2D, tex);
            (self.gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            (self.gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            (self.gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
            (self.gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
            (self.gl.image_target_texture_2d_oes)(GL_TEXTURE_2D, image);
            (self.gl.gen_framebuffers)(1, &mut fbo);
            (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, fbo);
            (self.gl.framebuffer_texture_2d)(
                GL_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_TEXTURE_2D,
                tex,
                0,
            );
            (self.gl.check_framebuffer_status)(GL_FRAMEBUFFER)
        };
        if status != GL_FRAMEBUFFER_COMPLETE {
            // SAFETY: Cleaning up incomplete FBO/texture/image on current context.
            unsafe {
                (self.gl.delete_framebuffers)(1, &fbo);
                (self.gl.delete_textures)(1, &tex);
                (self.egl.destroy_image_khr)(self.display, image);
            }
            let mut state = self.state.borrow_mut();
            if state.bound_fbo == fbo {
                state.bound_fbo = 0;
            }
            if state.bound_tex == tex {
                state.bound_tex = 0;
            }
            return Err(format!("FBO incomplete: {status:#x}"));
        }
        let mut state = self.state.borrow_mut();
        state.bound_fbo = fbo;
        state.bound_tex = tex;
        state.tex_filters.insert(tex, GL_NEAREST);
        Ok(GpuTarget { image, tex, fbo })
    }

    pub fn destroy_target(&self, target: &GpuTarget) {
        if self.make_current().is_err() {
            return;
        }
        {
            let mut state = self.state.borrow_mut();
            if state.bound_fbo == target.fbo {
                state.bound_fbo = 0;
            }
            if state.bound_tex == target.tex {
                state.bound_tex = 0;
            }
            state.tex_filters.remove(&target.tex);
        }
        // SAFETY: `target` handles were created on this context and are destroyed once.
        unsafe {
            (self.gl.delete_framebuffers)(1, &target.fbo);
            (self.gl.delete_textures)(1, &target.tex);
            (self.egl.destroy_image_khr)(self.display, target.image);
        }
    }

    /// Clear cached textures (called on `rest()` to reduce idle GPU memory).
    pub fn trim_cache(&mut self) {
        if self.make_current().is_err() {
            return;
        }
        let dead = self.textures.clear();
        self.delete_textures(&dead);
        self.zero_atlas();
    }

    fn delete_textures(&self, ids: &[GLuint]) {
        if ids.is_empty() {
            return;
        }
        {
            let mut state = self.state.borrow_mut();
            for &id in ids {
                state.tex_filters.remove(&id);
                if state.bound_tex == id {
                    state.bound_tex = 0;
                }
            }
        }
        // SAFETY: `ids` are valid standalone GL texture IDs from `TextureIndex`.
        unsafe {
            (self.gl.delete_textures)(ids.len() as GLsizei, ids.as_ptr());
        }
    }

    fn bind_texture(&self, tex: GLuint) {
        let mut state = self.state.borrow_mut();
        if state.bound_tex == tex {
            return;
        }
        state.bound_tex = tex;
        // SAFETY: EGL context is current and `tex` is a valid GL texture handle.
        unsafe {
            (self.gl.bind_texture)(GL_TEXTURE_2D, tex);
        }
    }

    fn set_texture_filter(&self, tex: GLuint, filter: GLint) {
        let needs_update = self.state.borrow().tex_filters.get(&tex).copied() != Some(filter);
        if !needs_update {
            return;
        }
        self.bind_texture(tex);
        self.state.borrow_mut().tex_filters.insert(tex, filter);
        // SAFETY: `tex` is currently bound on GL_TEXTURE_2D.
        unsafe {
            (self.gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, filter);
            (self.gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, filter);
        }
    }

    fn set_program(&self, program: GLuint) {
        let mut state = self.state.borrow_mut();
        if state.program == program {
            return;
        }
        state.program = program;
        // SAFETY: `program` is a valid linked program owned by `self`.
        unsafe {
            (self.gl.use_program)(program);
        }
    }

    fn set_blend(&self, blend: GpuBlend) {
        let mut state = self.state.borrow_mut();
        if state.blend == Some(blend) {
            return;
        }
        state.blend = Some(blend);
        // SAFETY: EGL context is current.
        unsafe {
            match blend {
                GpuBlend::Replace => (self.gl.disable)(GL_BLEND),
                GpuBlend::SourceOver => {
                    (self.gl.enable)(GL_BLEND);
                    (self.gl.blend_func)(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
                }
                GpuBlend::DestinationOut => {
                    (self.gl.enable)(GL_BLEND);
                    (self.gl.blend_func)(GL_ZERO, GL_ONE_MINUS_SRC_ALPHA);
                }
            }
        }
    }

    fn set_scissor_enabled(&self, enabled: bool) {
        let mut state = self.state.borrow_mut();
        if state.scissor_enabled == Some(enabled) {
            return;
        }
        state.scissor_enabled = Some(enabled);
        // SAFETY: EGL context is current.
        unsafe {
            if enabled {
                (self.gl.enable)(GL_SCISSOR_TEST);
            } else {
                (self.gl.disable)(GL_SCISSOR_TEST);
            }
        }
    }

    fn set_scissor(&self, s: Scissor) {
        let mut state = self.state.borrow_mut();
        if state.scissor == Some(s) {
            return;
        }
        state.scissor = Some(s);
        // SAFETY: EGL context is current; `s` matches top-left FBO row-0 layout.
        unsafe {
            (self.gl.scissor)(s.x, s.y, s.w, s.h);
        }
    }

    fn set_enabled_attribs(&self, count: u8) {
        let mut state = self.state.borrow_mut();
        let prev = state.enabled_attribs;
        if prev == count {
            return;
        }
        state.enabled_attribs = count;
        // SAFETY: Enabling/disabling vertex attribute arrays `0..count` on the current context.
        unsafe {
            if count > prev {
                for loc in prev..count {
                    (self.gl.enable_vertex_attrib_array)(GLuint::from(loc));
                }
            } else {
                for loc in count..prev {
                    (self.gl.disable_vertex_attrib_array)(GLuint::from(loc));
                }
            }
        }
    }

    fn zero_atlas(&self) {
        let size = self.textures.atlas_size();
        let zero = vec![0u8; size as usize * size as usize * 4];
        self.bind_texture(self.atlas_tex);
        // SAFETY: Uploading zeroed RGBA8 buffer matching `atlas_tex` dimensions.
        unsafe {
            (self.gl.tex_image_2d)(
                GL_TEXTURE_2D,
                0,
                GL_RGBA as GLint,
                size as GLsizei,
                size as GLsizei,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                zero.as_ptr().cast(),
            );
        }
    }

    fn upload_to_atlas(&self, slot: AtlasSlot, w: u32, h: u32, data: &[u8]) {
        self.bind_texture(self.atlas_tex);
        // SAFETY: `slot` fits inside `atlas_tex` and `data` has `w * h * 4` bytes.
        unsafe {
            (self.gl.tex_sub_image_2d)(
                GL_TEXTURE_2D,
                0,
                slot.x as GLint,
                slot.y as GLint,
                w as GLsizei,
                h as GLsizei,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                data.as_ptr().cast(),
            );
        }
    }

    fn create_standalone_tex(&self, w: u32, h: u32, data: &[u8]) -> GLuint {
        let mut tex: GLuint = 0;
        // SAFETY: Creating standalone RGBA8 texture and uploading `data` (`w * h * 4` bytes).
        unsafe {
            (self.gl.gen_textures)(1, &mut tex);
            (self.gl.bind_texture)(GL_TEXTURE_2D, tex);
            (self.gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            (self.gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            (self.gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
            (self.gl.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
            (self.gl.tex_image_2d)(
                GL_TEXTURE_2D,
                0,
                GL_RGBA as GLint,
                w as GLsizei,
                h as GLsizei,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                data.as_ptr().cast(),
            );
        }
        let mut state = self.state.borrow_mut();
        state.bound_tex = tex;
        state.tex_filters.insert(tex, GL_NEAREST);
        tex
    }

    fn upload_scratch(&mut self, pixmap: &Pixmap, viewport: (f32, f32)) {
        // Flush any queued batch referencing `scratch_tex` before replacing its storage.
        if matches!(self.batch, BatchKind::Texture { tex, .. } if tex == self.scratch_tex) {
            self.flush_batch(viewport);
        }
        self.bind_texture(self.scratch_tex);
        // SAFETY: Uploading short-lived rasterized path patch to `scratch_tex`.
        unsafe {
            (self.gl.tex_image_2d)(
                GL_TEXTURE_2D,
                0,
                GL_RGBA as GLint,
                pixmap.width() as GLsizei,
                pixmap.height() as GLsizei,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                pixmap.data().as_ptr().cast(),
            );
        }
    }

    fn try_alloc_atlas(
        &mut self,
        w: u32,
        h: u32,
        allow_reset: bool,
        flush_vp: Option<(f32, f32)>,
    ) -> Option<AtlasSlot> {
        if let Some(slot) = self.textures.alloc_slot(w, h) {
            return Some(slot);
        }
        if allow_reset && w <= MAX_ATLAS_SPRITE && h <= MAX_ATLAS_SPRITE {
            if let Some(vp) = flush_vp {
                if matches!(self.batch, BatchKind::Texture { tex, .. } if tex == self.atlas_tex) {
                    self.flush_batch(vp);
                }
            }
            self.textures.reset_atlas();
            self.zero_atlas();
            return self.textures.alloc_slot(w, h);
        }
        None
    }

    fn upload_cached(
        &mut self,
        pixmap: &Rc<Pixmap>,
        allow_atlas_reset: bool,
        flush_vp: Option<(f32, f32)>,
    ) -> (GLuint, Option<AtlasSlot>) {
        let key = Rc::as_ptr(pixmap) as usize;
        let weak = Rc::downgrade(pixmap);
        if let Some(loc) = self.textures.get(key, &weak) {
            return match loc {
                TexLoc::Atlas(slot) => (self.atlas_tex, Some(slot)),
                TexLoc::Standalone { tex, .. } => (tex, None),
            };
        }
        let (w, h) = (pixmap.width(), pixmap.height());
        let data = pixmap.data();
        if let Some(slot) = self.try_alloc_atlas(w, h, allow_atlas_reset, flush_vp) {
            self.upload_to_atlas(slot, w, h, data);
            if let Some(old) = self.textures.insert(key, weak, TexLoc::Atlas(slot)) {
                self.delete_textures(&[old]);
            }
            return (self.atlas_tex, Some(slot));
        }
        let tex = self.create_standalone_tex(w, h, data);
        if let Some(old) = self
            .textures
            .insert(key, weak, TexLoc::Standalone { tex, w, h })
        {
            self.delete_textures(&[old]);
        }
        (tex, None)
    }

    fn upload_path_cached(
        &mut self,
        key: u64,
        pixmap: &Pixmap,
        allow_atlas_reset: bool,
        flush_vp: Option<(f32, f32)>,
    ) -> Option<(GLuint, [f32; 4])> {
        let (w, h) = (pixmap.width(), pixmap.height());
        if w > MAX_ATLAS_SPRITE || h > MAX_ATLAS_SPRITE {
            return None;
        }
        let atlas_size = self.textures.atlas_size();
        if let Some(slot) = self.try_alloc_atlas(w, h, allow_atlas_reset, flush_vp) {
            self.upload_to_atlas(slot, w, h, pixmap.data());
            let dead = self.textures.insert_path(key, TexLoc::Atlas(slot));
            self.delete_textures(&dead);
            return Some((self.atlas_tex, slot.uv(atlas_size, None)));
        }
        let tex = self.create_standalone_tex(w, h, pixmap.data());
        let dead = self
            .textures
            .insert_path(key, TexLoc::Standalone { tex, w, h });
        self.delete_textures(&dead);
        Some((tex, [0.0, 0.0, 1.0, 1.0]))
    }

    fn flush_batch(&mut self, (vw, vh): (f32, f32)) {
        match self.batch {
            BatchKind::None => return,
            BatchKind::Rounded(blend) => {
                if self.rounded_verts.is_empty() {
                    self.batch = BatchKind::None;
                    return;
                }
                self.set_program(self.rounded.program);
                self.set_blend(blend);
                if self.state.borrow().rounded_viewport != Some((vw, vh)) {
                    self.state.borrow_mut().rounded_viewport = Some((vw, vh));
                    // SAFETY: `self.rounded.program` is currently bound.
                    unsafe {
                        (self.gl.uniform2f)(self.rounded.u_viewport, vw, vh);
                    }
                }
                let stride = (ROUNDED_FLOATS * std::mem::size_of::<f32>()) as GLsizei;
                let bytes = std::mem::size_of_val(self.rounded_verts.as_slice()) as GLsizeiptr;
                let count = (self.rounded_verts.len() / ROUNDED_FLOATS) as GLsizei;
                self.set_enabled_attribs(6);
                // SAFETY: Dynamic VBO is bound and holds `count` vertices of `ROUNDED_FLOATS` floats.
                unsafe {
                    (self.gl.buffer_data)(
                        GL_ARRAY_BUFFER,
                        bytes,
                        self.rounded_verts.as_ptr().cast(),
                        GL_STREAM_DRAW,
                    );
                    let fsz = std::mem::size_of::<f32>();
                    (self.gl.vertex_attrib_pointer)(0, 2, GL_FLOAT, GL_FALSE, stride, ptr::null());
                    (self.gl.vertex_attrib_pointer)(
                        1,
                        2,
                        GL_FLOAT,
                        GL_FALSE,
                        stride,
                        (2 * fsz) as *const c_void,
                    );
                    (self.gl.vertex_attrib_pointer)(
                        2,
                        2,
                        GL_FLOAT,
                        GL_FALSE,
                        stride,
                        (4 * fsz) as *const c_void,
                    );
                    (self.gl.vertex_attrib_pointer)(
                        3,
                        4,
                        GL_FLOAT,
                        GL_FALSE,
                        stride,
                        (6 * fsz) as *const c_void,
                    );
                    (self.gl.vertex_attrib_pointer)(
                        4,
                        4,
                        GL_FLOAT,
                        GL_FALSE,
                        stride,
                        (10 * fsz) as *const c_void,
                    );
                    (self.gl.vertex_attrib_pointer)(
                        5,
                        1,
                        GL_FLOAT,
                        GL_FALSE,
                        stride,
                        (14 * fsz) as *const c_void,
                    );
                    (self.gl.draw_arrays)(GL_TRIANGLES, 0, count);
                }
                self.rounded_verts.clear();
            }
            BatchKind::Texture { tex, blend, filter } => {
                if self.tex_verts.is_empty() {
                    self.batch = BatchKind::None;
                    return;
                }
                self.set_program(self.textured.program);
                self.set_blend(blend);
                if self.state.borrow().tex_viewport != Some((vw, vh)) {
                    self.state.borrow_mut().tex_viewport = Some((vw, vh));
                    // SAFETY: `self.textured.program` is currently bound.
                    unsafe {
                        (self.gl.uniform2f)(self.textured.u_viewport, vw, vh);
                    }
                }
                if !self.state.borrow().tex_sampler_bound {
                    self.state.borrow_mut().tex_sampler_bound = true;
                    // SAFETY: `self.textured.program` is bound and GL_TEXTURE0 is active.
                    unsafe {
                        (self.gl.uniform1i)(self.textured.u_tex, 0);
                    }
                }
                self.bind_texture(tex);
                self.set_texture_filter(tex, filter);
                let stride = (TEX_FLOATS * std::mem::size_of::<f32>()) as GLsizei;
                let bytes = std::mem::size_of_val(self.tex_verts.as_slice()) as GLsizeiptr;
                let count = (self.tex_verts.len() / TEX_FLOATS) as GLsizei;
                self.set_enabled_attribs(3);
                // SAFETY: Dynamic VBO is bound and holds `count` vertices of `TEX_FLOATS` floats.
                unsafe {
                    (self.gl.buffer_data)(
                        GL_ARRAY_BUFFER,
                        bytes,
                        self.tex_verts.as_ptr().cast(),
                        GL_STREAM_DRAW,
                    );
                    let fsz = std::mem::size_of::<f32>();
                    (self.gl.vertex_attrib_pointer)(0, 2, GL_FLOAT, GL_FALSE, stride, ptr::null());
                    (self.gl.vertex_attrib_pointer)(
                        1,
                        2,
                        GL_FLOAT,
                        GL_FALSE,
                        stride,
                        (2 * fsz) as *const c_void,
                    );
                    (self.gl.vertex_attrib_pointer)(
                        2,
                        1,
                        GL_FLOAT,
                        GL_FALSE,
                        stride,
                        (4 * fsz) as *const c_void,
                    );
                    (self.gl.draw_arrays)(GL_TRIANGLES, 0, count);
                }
                self.tex_verts.clear();
            }
        }
        self.batch = BatchKind::None;
    }

    fn queue_rounded(&mut self, viewport: (f32, f32), geom: RoundedQuad, scissor: Scissor) {
        if self.batch != BatchKind::Rounded(geom.blend) {
            self.flush_batch(viewport);
            self.batch = BatchKind::Rounded(geom.blend);
        }
        push_rounded_quad(
            &mut self.rounded_verts,
            geom.quad,
            geom.half,
            geom.radii,
            geom.color,
            geom.border,
            scissor,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn queue_texture(
        &mut self,
        viewport: (f32, f32),
        tex: GLuint,
        quad: [f32; 4],
        uv: [f32; 4],
        alpha: f32,
        filter: GLint,
        blend: GpuBlend,
        scissor: Scissor,
    ) {
        let want = BatchKind::Texture { tex, blend, filter };
        if self.batch != want {
            self.flush_batch(viewport);
            self.batch = want;
        }
        push_texture_quad(&mut self.tex_verts, quad, uv, alpha, scissor);
    }

    fn resolve_picture(
        &mut self,
        pixmap: &Rc<Pixmap>,
        src: Option<tapdraw::tiny_skia::IntRect>,
        allow_atlas_reset: bool,
        flush_vp: Option<(f32, f32)>,
    ) -> Option<(GLuint, [f32; 4], f32, f32)> {
        let atlas_size = self.textures.atlas_size();
        let (sw, sh, crop) = picture_crop((pixmap.width(), pixmap.height()), src)?;
        let (tex, slot) = self.upload_cached(pixmap, allow_atlas_reset, flush_vp);
        let uv = match slot {
            Some(slot) => slot.uv(atlas_size, crop),
            None => {
                let (pw, ph) = (pixmap.width() as f32, pixmap.height() as f32);
                match crop {
                    Some((sx, sy, cw, ch)) => [
                        sx as f32 / pw,
                        sy as f32 / ph,
                        cw as f32 / pw,
                        ch as f32 / ph,
                    ],
                    None => [0.0, 0.0, 1.0, 1.0],
                }
            }
        };
        Some((tex, uv, sw as f32, sh as f32))
    }

    fn emit_step_stream(
        &mut self,
        step: DrawStep<'_>,
        scale: u32,
        clip: Option<Scissor>,
        vp: (f32, f32),
    ) {
        if step.area.w == 0 || step.area.h == 0 {
            return;
        }
        let step_scissor = Scissor::from(step.area);
        let scissor = match clip {
            Some(c) => match step_scissor.intersect(c) {
                Some(inter) => inter,
                None => return,
            },
            None => step_scissor,
        };
        if let Some(geom) = step_to_rounded(&step, scale) {
            self.queue_rounded(vp, geom, scissor);
            return;
        }
        match step.what {
            DrawWhat::Color(_) | DrawWhat::Rounded { .. } => {}
            DrawWhat::Shape { .. } | DrawWhat::Line { .. } => {
                let blend = match step.what {
                    DrawWhat::Shape {
                        mode: BlendMode::DestinationOut,
                        ..
                    } => GpuBlend::DestinationOut,
                    _ => GpuBlend::SourceOver,
                };
                let quad = [
                    step.area.x as f32,
                    step.area.y as f32,
                    step.area.w as f32,
                    step.area.h as f32,
                ];
                let atlas_size = self.textures.atlas_size();
                if let Some(key) = path_fingerprint(&step, scale) {
                    if let Some(loc) = self.textures.get_path(key) {
                        let (tex, uv) = match loc {
                            TexLoc::Atlas(slot) => (self.atlas_tex, slot.uv(atlas_size, None)),
                            TexLoc::Standalone { tex, .. } => (tex, [0.0, 0.0, 1.0, 1.0]),
                        };
                        self.queue_texture(vp, tex, quad, uv, 1.0, GL_NEAREST, blend, scissor);
                        return;
                    }
                    let Some((pixmap, raster_blend)) = rasterize_step(&step, scale) else {
                        return;
                    };
                    let (tex, uv) = match self.upload_path_cached(key, &pixmap, true, Some(vp)) {
                        Some(pair) => pair,
                        None => {
                            self.upload_scratch(&pixmap, vp);
                            (self.scratch_tex, [0.0, 0.0, 1.0, 1.0])
                        }
                    };
                    self.queue_texture(vp, tex, quad, uv, 1.0, GL_NEAREST, raster_blend, scissor);
                } else {
                    let Some((pixmap, raster_blend)) = rasterize_step(&step, scale) else {
                        return;
                    };
                    self.upload_scratch(&pixmap, vp);
                    self.queue_texture(
                        vp,
                        self.scratch_tex,
                        quad,
                        [0.0, 0.0, 1.0, 1.0],
                        1.0,
                        GL_NEAREST,
                        raster_blend,
                        scissor,
                    );
                }
            }
            DrawWhat::Picture {
                pixmap,
                at: (left, top),
                zoom,
                alpha,
                src,
            } => {
                if alpha <= 0.0 || zoom <= 0.0 {
                    return;
                }
                let Some((tex, uv, sw, sh)) = self.resolve_picture(pixmap, src, true, Some(vp))
                else {
                    return;
                };
                let filter = if (zoom - 1.0).abs() >= f32::EPSILON {
                    GL_LINEAR
                } else {
                    GL_NEAREST
                };
                self.queue_texture(
                    vp,
                    tex,
                    [left, top, sw * zoom, sh * zoom],
                    uv,
                    alpha,
                    filter,
                    GpuBlend::SourceOver,
                    scissor,
                );
            }
        }
    }

    fn begin_render(&mut self, target: &GpuTarget, (width, height): (u32, u32)) {
        self.textures.begin_frame();
        let dead = self.textures.prune_dead();
        self.delete_textures(&dead);
        self.batch = BatchKind::None;
        self.rounded_verts.clear();
        self.tex_verts.clear();
        let mut state = self.state.borrow_mut();
        // SAFETY: `target.fbo` and `self.vbo` are live on the current EGL context.
        unsafe {
            if state.bound_fbo != target.fbo {
                state.bound_fbo = target.fbo;
                (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, target.fbo);
            }
            if state.viewport != Some((width, height)) {
                state.viewport = Some((width, height));
                (self.gl.viewport)(0, 0, width as GLsizei, height as GLsizei);
            }
            if state.bound_vbo != self.vbo {
                state.bound_vbo = self.vbo;
                (self.gl.bind_buffer)(GL_ARRAY_BUFFER, self.vbo);
            }
            if !state.active_unit_zero {
                state.active_unit_zero = true;
                (self.gl.active_texture)(GL_TEXTURE0);
            }
            (self.gl.clear_color)(0.0, 0.0, 0.0, 0.0);
        }
    }

    /// Render `steps` into `target` according to `plan`, ending with `glFlush()`.
    pub fn render_steps<'a>(
        &mut self,
        target: &GpuTarget,
        size: (u32, u32),
        scale: u32,
        plan: &RedrawPlan,
        steps: impl Iterator<Item = DrawStep<'a>>,
    ) -> Result<(), String> {
        if matches!(plan, RedrawPlan::None) {
            return Ok(());
        }
        self.make_current()?;
        self.begin_render(target, size);
        let vp = (size.0 as f32, size.1 as f32);

        match plan {
            RedrawPlan::None => return Ok(()),
            RedrawPlan::Full => {
                self.set_scissor_enabled(false);
                // SAFETY: `target.fbo` is bound and scissor is disabled for full-frame clear.
                unsafe {
                    (self.gl.clear)(GL_COLOR_BUFFER_BIT);
                }
                for step in steps {
                    self.emit_step_stream(step, scale, None, vp);
                }
                self.flush_batch(vp);
            }
            RedrawPlan::Partial(rects) if rects.len() == 1 => {
                let sc = Scissor::from(rects[0]);
                self.set_scissor_enabled(true);
                self.set_scissor(sc);
                // SAFETY: `target.fbo` is bound and scissor restricts clear to `sc`.
                unsafe {
                    (self.gl.clear)(GL_COLOR_BUFFER_BIT);
                }
                for step in steps {
                    self.emit_step_stream(step, scale, Some(sc), vp);
                }
                self.flush_batch(vp);
            }
            RedrawPlan::Partial(rects) => {
                let mut prepared = std::mem::take(&mut self.prepared_buf);
                prepared.clear();
                let mut fallback_pixmaps: Vec<Pixmap> = Vec::new();
                let mut uses_atlas = false;

                for step in steps {
                    if step.area.w == 0 || step.area.h == 0 {
                        continue;
                    }
                    if !rects.iter().any(|r| r.intersects(step.area)) {
                        continue;
                    }
                    let scissor = Scissor::from(step.area);
                    if let Some(geom) = step_to_rounded(&step, scale) {
                        prepared.push(PreparedCmd::Rounded { scissor, geom });
                        continue;
                    }
                    match step.what {
                        DrawWhat::Color(_) | DrawWhat::Rounded { .. } => {}
                        DrawWhat::Shape { .. } | DrawWhat::Line { .. } => {
                            let quad = [
                                step.area.x as f32,
                                step.area.y as f32,
                                step.area.w as f32,
                                step.area.h as f32,
                            ];
                            let atlas_size = self.textures.atlas_size();
                            if let Some(key) = path_fingerprint(&step, scale) {
                                if let Some(loc) = self.textures.get_path(key) {
                                    let (tex, uv) = match loc {
                                        TexLoc::Atlas(slot) => {
                                            uses_atlas = true;
                                            (self.atlas_tex, slot.uv(atlas_size, None))
                                        }
                                        TexLoc::Standalone { tex, .. } => {
                                            (tex, [0.0, 0.0, 1.0, 1.0])
                                        }
                                    };
                                    let blend = match step.what {
                                        DrawWhat::Shape {
                                            mode: BlendMode::DestinationOut,
                                            ..
                                        } => GpuBlend::DestinationOut,
                                        _ => GpuBlend::SourceOver,
                                    };
                                    prepared.push(PreparedCmd::Texture {
                                        scissor,
                                        quad,
                                        uv,
                                        tex: TexRef::Id(tex),
                                        alpha: 1.0,
                                        filter: GL_NEAREST,
                                        blend,
                                    });
                                    continue;
                                }
                                let Some((pixmap, blend)) = rasterize_step(&step, scale) else {
                                    continue;
                                };
                                match self.upload_path_cached(key, &pixmap, !uses_atlas, None) {
                                    Some((tex, uv)) => {
                                        if tex == self.atlas_tex {
                                            uses_atlas = true;
                                        }
                                        prepared.push(PreparedCmd::Texture {
                                            scissor,
                                            quad,
                                            uv,
                                            tex: TexRef::Id(tex),
                                            alpha: 1.0,
                                            filter: GL_NEAREST,
                                            blend,
                                        });
                                    }
                                    None => {
                                        let idx = fallback_pixmaps.len();
                                        fallback_pixmaps.push(pixmap);
                                        prepared.push(PreparedCmd::Texture {
                                            scissor,
                                            quad,
                                            uv: [0.0, 0.0, 1.0, 1.0],
                                            tex: TexRef::Fallback(idx),
                                            alpha: 1.0,
                                            filter: GL_NEAREST,
                                            blend,
                                        });
                                    }
                                }
                            } else if let Some((pixmap, blend)) = rasterize_step(&step, scale) {
                                let idx = fallback_pixmaps.len();
                                fallback_pixmaps.push(pixmap);
                                prepared.push(PreparedCmd::Texture {
                                    scissor,
                                    quad,
                                    uv: [0.0, 0.0, 1.0, 1.0],
                                    tex: TexRef::Fallback(idx),
                                    alpha: 1.0,
                                    filter: GL_NEAREST,
                                    blend,
                                });
                            }
                        }
                        DrawWhat::Picture {
                            pixmap,
                            at: (left, top),
                            zoom,
                            alpha,
                            src,
                        } => {
                            if alpha <= 0.0 || zoom <= 0.0 {
                                continue;
                            }
                            let Some((tex, uv, sw, sh)) =
                                self.resolve_picture(pixmap, src, !uses_atlas, None)
                            else {
                                continue;
                            };
                            if tex == self.atlas_tex {
                                uses_atlas = true;
                            }
                            let filter = if (zoom - 1.0).abs() >= f32::EPSILON {
                                GL_LINEAR
                            } else {
                                GL_NEAREST
                            };
                            prepared.push(PreparedCmd::Texture {
                                scissor,
                                quad: [left, top, sw * zoom, sh * zoom],
                                uv,
                                tex: TexRef::Id(tex),
                                alpha,
                                filter,
                                blend: GpuBlend::SourceOver,
                            });
                        }
                    }
                }

                self.set_scissor_enabled(true);
                for &rect in rects {
                    let sc = Scissor::from(rect);
                    self.set_scissor(sc);
                    // SAFETY: `target.fbo` is bound and scissor restricts clear to `sc`.
                    unsafe {
                        (self.gl.clear)(GL_COLOR_BUFFER_BIT);
                    }
                    for &cmd in &prepared {
                        match cmd {
                            PreparedCmd::Rounded { scissor, geom } => {
                                if let Some(inter) = scissor.intersect(sc) {
                                    self.queue_rounded(vp, geom, inter);
                                }
                            }
                            PreparedCmd::Texture {
                                scissor,
                                quad,
                                uv,
                                tex,
                                alpha,
                                filter,
                                blend,
                            } => {
                                let Some(inter) = scissor.intersect(sc) else {
                                    continue;
                                };
                                let tex_id = match tex {
                                    TexRef::Id(id) => id,
                                    TexRef::Fallback(idx) => {
                                        self.upload_scratch(&fallback_pixmaps[idx], vp);
                                        self.scratch_tex
                                    }
                                };
                                self.queue_texture(
                                    vp, tex_id, quad, uv, alpha, filter, blend, inter,
                                );
                            }
                        }
                    }
                    self.flush_batch(vp);
                }
                prepared.clear();
                self.prepared_buf = prepared;
            }
        }

        // SAFETY: Submits all queued GL commands so implicit DMA-BUF sync fences attach before commit.
        unsafe {
            (self.gl.flush)();
        }
        Ok(())
    }
}

impl Drop for EglRenderer {
    fn drop(&mut self) {
        let _ = self.make_current();
        let dead = self.textures.clear();
        self.delete_textures(&dead);
        self.is_current.set(false);
        // SAFETY: Releasing GL/EGL resources owned exclusively by `self`.
        unsafe {
            (self.gl.delete_textures)(1, &self.atlas_tex);
            (self.gl.delete_textures)(1, &self.scratch_tex);
            (self.gl.delete_buffers)(1, &self.vbo);
            (self.gl.delete_program)(self.rounded.program);
            (self.gl.delete_program)(self.textured.program);
            (self.egl.make_current)(self.display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
            (self.egl.destroy_context)(self.display, self.context);
            (self.egl.terminate)(self.display);
        }
    }
}
