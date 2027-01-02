//! Batched GLES2 shaders for rounded rectangles and premultiplied BGRA textured quads.
//!
//! Wayland DMA-BUF buffers use row 0 as the top edge (`y = 0`). Rendering to an FBO with
//! `ndc.y = (py / h) * 2.0 - 1.0` maps top-left surface coordinates directly to FBO rows
//! without flipping Y, so `glScissor`, `gl_FragCoord`, texture `v`, and SDF corners align.
//!
//! Quads are clipped to their `Scissor` on the CPU before emitting 6 vertices (`GL_TRIANGLES`),
//! so batches never need to flush on clip changes and fragment shaders avoid `discard`.

use super::commands::Scissor;

/// Floats per vertex in the batched rounded-rect vertex buffer (`a_pos`, `a_local`, `a_half`, `a_radii`, `a_color`, `a_border`).
pub const ROUNDED_FLOATS: usize = 15;

/// Floats per vertex in the batched textured-quad vertex buffer (`a_pos`, `a_uv`, `a_alpha`).
pub const TEX_FLOATS: usize = 5;

/// Batched vertex shader for SDF rounded rectangles (6 attributes, GLES2-compatible).
pub const ROUNDED_VERT: &str = r#"
attribute vec2 a_pos;
attribute vec2 a_local;
attribute vec2 a_half;
attribute vec4 a_radii;
attribute vec4 a_color;
attribute float a_border;
uniform vec2 u_viewport;
varying vec2 v_local;
varying vec2 v_half;
varying vec4 v_radii;
varying vec4 v_color;
varying float v_border;

void main() {
    v_local = a_local;
    v_half = a_half;
    v_radii = a_radii;
    v_color = a_color;
    v_border = a_border;
    vec2 ndc = (a_pos / u_viewport) * 2.0 - vec2(1.0);
    gl_Position = vec4(ndc, 0.0, 1.0);
}
"#;

/// Signed-distance-field shader for rounded rectangles with independent `[tl, tr, br, bl]` radii.
///
/// Expects `v_color` as premultiplied true RGBA (already swizzled from tapui's BGRA `Ink`).
/// When `v_border > 0.0`, draws a centered outline of that physical-pixel width.
pub const ROUNDED_FRAG: &str = r#"
precision mediump float;
varying vec2 v_local;
varying vec2 v_half;
varying vec4 v_radii;
varying vec4 v_color;
varying float v_border;

void main() {
    float r = v_local.y < 0.0
        ? (v_local.x < 0.0 ? v_radii.x : v_radii.y)
        : (v_local.x < 0.0 ? v_radii.w : v_radii.z);
    vec2 q = abs(v_local) - v_half + vec2(r);
    float d = min(max(q.x, q.y), 0.0) + length(max(q, vec2(0.0))) - r;
    float edge = v_border > 0.0 ? abs(d) - v_border * 0.5 : d;
    float cov = clamp(0.5 - edge, 0.0, 1.0);
    gl_FragColor = v_color * cov;
}
"#;

/// Batched vertex shader for textured quads (3 attributes, GLES2-compatible).
pub const TEX_VERT: &str = r#"
attribute vec2 a_pos;
attribute vec2 a_uv;
attribute float a_alpha;
uniform vec2 u_viewport;
varying vec2 v_uv;
varying float v_alpha;

void main() {
    v_uv = a_uv;
    v_alpha = a_alpha;
    vec2 ndc = (a_pos / u_viewport) * 2.0 - vec2(1.0);
    gl_Position = vec4(ndc, 0.0, 1.0);
}
"#;

/// Textured quad shader for premultiplied BGRA `Pixmap` uploads read via `GL_RGBA`.
///
/// Swizzles `.bgra` back to true RGBA so output matches `DRM_FORMAT_ARGB8888`.
pub const TEX_FRAG: &str = r#"
precision mediump float;
varying vec2 v_uv;
varying float v_alpha;
uniform sampler2D u_tex;

void main() {
    vec4 c = texture2D(u_tex, v_uv);
    gl_FragColor = vec4(c.b, c.g, c.r, c.a) * v_alpha;
}
"#;

/// Clip `quad` against `scissor` and append 6 vertices (`GL_TRIANGLES`) for a rounded rect.
/// Returns `false` if clipped away or degenerate.
#[allow(clippy::too_many_arguments)]
pub fn push_rounded_quad(
    out: &mut Vec<f32>,
    quad: [f32; 4],
    half: [f32; 2],
    radii: [f32; 4],
    color: [f32; 4],
    border: f32,
    scissor: Scissor,
) -> bool {
    let (qx0, qy0, qw, qh) = (quad[0], quad[1], quad[2], quad[3]);
    if qw <= 0.0 || qh <= 0.0 {
        return false;
    }
    let x0 = qx0.max(scissor.x as f32);
    let y0 = qy0.max(scissor.y as f32);
    let x1 = (qx0 + qw).min(scissor.x.saturating_add(scissor.w) as f32);
    let y1 = (qy0 + qh).min(scissor.y.saturating_add(scissor.h) as f32);
    if x0 >= x1 || y0 >= y1 {
        return false;
    }
    // Use the quad center so padded stroked quads stay centered on `half`.
    let cx = qx0 + qw * 0.5;
    let cy = qy0 + qh * 0.5;
    let corners = [(x0, y0), (x1, y0), (x0, y1), (x0, y1), (x1, y0), (x1, y1)];
    out.reserve(6 * ROUNDED_FLOATS);
    for (x, y) in corners {
        out.extend_from_slice(&[
            x,
            y,
            x - cx,
            y - cy,
            half[0],
            half[1],
            radii[0],
            radii[1],
            radii[2],
            radii[3],
            color[0],
            color[1],
            color[2],
            color[3],
            border,
        ]);
    }
    true
}

/// Clip `quad` against `scissor` and append 6 vertices (`GL_TRIANGLES`) for a textured quad.
/// Returns `false` if clipped away or degenerate.
pub fn push_texture_quad(
    out: &mut Vec<f32>,
    quad: [f32; 4],
    uv: [f32; 4],
    alpha: f32,
    scissor: Scissor,
) -> bool {
    let (qx0, qy0, qw, qh) = (quad[0], quad[1], quad[2], quad[3]);
    if qw <= 0.0 || qh <= 0.0 {
        return false;
    }
    let x0 = qx0.max(scissor.x as f32);
    let y0 = qy0.max(scissor.y as f32);
    let x1 = (qx0 + qw).min(scissor.x.saturating_add(scissor.w) as f32);
    let y1 = (qy0 + qh).min(scissor.y.saturating_add(scissor.h) as f32);
    if x0 >= x1 || y0 >= y1 {
        return false;
    }
    let u_at = |x: f32| uv[0] + ((x - qx0) / qw) * uv[2];
    let v_at = |y: f32| uv[1] + ((y - qy0) / qh) * uv[3];
    let (u0, v0, u1, v1) = (u_at(x0), v_at(y0), u_at(x1), v_at(y1));
    let corners = [
        (x0, y0, u0, v0),
        (x1, y0, u1, v0),
        (x0, y1, u0, v1),
        (x0, y1, u0, v1),
        (x1, y0, u1, v0),
        (x1, y1, u1, v1),
    ];
    out.reserve(6 * TEX_FLOATS);
    for (x, y, u, v) in corners {
        out.extend_from_slice(&[x, y, u, v, alpha]);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_batch_emits_six_clipped_vertices_with_adjusted_local_coords() {
        let mut verts = Vec::new();
        let scissor = Scissor {
            x: 20,
            y: 30,
            w: 30,
            h: 20,
        };
        assert!(push_rounded_quad(
            &mut verts,
            [10.0, 20.0, 60.0, 40.0],
            [30.0, 20.0],
            [8.0, 6.0, 4.0, 2.0],
            [0.5, 0.25, 0.1, 0.5],
            0.0,
            scissor,
        ));
        assert_eq!(verts.len(), 6 * ROUNDED_FLOATS);
        // Center is (10 + 30, 20 + 20) = (40, 40). Clipped box is [20..50, 30..50].
        // First vertex is (20, 30) -> local (-20, -10).
        assert_eq!(&verts[0..4], &[20.0, 30.0, -20.0, -10.0]);
        assert_eq!(&verts[4..6], &[30.0, 20.0]);
        assert_eq!(&verts[6..10], &[8.0, 6.0, 4.0, 2.0]);
        assert_eq!(&verts[10..15], &[0.5, 0.25, 0.1, 0.5, 0.0]);
        // Last vertex is (50, 50) -> local (10, 10).
        let last = 5 * ROUNDED_FLOATS;
        assert_eq!(&verts[last..last + 4], &[50.0, 50.0, 10.0, 10.0]);

        // Padded stroked quad keeps center on `half`, not `quad` origin + `half`.
        verts.clear();
        let full = Scissor {
            x: 0,
            y: 0,
            w: 100,
            h: 100,
        };
        assert!(push_rounded_quad(
            &mut verts,
            [7.0, 17.0, 46.0, 26.0],
            [20.0, 10.0],
            [4.0; 4],
            [1.0; 4],
            4.0,
            full,
        ));
        assert_eq!(verts.len(), 6 * ROUNDED_FLOATS);
        assert_eq!(&verts[0..4], &[7.0, 17.0, -23.0, -13.0]);
        assert_eq!(verts[14], 4.0);

        // Completely clipped-out quad emits nothing.
        verts.clear();
        assert!(!push_rounded_quad(
            &mut verts,
            [0.0, 0.0, 10.0, 10.0],
            [5.0, 5.0],
            [0.0; 4],
            [1.0; 4],
            0.0,
            scissor,
        ));
        assert!(verts.is_empty());
    }

    #[test]
    fn texture_batch_emits_six_vertices_with_clipped_uv_and_alpha() {
        let mut verts = Vec::new();
        let scissor = Scissor {
            x: 20,
            y: 15,
            w: 20,
            h: 10,
        };
        assert!(push_texture_quad(
            &mut verts,
            [10.0, 10.0, 40.0, 20.0],
            [0.0, 0.0, 1.0, 1.0],
            0.75,
            scissor,
        ));
        assert_eq!(verts.len(), 6 * TEX_FLOATS);
        // Clipped x=[20..40] => u=[0.25..0.75], y=[15..25] => v=[0.25..0.75].
        assert_eq!(&verts[0..5], &[20.0, 15.0, 0.25, 0.25, 0.75]);
        let last = 5 * TEX_FLOATS;
        assert_eq!(&verts[last..last + 5], &[40.0, 25.0, 0.75, 0.75, 0.75]);
    }
}
