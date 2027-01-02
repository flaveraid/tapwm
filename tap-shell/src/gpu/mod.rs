//! Optional GLES2 + EGL + GBM + `zwp_linux_dmabuf_v1` rendering backend for `tap-shell`.

mod atlas;
mod commands;
pub mod dmabuf;
mod egl;
mod shaders;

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
    commands::step_to_cmd,
    dmabuf::{find_render_node, DmabufFeedback, ARGB8888_FOURCC},
    egl::{DmaPlane, EglRenderer, GpuTarget},
};
use crate::draw::DrawStep;

const BACKEND_ENV: &str = "TAP_SHELL_BACKEND";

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

    /// Render all `steps` into buffer `index`, mark it busy, and return `(WlBuffer, needs_full_damage)`.
    pub fn render<'a>(
        &mut self,
        core: &Rc<RefCell<GpuCore>>,
        index: usize,
        scale: u32,
        steps: impl Iterator<Item = DrawStep<'a>>,
    ) -> Result<(WlBuffer, bool), String> {
        let size = self.buffers[index].size;
        let commands: Vec<_> = steps.filter_map(|step| step_to_cmd(step, scale)).collect();
        core.borrow_mut()
            .egl
            .render(&self.buffers[index].target, size, commands)?;
        for buffer in &mut self.buffers {
            buffer.is_last = false;
        }
        let buffer = &mut self.buffers[index];
        let full_damage = std::mem::take(&mut buffer.fresh);
        buffer.is_last = true;
        buffer.busy += 1;
        Ok((buffer.wl_buffer.clone(), full_damage))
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
}
