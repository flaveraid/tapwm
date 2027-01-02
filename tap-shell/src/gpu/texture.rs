//! Atlas, scratch, and standalone GL texture upload and cache helpers for [`EglRenderer`].

#![allow(unsafe_code)]

use std::rc::Rc;

use tapdraw::tiny_skia::Pixmap;

use super::{
    atlas::{AtlasSlot, TexLoc, MAX_ATLAS_SPRITE},
    commands::picture_crop,
    egl::{BatchKind, EglRenderer},
    gl_api::{
        GLint, GLsizei, GLuint, GL_CLAMP_TO_EDGE, GL_NEAREST, GL_RGBA, GL_TEXTURE_2D,
        GL_TEXTURE_MAG_FILTER, GL_TEXTURE_MIN_FILTER, GL_TEXTURE_WRAP_S, GL_TEXTURE_WRAP_T,
        GL_UNSIGNED_BYTE,
    },
};

impl EglRenderer {
    pub(super) fn delete_textures(&self, ids: &[GLuint]) {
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

    pub(super) fn bind_texture(&self, tex: GLuint) {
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

    pub(super) fn set_texture_filter(&self, tex: GLuint, filter: GLint) {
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

    pub(super) fn zero_atlas(&self) {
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

    pub(super) fn upload_scratch(&mut self, pixmap: &Pixmap, viewport: (f32, f32)) {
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

    pub(super) fn upload_path_cached(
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

    pub(super) fn resolve_picture(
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
}
