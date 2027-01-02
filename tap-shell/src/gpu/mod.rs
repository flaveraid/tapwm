//! Optional GLES2 + EGL + GBM + `zwp_linux_dmabuf_v1` rendering backend for `tap-shell`.

mod atlas;
mod commands;
pub mod dmabuf;
mod egl;
mod gl_api;
mod shaders;
mod texture;

use std::{
    cell::RefCell,
    fs::{File, OpenOptions},
    os::fd::AsFd,
    rc::{Rc, Weak},
};

use drm_fourcc::{DrmFourcc, DrmModifier};
use gbm::{AsRaw, BufferObject, BufferObjectFlags, Device as GbmDevice};
use tapdraw::wayland::MOST_BUFFERS;
use wayland_client::{protocol::wl_buffer::WlBuffer, Dispatch, QueueHandle};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::{Flags as ParamsFlags, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};

use self::{
    dmabuf::{find_render_node, DmabufFeedback, ARGB8888_FOURCC},
    egl::{DmaPlane, EglRenderer, GpuTarget},
};
use crate::draw::{Damage, DrawStep};

const BACKEND_ENV: &str = "TAP_SHELL_BACKEND";
const MAX_DAMAGE_RECTS: usize = 8;
const BAND_GAP_X: u32 = 32;
const BAND_GAP_Y: u32 = 8;

/// Coalesce dirty rectangles for `wl_surface.damage_buffer` and GPU stale tracking.
///
/// Reuses `tapdraw::wayland::join_rects` first so sparse edits stay tight. When more than
/// `MAX_DAMAGE_RECTS` remain, merges nearby rectangles in overlapping vertical bands so a full
/// icon grid collapses from ~60 rects to roughly one rect per row.
pub(crate) fn coalesce_damage(rects: &[Damage]) -> Vec<Damage> {
    if rects.is_empty() {
        return Vec::new();
    }
    let tuples: Vec<_> = rects.iter().copied().map(Damage::to_tuple).collect();
    let mut joined = tapdraw::wayland::join_rects(tuples);
    if joined.len() <= MAX_DAMAGE_RECTS {
        return joined
            .into_iter()
            .map(|(x, y, w, h)| Damage { x, y, w, h })
            .collect();
    }
    joined.sort_by_key(|&(x, y, _, _)| (y, x));
    let mut bands: Vec<(u32, u32, u32, u32)> = Vec::new();
    for (x, y, w, h) in joined {
        let (x0, y0, x1, y1) = (x, y, x.saturating_add(w), y.saturating_add(h));
        let mut merged = false;
        for b in bands.iter_mut().rev() {
            if y0 > b.3.saturating_add(BAND_GAP_Y) {
                continue;
            }
            let overlap_y = y0 < b.3 && b.1 < y1;
            let near_x =
                x0 <= b.2.saturating_add(BAND_GAP_X) && b.0 <= x1.saturating_add(BAND_GAP_X);
            if overlap_y && near_x {
                b.0 = b.0.min(x0);
                b.1 = b.1.min(y0);
                b.2 = b.2.max(x1);
                b.3 = b.3.max(y1);
                merged = true;
                break;
            }
        }
        if !merged {
            bands.push((x0, y0, x1, y1));
        }
    }
    if bands.len() > MAX_DAMAGE_RECTS {
        bands.sort_by_key(|&(x0, y0, _, _)| (y0, x0));
        let mut rows: Vec<(u32, u32, u32, u32)> = Vec::new();
        for b in bands {
            match rows.last_mut() {
                Some(last) if b.1 <= last.3 => {
                    last.0 = last.0.min(b.0);
                    last.1 = last.1.min(b.1);
                    last.2 = last.2.max(b.2);
                    last.3 = last.3.max(b.3);
                }
                _ => rows.push(b),
            }
        }
        bands = rows;
    }
    let out = bands
        .into_iter()
        .map(|(x0, y0, x1, y1)| (x0, y0, x1 - x0, y1 - y0))
        .collect();
    tapdraw::wayland::join_rects(out)
        .into_iter()
        .map(|(x, y, w, h)| Damage { x, y, w, h })
        .collect()
}

/// Strategy for updating a GPU swapchain buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RedrawPlan {
    /// Buffer already holds the exact frame; skip clearing and drawing.
    None,
    /// Clear and redraw only these scissored rectangles.
    Partial(Vec<Damage>),
    /// Clear and redraw the full surface.
    Full,
}

fn clip_to_surface(rects: &[Damage], (width, height): (u32, u32)) -> Vec<Damage> {
    let bounds = Damage {
        x: 0,
        y: 0,
        w: width,
        h: height,
    };
    rects.iter().filter_map(|r| r.within(bounds)).collect()
}

/// Decide between no-op, scissored partial redraw, and full-surface redraw.
pub(crate) fn plan_partial_redraw(stale: &[Damage], fresh: bool, size: (u32, u32)) -> RedrawPlan {
    if fresh || size.0 == 0 || size.1 == 0 {
        return RedrawPlan::Full;
    }
    let clipped = clip_to_surface(stale, size);
    if clipped.is_empty() {
        return RedrawPlan::None;
    }
    let merged = coalesce_damage(&clipped);
    let total_px = u64::from(size.0) * u64::from(size.1);
    let dirty_px: u64 = merged.iter().map(|r| u64::from(r.w) * u64::from(r.h)).sum();
    if merged
        .iter()
        .any(|r| r.x == 0 && r.y == 0 && r.w == size.0 && r.h == size.1)
        || dirty_px.saturating_mul(2) >= total_px
    {
        RedrawPlan::Full
    } else {
        RedrawPlan::Partial(merged)
    }
}

/// Combine a buffer's existing stale rects with a newly committed frame's changed rects.
pub(crate) fn merge_stale(
    existing: &[Damage],
    changed: &[Damage],
    size: (u32, u32),
) -> Vec<Damage> {
    if existing.is_empty() && changed.is_empty() {
        return Vec::new();
    }
    let mut combined = Vec::with_capacity(existing.len() + changed.len());
    combined.extend_from_slice(existing);
    combined.extend_from_slice(changed);
    coalesce_damage(&clip_to_surface(&combined, size))
}

fn wants_shm_value(value: &str) -> bool {
    value.trim().eq_ignore_ascii_case("shm")
}

/// Whether `TAP_SHELL_BACKEND=shm` forces the pure-CPU SHM backend.
pub fn env_forces_shm() -> bool {
    std::env::var(BACKEND_ENV).is_ok_and(|value| wants_shm_value(&value))
}

/// Shared EGL/GBM context held inside `Globals`.
pub struct GpuCore {
    // Field order matters: `egl` must drop before `gbm` so EGL terminates while `gbm_device` lives.
    egl: EglRenderer,
    gbm: GbmDevice<File>,
    dmabuf: ZwpLinuxDmabufV1,
    modifiers: Vec<DrmModifier>,
}

impl GpuCore {
    fn open(feedback: &DmabufFeedback) -> Result<Self, String> {
        let dev = feedback
            .device
            .ok_or("dmabuf feedback missing main_device")?;
        if feedback.argb_modifiers.is_empty() {
            return Err("compositor did not advertise ARGB8888 dmabuf formats".into());
        }
        let node_path =
            find_render_node(dev).ok_or_else(|| format!("no DRM render node for dev {dev:#x}"))?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&node_path)
            .map_err(|err| format!("open {}: {err}", node_path.display()))?;
        let gbm = GbmDevice::new(file).map_err(|err| format!("gbm_create_device: {err}"))?;
        let raw_gbm = gbm.as_raw() as *mut std::ffi::c_void;
        let egl = EglRenderer::new(raw_gbm)?;
        let modifiers = feedback
            .argb_modifiers
            .iter()
            .copied()
            .map(DrmModifier::from)
            .collect();
        Ok(Self {
            egl,
            gbm,
            dmabuf: feedback.global.clone(),
            modifiers,
        })
    }

    fn alloc_buffer<D>(
        &self,
        size: (u32, u32),
        id: u32,
        qh: &QueueHandle<D>,
    ) -> Result<GpuBuffer, String>
    where
        D: Dispatch<WlBuffer, u32> + Dispatch<ZwpLinuxBufferParamsV1, ()> + 'static,
    {
        let (width, height) = size;
        let explicit_mods: Vec<DrmModifier> = self
            .modifiers
            .iter()
            .copied()
            .filter(|m| *m != DrmModifier::Invalid)
            .collect();
        let bo = if !explicit_mods.is_empty() {
            self.gbm
                .create_buffer_object_with_modifiers2::<()>(
                    width,
                    height,
                    DrmFourcc::Argb8888,
                    explicit_mods.into_iter(),
                    BufferObjectFlags::RENDERING,
                )
                .or_else(|_| {
                    self.gbm.create_buffer_object::<()>(
                        width,
                        height,
                        DrmFourcc::Argb8888,
                        BufferObjectFlags::RENDERING,
                    )
                })
        } else {
            self.gbm.create_buffer_object::<()>(
                width,
                height,
                DrmFourcc::Argb8888,
                BufferObjectFlags::RENDERING,
            )
        }
        .map_err(|err| format!("gbm bo alloc {width}x{height}: {err}"))?;

        let plane_count = bo.plane_count();
        if plane_count == 0 || plane_count > 4 {
            return Err(format!("unexpected GBM plane count {plane_count}"));
        }
        let modifier = u64::from(bo.modifier());
        let mut exported = Vec::with_capacity(plane_count as usize);
        for p in 0..plane_count {
            let fd = bo
                .fd_for_plane(p as i32)
                .or_else(|_| {
                    if p == 0 {
                        bo.fd()
                    } else {
                        Err(gbm::InvalidFdError)
                    }
                })
                .map_err(|_| format!("gbm fd_for_plane({p}) failed"))?;
            let offset = bo.offset(p as i32);
            let stride = bo.stride_for_plane(p as i32);
            exported.push((fd, offset, stride));
        }

        let egl_planes: Vec<DmaPlane<'_>> = exported
            .iter()
            .map(|(fd, offset, stride)| DmaPlane {
                fd,
                offset: *offset,
                stride: *stride,
                modifier,
            })
            .collect();
        let target = self.egl.import_target(width, height, &egl_planes)?;

        let params = self.dmabuf.create_params(qh, ());
        for (p, (fd, offset, stride)) in exported.iter().enumerate() {
            params.add(
                fd.as_fd(),
                p as u32,
                *offset,
                *stride,
                (modifier >> 32) as u32,
                modifier as u32,
            );
        }
        let wl_buffer = params.create_immed(
            width as i32,
            height as i32,
            ARGB8888_FOURCC,
            ParamsFlags::empty(),
            qh,
            id,
        );
        params.destroy();

        Ok(GpuBuffer {
            _bo: bo,
            target,
            wl_buffer,
            size,
            busy: 0,
            is_last: false,
            fresh: true,
            stale: vec![Damage {
                x: 0,
                y: 0,
                w: width,
                h: height,
            }],
        })
    }

    pub fn trim_cache(&mut self) {
        self.egl.trim_cache();
    }
}

/// Lifecycle state of the optional GPU backend.
pub enum GpuState {
    Waiting,
    Ready(Rc<RefCell<GpuCore>>),
    Disabled,
}

impl GpuState {
    /// Attempt lazy initialization once DMABUF feedback is ready. Never panics.
    pub fn ensure(&mut self, feedback: Option<&DmabufFeedback>) -> Option<Rc<RefCell<GpuCore>>> {
        match self {
            GpuState::Ready(core) => Some(core.clone()),
            GpuState::Disabled => None,
            GpuState::Waiting => {
                let fb = feedback?;
                if !fb.ready {
                    return None;
                }
                match GpuCore::open(fb) {
                    Ok(core) => {
                        let rc = Rc::new(RefCell::new(core));
                        *self = GpuState::Ready(rc.clone());
                        Some(rc)
                    }
                    Err(err) => {
                        eprintln!("tap-shell: GPU backend unavailable, using wl_shm ({err})");
                        *self = GpuState::Disabled;
                        None
                    }
                }
            }
        }
    }

    pub fn disable(&mut self, reason: &str) {
        if !matches!(self, GpuState::Disabled) {
            eprintln!("tap-shell: disabling GPU backend, falling back to wl_shm ({reason})");
            *self = GpuState::Disabled;
        }
    }

    pub fn trim_cache(&self) {
        if let GpuState::Ready(core) = self {
            core.borrow_mut().trim_cache();
        }
    }
}

struct GpuBuffer {
    _bo: BufferObject<()>,
    target: GpuTarget,
    wl_buffer: WlBuffer,
    size: (u32, u32),
    busy: usize,
    is_last: bool,
    fresh: bool,
    stale: Vec<Damage>,
}

impl GpuBuffer {
    fn destroy(self, core: Option<&GpuCore>) {
        if let Some(core) = core {
            core.egl.destroy_target(&self.target);
        }
        self.wl_buffer.destroy();
    }
}

/// Triple-buffered DMA-BUF swapchain owned by one `Card` or `View`.
#[derive(Default)]
pub struct GpuSurface {
    core: Option<Weak<RefCell<GpuCore>>>,
    buffers: Vec<GpuBuffer>,
}

impl GpuSurface {
    pub fn has_buffers(&self) -> bool {
        !self.buffers.is_empty()
    }

    pub fn released(&mut self, buffer: &WlBuffer) {
        for known in &mut self.buffers {
            if known.wl_buffer == *buffer {
                known.busy = known.busy.saturating_sub(1);
            }
        }
    }

    /// Return index of a free GPU buffer of `size`, allocating one if below [`MOST_BUFFERS`].
    pub fn acquire<D>(
        &mut self,
        core: &Rc<RefCell<GpuCore>>,
        size: (u32, u32),
        id: u32,
        qh: &QueueHandle<D>,
    ) -> Result<Option<usize>, String>
    where
        D: Dispatch<WlBuffer, u32> + Dispatch<ZwpLinuxBufferParamsV1, ()> + 'static,
    {
        self.core = Some(Rc::downgrade(core));
        let borrowed = core.borrow();
        let mut i = 0;
        while i < self.buffers.len() {
            if self.buffers[i].busy == 0 && self.buffers[i].size != size {
                self.buffers.swap_remove(i).destroy(Some(&borrowed));
            } else {
                i += 1;
            }
        }
        if let Some(index) = self
            .buffers
            .iter()
            .position(|b| b.busy == 0 && b.size == size)
        {
            return Ok(Some(index));
        }
        let same = self.buffers.iter().filter(|b| b.size == size).count();
        if same >= MOST_BUFFERS {
            return Ok(None);
        }
        let buffer = borrowed.alloc_buffer(size, id, qh)?;
        self.buffers.push(buffer);
        Ok(Some(self.buffers.len() - 1))
    }

    /// Render `steps` into buffer `index`, reusing untouched regions on non-fresh buffers.
    /// Returns `(WlBuffer, needs_full_damage)`.
    pub fn render<'a>(
        &mut self,
        core: &Rc<RefCell<GpuCore>>,
        index: usize,
        scale: u32,
        changed: &[Damage],
        steps: impl Iterator<Item = DrawStep<'a>>,
    ) -> Result<(WlBuffer, bool), String> {
        let size = self.buffers[index].size;
        let fresh = self.buffers[index].fresh;
        let target_stale = if fresh {
            Vec::new()
        } else {
            merge_stale(&self.buffers[index].stale, changed, size)
        };
        let plan = plan_partial_redraw(&target_stale, fresh, size);
        core.borrow_mut().egl.render_steps(
            &self.buffers[index].target,
            size,
            scale,
            &plan,
            steps,
        )?;
        let full_damage = std::mem::take(&mut self.buffers[index].fresh);
        for (i, buffer) in self.buffers.iter_mut().enumerate() {
            buffer.is_last = i == index;
            if i == index {
                buffer.stale.clear();
                buffer.busy += 1;
            } else if buffer.size == size && !buffer.fresh && !changed.is_empty() {
                buffer.stale = merge_stale(&buffer.stale, changed, size);
            } else if buffer.size != size {
                buffer.stale = vec![Damage {
                    x: 0,
                    y: 0,
                    w: buffer.size.0,
                    h: buffer.size.1,
                }];
            }
        }
        Ok((self.buffers[index].wl_buffer.clone(), full_damage))
    }

    /// Destroy idle buffers except the one holding the most recent frame.
    pub fn keep_last(&mut self) {
        let core = self.core.as_ref().and_then(Weak::upgrade);
        let core_ref = core.as_ref().map(|c| c.borrow());
        let mut i = 0;
        while i < self.buffers.len() {
            if self.buffers[i].busy == 0 && !self.buffers[i].is_last {
                self.buffers.swap_remove(i).destroy(core_ref.as_deref());
            } else {
                i += 1;
            }
        }
    }

    /// Release all swapchain buffers and their GPU resources.
    pub fn destroy(&mut self) {
        let core = self.core.as_ref().and_then(Weak::upgrade);
        let core_ref = core.as_ref().map(|c| c.borrow());
        for buffer in self.buffers.drain(..) {
            buffer.destroy(core_ref.as_deref());
        }
    }
}

impl Drop for GpuSurface {
    fn drop(&mut self) {
        self.destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_env_parser_detects_shm() {
        assert!(wants_shm_value("shm"));
        assert!(wants_shm_value(" SHM "));
        assert!(!wants_shm_value("gpu"));
        assert!(!wants_shm_value(""));
    }

    #[test]
    fn coalesce_damage_collapses_home_grid_and_keeps_sparse_edits_tight() {
        assert!(coalesce_damage(&[]).is_empty());

        // Sparse edits on opposite corners stay disjoint and tight.
        let sparse = [
            Damage {
                x: 10,
                y: 10,
                w: 20,
                h: 20,
            },
            Damage {
                x: 2000,
                y: 1500,
                w: 40,
                h: 40,
            },
        ];
        assert_eq!(coalesce_damage(&sparse).len(), 2);

        // Simulate 8 rows x 8 columns of tiles (64 rects) at 2736x1712 with 16px gaps.
        let mut grid = Vec::new();
        for row in 0..8 {
            for col in 0..8 {
                grid.push(Damage {
                    x: 100 + col * (240 + 16),
                    y: 140 + row * (180 + 16),
                    w: 240,
                    h: 180,
                });
            }
        }
        let coalesced = coalesce_damage(&grid);
        assert_eq!(coalesced.len(), 8);
        // Every original rect must be completely contained in some coalesced rect.
        for orig in &grid {
            assert!(coalesced.iter().any(|c| {
                c.x <= orig.x
                    && c.y <= orig.y
                    && c.right() >= orig.right()
                    && c.bottom() >= orig.bottom()
            }));
        }
    }

    #[test]
    fn partial_redraw_plan_and_stale_merge_handle_thresholds_and_clipping() {
        let size = (2736, 1712);
        let small = Damage {
            x: 100,
            y: 200,
            w: 200,
            h: 100,
        };
        assert_eq!(plan_partial_redraw(&[], true, size), RedrawPlan::Full);
        assert_eq!(plan_partial_redraw(&[], false, size), RedrawPlan::None);
        assert_eq!(
            plan_partial_redraw(&[small], false, size),
            RedrawPlan::Partial(vec![small])
        );

        // Out-of-bounds stale rect gets clipped cleanly.
        let oob = Damage {
            x: 2700,
            y: 1700,
            w: 200,
            h: 200,
        };
        assert_eq!(
            plan_partial_redraw(&[oob], false, size),
            RedrawPlan::Partial(vec![Damage {
                x: 2700,
                y: 1700,
                w: 36,
                h: 12,
            }])
        );

        // >= 50% dirty area falls back to full redraw.
        let half = Damage {
            x: 0,
            y: 0,
            w: 2736,
            h: 856,
        };
        assert_eq!(plan_partial_redraw(&[half], false, size), RedrawPlan::Full);

        // Accumulating stale rects across frames covers both regions.
        let other = Damage {
            x: 1200,
            y: 900,
            w: 150,
            h: 150,
        };
        let merged = merge_stale(&[small], &[other], size);
        assert_eq!(merged.len(), 2);
        assert_eq!(
            plan_partial_redraw(&merged, false, size),
            RedrawPlan::Partial(merged)
        );
    }
}
