//! Minimal GLES2 shaders for rounded rectangles and premultiplied BGRA textured quads.
//!
//! Wayland DMA-BUF buffers use row 0 as the top edge (`y = 0`). Rendering to an FBO with
//! `ndc.y = (py / h) * 2.0 - 1.0` maps top-left surface coordinates directly to FBO rows
//! without flipping Y, so `glScissor`, `gl_FragCoord`, texture `v`, and SDF corners align.

/// Shared vertex shader converting top-left pixel coordinates `[0..w, 0..h]` to FBO NDC.
pub const RECT_VERT: &str = r#"
attribute vec2 a_unit;
uniform vec2 u_viewport;
uniform vec4 u_rect;
uniform vec4 u_uv;
varying vec2 v_pos;
varying vec2 v_uv;

void main() {
    vec2 px = u_rect.xy + a_unit * u_rect.zw;
    v_pos = (a_unit - vec2(0.5)) * u_rect.zw;
    v_uv = u_uv.xy + a_unit * u_uv.zw;
    vec2 ndc = (px / u_viewport) * 2.0 - vec2(1.0);
    gl_Position = vec4(ndc, 0.0, 1.0);
}
"#;

/// Signed-distance-field shader for rounded rectangles with independent `[tl, tr, br, bl]` radii.
///
/// Expects `u_color` as premultiplied true RGBA (already swizzled from tapui's BGRA `Ink`).
pub const ROUNDED_FRAG: &str = r#"
precision mediump float;
varying vec2 v_pos;
uniform vec2 u_half;
uniform vec4 u_radii;
uniform vec4 u_color;

void main() {
    float r = v_pos.y < 0.0
        ? (v_pos.x < 0.0 ? u_radii.x : u_radii.y)
        : (v_pos.x < 0.0 ? u_radii.w : u_radii.z);
    vec2 q = abs(v_pos) - u_half + vec2(r);
    float d = min(max(q.x, q.y), 0.0) + length(max(q, vec2(0.0))) - r;
    float cov = clamp(0.5 - d, 0.0, 1.0);
    gl_FragColor = u_color * cov;
}
"#;

/// Textured quad shader for premultiplied BGRA `Pixmap` uploads read via `GL_RGBA`.
///
/// Swizzles `.bgra` back to true RGBA so output matches `DRM_FORMAT_ARGB8888`.
pub const TEX_FRAG: &str = r#"
precision mediump float;
varying vec2 v_uv;
uniform sampler2D u_tex;
uniform float u_alpha;

void main() {
    vec4 c = texture2D(u_tex, v_uv);
    gl_FragColor = vec4(c.b, c.g, c.r, c.a) * u_alpha;
}
"#;
