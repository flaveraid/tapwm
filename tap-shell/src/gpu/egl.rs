//! Minimal runtime-loaded EGL + GLES2 layer via `libloading` for DMA-BUF FBO rendering.

#![allow(unsafe_code)]

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::{c_int, c_void, CStr},
    os::fd::AsRawFd,
    ptr,
};

use tapdraw::tiny_skia::{BlendMode, Pixmap};

use super::{
    atlas::{TexLoc, TextureIndex, ATLAS_SIZE},
    commands::{path_fingerprint, rasterize_step, step_to_rounded, GpuBlend, RoundedQuad, Scissor},
    dmabuf::ARGB8888_FOURCC,
    gl_api::{
        egl_extensions, has_ext, link_program, uniform_loc, EglConfig, EglContext, EglDisplay,
        EglFns, EglImage, GLint, GLsizei, GLsizeiptr, GLuint, GlFns, DRM_FORMAT_MOD_INVALID,
        EGL_ALPHA_SIZE, EGL_BLUE_SIZE, EGL_CONTEXT_CLIENT_VERSION, EGL_GREEN_SIZE, EGL_HEIGHT,
        EGL_LINUX_DMA_BUF_EXT, EGL_LINUX_DRM_FOURCC_EXT, EGL_NONE, EGL_NO_CONFIG_KHR,
        EGL_NO_CONTEXT, EGL_NO_DISPLAY, EGL_NO_IMAGE_KHR, EGL_NO_SURFACE, EGL_OPENGL_ES2_BIT,
        EGL_OPENGL_ES_API, EGL_PLATFORM_GBM_KHR, EGL_RED_SIZE, EGL_RENDERABLE_TYPE,
        EGL_SURFACE_TYPE, EGL_TRUE, EGL_WIDTH, GL_ARRAY_BUFFER, GL_BLEND, GL_CLAMP_TO_EDGE,
        GL_COLOR_ATTACHMENT0, GL_COLOR_BUFFER_BIT, GL_EXTENSIONS, GL_FALSE, GL_FLOAT,
        GL_FRAMEBUFFER, GL_FRAMEBUFFER_COMPLETE, GL_LINEAR, GL_NEAREST, GL_ONE,
        GL_ONE_MINUS_SRC_ALPHA, GL_RGBA, GL_SCISSOR_TEST, GL_STREAM_DRAW, GL_TEXTURE0,
        GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_TEXTURE_MIN_FILTER, GL_TEXTURE_WRAP_S,
        GL_TEXTURE_WRAP_T, GL_TRIANGLES, GL_UNPACK_ALIGNMENT, GL_UNSIGNED_BYTE, GL_ZERO,
        PLANE_ATTRS,
    },
    shaders::{
        push_rounded_quad, push_texture_quad, ROUNDED_FLOATS, ROUNDED_FRAG, ROUNDED_VERT,
        TEX_FLOATS, TEX_FRAG, TEX_VERT,
    },
    RedrawPlan,
};
use crate::draw::{Damage, DrawStep, DrawWhat};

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
pub(super) struct GlState {
    bound_fbo: GLuint,
    viewport: Option<(u32, u32)>,
    program: GLuint,
    blend: Option<GpuBlend>,
    scissor_enabled: Option<bool>,
    scissor: Option<Scissor>,
    pub(super) bound_tex: GLuint,
    active_unit_zero: bool,
    bound_vbo: GLuint,
    rounded_viewport: Option<(f32, f32)>,
    tex_viewport: Option<(f32, f32)>,
    tex_sampler_bound: bool,
    pub(super) tex_filters: HashMap<GLuint, GLint>,
    enabled_attribs: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BatchKind {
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
    pub(super) gl: GlFns,
    display: EglDisplay,
    context: EglContext,
    is_current: Cell<bool>,
    pub(super) state: RefCell<GlState>,
    has_import_modifiers: bool,
    vbo: GLuint,
    rounded: RoundedProgram,
    textured: TexProgram,
    pub(super) atlas_tex: GLuint,
    pub(super) textures: TextureIndex,
    pub(super) scratch_tex: GLuint,
    pub(super) batch: BatchKind,
    rounded_verts: Vec<f32>,
    tex_verts: Vec<f32>,
    prepared_buf: Vec<PreparedCmd>,
}

fn choose_egl_config(
    egl: &EglFns,
    display: EglDisplay,
    dpy_exts: &str,
) -> Result<EglConfig, String> {
    if has_ext(dpy_exts, "EGL_KHR_no_config_context") {
        return Ok(EGL_NO_CONFIG_KHR);
    }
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
    let ok = unsafe { (egl.choose_config)(display, attrs.as_ptr(), &mut chosen, 1, &mut count) };
    if ok != EGL_TRUE || count == 0 {
        // SAFETY: Fallback attribute array is EGL_NONE-terminated and `chosen` holds 1 entry.
        let ok = unsafe {
            (egl.choose_config)(display, fallback_attrs.as_ptr(), &mut chosen, 1, &mut count)
        };
        if ok != EGL_TRUE || count == 0 {
            return Err("eglChooseConfig failed".into());
        }
    }
    Ok(chosen)
}

fn create_programs(gl: &GlFns) -> Result<(RoundedProgram, TexProgram), String> {
    let rounded_prog = link_program(
        gl,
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
        u_viewport: uniform_loc(gl, rounded_prog, "u_viewport")?,
    };
    let tex_prog = link_program(
        gl,
        TEX_VERT,
        TEX_FRAG,
        &[(0, "a_pos"), (1, "a_uv"), (2, "a_alpha")],
    )?;
    let textured = TexProgram {
        program: tex_prog,
        u_viewport: uniform_loc(gl, tex_prog, "u_viewport")?,
        u_tex: uniform_loc(gl, tex_prog, "u_tex")?,
    };
    Ok((rounded, textured))
}

fn create_initial_buffers(gl: &GlFns) -> (GLuint, GLuint, GLuint) {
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
    (vbo, atlas_tex, scratch_tex)
}

impl EglRenderer {
    /// Initialize EGL + GLES2 on a raw `gbm_device` pointer.
    pub fn new(gbm_device_ptr: *mut c_void) -> Result<Self, String> {
        let egl = EglFns::load()?;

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
        let init_err = |msg: String| {
            // SAFETY: Terminating the initialized display before returning error.
            unsafe { (egl.terminate)(display) };
            Err(msg)
        };
        if !has_ext(&dpy_exts, "EGL_KHR_surfaceless_context") {
            return init_err("missing EGL_KHR_surfaceless_context".into());
        }
        if !has_ext(&dpy_exts, "EGL_EXT_image_dma_buf_import") {
            return init_err("missing EGL_EXT_image_dma_buf_import".into());
        }
        let has_import_modifiers = has_ext(&dpy_exts, "EGL_EXT_image_dma_buf_import_modifiers");

        // SAFETY: Valid initialized EGL display requesting OpenGL ES 2.0 context.
        if unsafe { (egl.bind_api)(EGL_OPENGL_ES_API) } != EGL_TRUE {
            return init_err("eglBindAPI(GLES) failed".into());
        }
        let config = match choose_egl_config(&egl, display, &dpy_exts) {
            Ok(config) => config,
            Err(err) => return init_err(err),
        };
        let ctx_attrs = [EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE];
        // SAFETY: `display` is initialized, `config` is valid or `EGL_NO_CONFIG_KHR`.
        let context =
            unsafe { (egl.create_context)(display, config, EGL_NO_CONTEXT, ctx_attrs.as_ptr()) };
        if context == EGL_NO_CONTEXT {
            return init_err("eglCreateContext(GLES2) failed".into());
        }
        // SAFETY: Making the newly created surfaceless context current.
        if unsafe { (egl.make_current)(display, EGL_NO_SURFACE, EGL_NO_SURFACE, context) }
            != EGL_TRUE
        {
            // SAFETY: Destroying context and display created above before returning error.
            unsafe {
                (egl.destroy_context)(display, context);
                (egl.terminate)(display);
            }
            return Err("eglMakeCurrent failed".into());
        }

        let tear_down = |err: String| {
            // SAFETY: Detaching and releasing the context and display created above.
            unsafe {
                (egl.make_current)(display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
                (egl.destroy_context)(display, context);
                (egl.terminate)(display);
            }
            Err(err)
        };
        let gl = match GlFns::load(&egl) {
            Ok(gl) => gl,
            Err(err) => return tear_down(err),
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
            return tear_down("missing GL_OES_EGL_image".into());
        }

        let (rounded, textured) = create_programs(&gl)?;
        let (vbo, atlas_tex, scratch_tex) = create_initial_buffers(&gl);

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

    pub(super) fn flush_batch(&mut self, (vw, vh): (f32, f32)) {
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

    fn render_partial_multi<'a>(
        &mut self,
        rects: &[Damage],
        scale: u32,
        vp: (f32, f32),
        steps: impl Iterator<Item = DrawStep<'a>>,
    ) {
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
                                TexLoc::Standalone { tex, .. } => (tex, [0.0, 0.0, 1.0, 1.0]),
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
                        self.queue_texture(vp, tex_id, quad, uv, alpha, filter, blend, inter);
                    }
                }
            }
            self.flush_batch(vp);
        }
        prepared.clear();
        self.prepared_buf = prepared;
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
            RedrawPlan::Partial(rects) => self.render_partial_multi(rects, scale, vp, steps),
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
