//! Runtime-loaded EGL and GLES2 types, constants, entry points, and shader helpers.

#![allow(unsafe_code)]

use std::{
    ffi::{c_char, c_int, c_uint, c_void, CStr, CString},
    ptr,
};

use libloading::Library;

pub(super) type EglDisplay = *mut c_void;
pub(super) type EglContext = *mut c_void;
pub(super) type EglSurface = *mut c_void;
pub(super) type EglConfig = *mut c_void;
pub(super) type EglImage = *mut c_void;

pub(super) type GLenum = c_uint;
pub(super) type GLint = c_int;
pub(super) type GLuint = c_uint;
pub(super) type GLsizei = c_int;
pub(super) type GLsizeiptr = isize;
pub(super) type GLbitfield = c_uint;
pub(super) type GLboolean = u8;
pub(super) type GLfloat = f32;

pub(super) const EGL_NO_DISPLAY: EglDisplay = ptr::null_mut();
pub(super) const EGL_NO_CONTEXT: EglContext = ptr::null_mut();
pub(super) const EGL_NO_SURFACE: EglSurface = ptr::null_mut();
pub(super) const EGL_NO_IMAGE_KHR: EglImage = ptr::null_mut();
pub(super) const EGL_NO_CONFIG_KHR: EglConfig = ptr::null_mut();

pub(super) const EGL_TRUE: c_uint = 1;
pub(super) const EGL_NONE: c_int = 0x3038;
pub(super) const EGL_RED_SIZE: c_int = 0x3024;
pub(super) const EGL_GREEN_SIZE: c_int = 0x3023;
pub(super) const EGL_BLUE_SIZE: c_int = 0x3022;
pub(super) const EGL_ALPHA_SIZE: c_int = 0x3021;
pub(super) const EGL_SURFACE_TYPE: c_int = 0x3033;
pub(super) const EGL_RENDERABLE_TYPE: c_int = 0x3040;
pub(super) const EGL_OPENGL_ES2_BIT: c_int = 0x0004;
pub(super) const EGL_OPENGL_ES_API: c_uint = 0x30A0;
pub(super) const EGL_CONTEXT_CLIENT_VERSION: c_int = 0x3098;
pub(super) const EGL_EXTENSIONS: c_int = 0x3055;
pub(super) const EGL_PLATFORM_GBM_KHR: c_uint = 0x31D7;

pub(super) const EGL_LINUX_DMA_BUF_EXT: c_uint = 0x3270;
pub(super) const EGL_WIDTH: c_int = 0x3057;
pub(super) const EGL_HEIGHT: c_int = 0x3056;
pub(super) const EGL_LINUX_DRM_FOURCC_EXT: c_int = 0x3271;

pub(super) const PLANE_ATTRS: [(c_int, c_int, c_int, c_int, c_int); 4] = [
    (0x3272, 0x3273, 0x3274, 0x3443, 0x3444),
    (0x3275, 0x3276, 0x3277, 0x3445, 0x3446),
    (0x3278, 0x3279, 0x327A, 0x3447, 0x3448),
    (0x3440, 0x3441, 0x3442, 0x3449, 0x344A),
];

pub(super) const DRM_FORMAT_MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

pub(super) const GL_FALSE: GLboolean = 0;
pub(super) const GL_COLOR_BUFFER_BIT: GLbitfield = 0x4000;
pub(super) const GL_BLEND: GLenum = 0x0BE2;
pub(super) const GL_SCISSOR_TEST: GLenum = 0x0C11;
pub(super) const GL_ZERO: GLenum = 0;
pub(super) const GL_ONE: GLenum = 1;
pub(super) const GL_ONE_MINUS_SRC_ALPHA: GLenum = 0x0303;
pub(super) const GL_TEXTURE_2D: GLenum = 0x0DE1;
pub(super) const GL_TEXTURE0: GLenum = 0x84C0;
pub(super) const GL_TEXTURE_MAG_FILTER: GLenum = 0x2800;
pub(super) const GL_TEXTURE_MIN_FILTER: GLenum = 0x2801;
pub(super) const GL_TEXTURE_WRAP_S: GLenum = 0x2802;
pub(super) const GL_TEXTURE_WRAP_T: GLenum = 0x2803;
pub(super) const GL_NEAREST: GLint = 0x2600;
pub(super) const GL_LINEAR: GLint = 0x2601;
pub(super) const GL_CLAMP_TO_EDGE: GLint = 0x812F;
pub(super) const GL_RGBA: GLenum = 0x1908;
pub(super) const GL_UNSIGNED_BYTE: GLenum = 0x1401;
pub(super) const GL_UNPACK_ALIGNMENT: GLenum = 0x0CF5;
pub(super) const GL_ARRAY_BUFFER: GLenum = 0x8892;
pub(super) const GL_STREAM_DRAW: GLenum = 0x88E0;
pub(super) const GL_FRAMEBUFFER: GLenum = 0x8D40;
pub(super) const GL_COLOR_ATTACHMENT0: GLenum = 0x8CE0;
pub(super) const GL_FRAMEBUFFER_COMPLETE: GLenum = 0x8CD5;
pub(super) const GL_VERTEX_SHADER: GLenum = 0x8B31;
pub(super) const GL_FRAGMENT_SHADER: GLenum = 0x8B30;
pub(super) const GL_COMPILE_STATUS: GLenum = 0x8B81;
pub(super) const GL_LINK_STATUS: GLenum = 0x8B82;
pub(super) const GL_FLOAT: GLenum = 0x1406;
pub(super) const GL_TRIANGLES: GLenum = 0x0004;
pub(super) const GL_EXTENSIONS: GLenum = 0x1F03;

pub(super) struct EglFns {
    pub(super) _lib: Library,
    pub(super) get_proc_address: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    pub(super) get_display: unsafe extern "C" fn(*mut c_void) -> EglDisplay,
    pub(super) initialize: unsafe extern "C" fn(EglDisplay, *mut c_int, *mut c_int) -> c_uint,
    pub(super) terminate: unsafe extern "C" fn(EglDisplay) -> c_uint,
    pub(super) query_string: unsafe extern "C" fn(EglDisplay, c_int) -> *const c_char,
    pub(super) bind_api: unsafe extern "C" fn(c_uint) -> c_uint,
    pub(super) choose_config:
        unsafe extern "C" fn(EglDisplay, *const c_int, *mut EglConfig, c_int, *mut c_int) -> c_uint,
    pub(super) create_context:
        unsafe extern "C" fn(EglDisplay, EglConfig, EglContext, *const c_int) -> EglContext,
    pub(super) destroy_context: unsafe extern "C" fn(EglDisplay, EglContext) -> c_uint,
    pub(super) make_current:
        unsafe extern "C" fn(EglDisplay, EglSurface, EglSurface, EglContext) -> c_uint,
    pub(super) get_platform_display_ext:
        Option<unsafe extern "C" fn(c_uint, *mut c_void, *const c_int) -> EglDisplay>,
    pub(super) create_image_khr:
        unsafe extern "C" fn(EglDisplay, EglContext, c_uint, *mut c_void, *const c_int) -> EglImage,
    pub(super) destroy_image_khr: unsafe extern "C" fn(EglDisplay, EglImage) -> c_uint,
}

impl EglFns {
    pub(super) fn load() -> Result<Self, String> {
        let egl_lib = load_lib(&["libEGL.so.1", "libEGL.so"])?;
        let get_proc_address = load_sym(&egl_lib, b"eglGetProcAddress\0")?;
        let create_image_khr = egl_proc(get_proc_address, b"eglCreateImageKHR\0")
            .ok_or("missing eglCreateImageKHR")?;
        let destroy_image_khr = egl_proc(get_proc_address, b"eglDestroyImageKHR\0")
            .ok_or("missing eglDestroyImageKHR")?;
        let get_platform_display_ext = egl_proc(get_proc_address, b"eglGetPlatformDisplayEXT\0");
        Ok(Self {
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
        })
    }
}

pub(super) struct GlFns {
    pub(super) _lib: Library,
    pub(super) get_string: unsafe extern "C" fn(GLenum) -> *const u8,
    pub(super) viewport: unsafe extern "C" fn(GLint, GLint, GLsizei, GLsizei),
    pub(super) scissor: unsafe extern "C" fn(GLint, GLint, GLsizei, GLsizei),
    pub(super) enable: unsafe extern "C" fn(GLenum),
    pub(super) disable: unsafe extern "C" fn(GLenum),
    pub(super) blend_func: unsafe extern "C" fn(GLenum, GLenum),
    pub(super) clear_color: unsafe extern "C" fn(GLfloat, GLfloat, GLfloat, GLfloat),
    pub(super) clear: unsafe extern "C" fn(GLbitfield),
    pub(super) flush: unsafe extern "C" fn(),
    pub(super) pixel_storei: unsafe extern "C" fn(GLenum, GLint),
    pub(super) gen_textures: unsafe extern "C" fn(GLsizei, *mut GLuint),
    pub(super) delete_textures: unsafe extern "C" fn(GLsizei, *const GLuint),
    pub(super) bind_texture: unsafe extern "C" fn(GLenum, GLuint),
    pub(super) active_texture: unsafe extern "C" fn(GLenum),
    pub(super) tex_parameteri: unsafe extern "C" fn(GLenum, GLenum, GLint),
    pub(super) tex_image_2d: unsafe extern "C" fn(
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
    pub(super) tex_sub_image_2d: unsafe extern "C" fn(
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
    pub(super) gen_buffers: unsafe extern "C" fn(GLsizei, *mut GLuint),
    pub(super) delete_buffers: unsafe extern "C" fn(GLsizei, *const GLuint),
    pub(super) bind_buffer: unsafe extern "C" fn(GLenum, GLuint),
    pub(super) buffer_data: unsafe extern "C" fn(GLenum, GLsizeiptr, *const c_void, GLenum),
    pub(super) gen_framebuffers: unsafe extern "C" fn(GLsizei, *mut GLuint),
    pub(super) delete_framebuffers: unsafe extern "C" fn(GLsizei, *const GLuint),
    pub(super) bind_framebuffer: unsafe extern "C" fn(GLenum, GLuint),
    pub(super) framebuffer_texture_2d: unsafe extern "C" fn(GLenum, GLenum, GLenum, GLuint, GLint),
    pub(super) check_framebuffer_status: unsafe extern "C" fn(GLenum) -> GLenum,
    pub(super) create_shader: unsafe extern "C" fn(GLenum) -> GLuint,
    pub(super) shader_source:
        unsafe extern "C" fn(GLuint, GLsizei, *const *const c_char, *const GLint),
    pub(super) compile_shader: unsafe extern "C" fn(GLuint),
    pub(super) get_shaderiv: unsafe extern "C" fn(GLuint, GLenum, *mut GLint),
    pub(super) delete_shader: unsafe extern "C" fn(GLuint),
    pub(super) create_program: unsafe extern "C" fn() -> GLuint,
    pub(super) attach_shader: unsafe extern "C" fn(GLuint, GLuint),
    pub(super) bind_attrib_location: unsafe extern "C" fn(GLuint, GLuint, *const c_char),
    pub(super) link_program: unsafe extern "C" fn(GLuint),
    pub(super) get_programiv: unsafe extern "C" fn(GLuint, GLenum, *mut GLint),
    pub(super) use_program: unsafe extern "C" fn(GLuint),
    pub(super) delete_program: unsafe extern "C" fn(GLuint),
    pub(super) get_uniform_location: unsafe extern "C" fn(GLuint, *const c_char) -> GLint,
    pub(super) uniform1i: unsafe extern "C" fn(GLint, GLint),
    pub(super) uniform2f: unsafe extern "C" fn(GLint, GLfloat, GLfloat),
    pub(super) enable_vertex_attrib_array: unsafe extern "C" fn(GLuint),
    pub(super) disable_vertex_attrib_array: unsafe extern "C" fn(GLuint),
    pub(super) vertex_attrib_pointer:
        unsafe extern "C" fn(GLuint, GLint, GLenum, GLboolean, GLsizei, *const c_void),
    pub(super) draw_arrays: unsafe extern "C" fn(GLenum, GLint, GLsizei),
    pub(super) image_target_texture_2d_oes: unsafe extern "C" fn(GLenum, EglImage),
}

impl GlFns {
    pub(super) fn load(egl: &EglFns) -> Result<Self, String> {
        let gl_lib = load_lib(&["libGLESv2.so.2", "libGLESv2.so"])?;
        let image_target_texture_2d_oes =
            egl_proc(egl.get_proc_address, b"glEGLImageTargetTexture2DOES\0")
                .ok_or("missing glEGLImageTargetTexture2DOES")?;
        Ok(Self {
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
    }
}

pub(super) fn load_lib(names: &[&str]) -> Result<Library, String> {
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

pub(super) fn load_sym<T: Copy>(lib: &Library, name: &[u8]) -> Result<T, String> {
    // SAFETY: Caller specifies the exact C ABI function pointer type for the named EGL/GL symbol.
    let sym = unsafe { lib.get::<T>(name) }
        .map_err(|err| format!("{}: {err}", String::from_utf8_lossy(name)))?;
    Ok(*sym)
}

pub(super) fn egl_proc<T: Copy>(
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

pub(super) fn has_ext(exts: &str, wanted: &str) -> bool {
    exts.split_whitespace().any(|ext| ext == wanted)
}

pub(super) fn egl_extensions(egl: &EglFns, display: EglDisplay) -> String {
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

pub(super) fn compile_shader(gl: &GlFns, kind: GLenum, src: &str) -> Result<GLuint, String> {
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

pub(super) fn link_program(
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

pub(super) fn uniform_loc(gl: &GlFns, program: GLuint, name: &str) -> Result<GLint, String> {
    let cname = CString::new(name).map_err(|err| err.to_string())?;
    // SAFETY: `program` is a linked program on the current EGL context and `cname` is NUL-terminated.
    Ok(unsafe { (gl.get_uniform_location)(program, cname.as_ptr()) })
}
