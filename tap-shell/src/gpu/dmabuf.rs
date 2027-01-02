//! Wayland `zwp_linux_dmabuf_feedback_v1` parser and DRM render node matcher.

use std::{
    fs,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::fs::MetadataExt,
    },
    path::{Path, PathBuf},
};

use drm_fourcc::DrmFourcc;
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_dmabuf_feedback_v1::{self, ZwpLinuxDmabufFeedbackV1},
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};

/// DRM fourcc code for `ARGB8888` (`[B, G, R, A]` on little-endian).
pub const ARGB8888_FOURCC: u32 = DrmFourcc::Argb8888 as u32;

/// Size of one `zwp_linux_dmabuf_feedback_v1` format table entry in bytes (`u32 format + u32 pad + u64 mod`).
const TABLE_ENTRY_BYTES: usize = 16;

/// Parsed entry from the Wayland DMABUF feedback format table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatEntry {
    pub format: u32,
    pub modifier: u64,
}

/// Accumulates events from `zwp_linux_dmabuf_feedback_v1` until `done`.
pub struct DmabufFeedback {
    pub global: ZwpLinuxDmabufV1,
    pub feedback: ZwpLinuxDmabufFeedbackV1,
    table: Vec<u8>,
    pending_device: Option<u64>,
    tranche_device: Option<u64>,
    tranche_indices: Vec<u16>,
    pending_argb_mods: Vec<u64>,
    pending_fallback_mods: Vec<u64>,
    /// Finalized main device (`dev_t`) once `done` arrives.
    pub device: Option<u64>,
    /// Finalized `DRM_FORMAT_ARGB8888` modifiers in tranche preference order.
    pub argb_modifiers: Vec<u64>,
    /// True once at least one `done` event has been processed.
    pub ready: bool,
}

impl DmabufFeedback {
    pub fn new(global: ZwpLinuxDmabufV1, feedback: ZwpLinuxDmabufFeedbackV1) -> Self {
        Self {
            global,
            feedback,
            table: Vec::new(),
            pending_device: None,
            tranche_device: None,
            tranche_indices: Vec::new(),
            pending_argb_mods: Vec::new(),
            pending_fallback_mods: Vec::new(),
            device: None,
            argb_modifiers: Vec::new(),
            ready: false,
        }
    }

    pub fn handle_event(&mut self, event: zwp_linux_dmabuf_feedback_v1::Event) {
        match event {
            zwp_linux_dmabuf_feedback_v1::Event::MainDevice { device } => {
                self.pending_device = parse_dev_t(&device);
            }
            zwp_linux_dmabuf_feedback_v1::Event::FormatTable { fd, size } => {
                self.table = read_format_table(&fd, size as usize).unwrap_or_default();
            }
            zwp_linux_dmabuf_feedback_v1::Event::TrancheTargetDevice { device } => {
                self.tranche_device = parse_dev_t(&device);
            }
            zwp_linux_dmabuf_feedback_v1::Event::TrancheFormats { indices } => {
                self.tranche_indices = parse_tranche_indices(&indices);
            }
            zwp_linux_dmabuf_feedback_v1::Event::TrancheFlags { .. } => {}
            zwp_linux_dmabuf_feedback_v1::Event::TrancheDone => {
                let matches_main = self.tranche_device.is_none()
                    || self.pending_device.is_none()
                    || self.tranche_device == self.pending_device;
                let dest = if matches_main {
                    &mut self.pending_argb_mods
                } else {
                    &mut self.pending_fallback_mods
                };
                collect_argb_modifiers(&self.table, &self.tranche_indices, dest);
                self.tranche_device = None;
                self.tranche_indices.clear();
            }
            zwp_linux_dmabuf_feedback_v1::Event::Done => {
                self.device = self.pending_device;
                if self.pending_argb_mods.is_empty() {
                    self.argb_modifiers = std::mem::take(&mut self.pending_fallback_mods);
                } else {
                    self.argb_modifiers = std::mem::take(&mut self.pending_argb_mods);
                    self.pending_fallback_mods.clear();
                }
                self.pending_device = None;
                self.tranche_device = None;
                self.tranche_indices.clear();
                self.ready = true;
            }
            _ => {}
        }
    }
}

impl Drop for DmabufFeedback {
    fn drop(&mut self) {
        self.feedback.destroy();
        self.global.destroy();
    }
}

/// Parse a Wayland `dev_t` byte array (`wl_array`) in native endianness.
pub fn parse_dev_t(bytes: &[u8]) -> Option<u64> {
    match bytes.len() {
        8 => bytes.try_into().ok().map(u64::from_ne_bytes),
        4 => bytes.try_into().ok().map(u32::from_ne_bytes).map(u64::from),
        _ => None,
    }
}

/// Parse raw little-endian `u16` tranche format table indices.
pub fn parse_tranche_indices(bytes: &[u8]) -> Vec<u16> {
    bytes
        .chunks_exact(2)
        .map(|chunk| u16::from_ne_bytes([chunk[0], chunk[1]]))
        .collect()
}

/// Read one 16-byte entry from a DMABUF feedback format table.
pub fn parse_table_entry(table: &[u8], index: u16) -> Option<FormatEntry> {
    let start = usize::from(index).checked_mul(TABLE_ENTRY_BYTES)?;
    let entry = table.get(start..start + TABLE_ENTRY_BYTES)?;
    let format = u32::from_ne_bytes([entry[0], entry[1], entry[2], entry[3]]);
    let modifier = u64::from_ne_bytes([
        entry[8], entry[9], entry[10], entry[11], entry[12], entry[13], entry[14], entry[15],
    ]);
    Some(FormatEntry { format, modifier })
}

/// Append deduplicated `DRM_FORMAT_ARGB8888` modifiers referenced by `indices` in tranche order.
pub fn collect_argb_modifiers(table: &[u8], indices: &[u16], out: &mut Vec<u64>) {
    for &index in indices {
        if let Some(entry) = parse_table_entry(table, index) {
            if entry.format == ARGB8888_FOURCC && !out.contains(&entry.modifier) {
                out.push(entry.modifier);
            }
        }
    }
}

/// Map the compositor's read-only format table with `PROT_READ | MAP_PRIVATE` and copy it out.
#[allow(unsafe_code)]
fn read_format_table(fd: &OwnedFd, size: usize) -> Option<Vec<u8>> {
    if size == 0 {
        return Some(Vec::new());
    }
    // SAFETY: `fd` is a valid owned file descriptor from Wayland `format_table`.
    // `PROT_READ` + `MAP_PRIVATE` follows the zwp_linux_dmabuf_feedback_v1 spec without modifying
    // compositor memory. On success (`ptr != MAP_FAILED`), `ptr` is valid for `size` readable bytes
    // until `munmap` immediately after copying into a `Vec<u8>`.
    unsafe {
        let ptr = libc::mmap(
            std::ptr::null_mut(),
            size,
            libc::PROT_READ,
            libc::MAP_PRIVATE,
            fd.as_raw_fd(),
            0,
        );
        if ptr == libc::MAP_FAILED {
            return None;
        }
        let slice = std::slice::from_raw_parts(ptr.cast::<u8>(), size);
        let bytes = slice.to_vec();
        libc::munmap(ptr, size);
        Some(bytes)
    }
}

/// Find the `/dev/dri/renderD*` node matching `target_dev` (`dev_t`).
///
/// Checks render nodes directly first, then resolves a primary `/dev/dri/card*` match through
/// sysfs (`/sys/dev/char/<major>:<minor>/device/drm/renderD*`) so multi-GPU systems pick the right device.
pub fn find_render_node(target_dev: u64) -> Option<PathBuf> {
    let entries: Vec<_> = fs::read_dir("/dev/dri")
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let rdev = fs::metadata(&path).ok()?.rdev();
            let name = entry.file_name().into_string().ok()?;
            Some((name, path, rdev))
        })
        .collect();
    find_render_node_in(&entries, target_dev, sysfs_render_for_card)
}

fn find_render_node_in(
    entries: &[(String, PathBuf, u64)],
    target_dev: u64,
    resolve_card: impl Fn(u64) -> Option<String>,
) -> Option<PathBuf> {
    if let Some((_, path, _)) = entries
        .iter()
        .find(|(name, _, rdev)| name.starts_with("renderD") && *rdev == target_dev)
    {
        return Some(path.clone());
    }
    if let Some((_, _, card_dev)) = entries
        .iter()
        .find(|(name, _, rdev)| name.starts_with("card") && *rdev == target_dev)
    {
        if let Some(render_name) = resolve_card(*card_dev) {
            return Some(Path::new("/dev/dri").join(render_name));
        }
    }
    None
}

fn linux_major(dev: u64) -> u64 {
    ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff)
}

fn linux_minor(dev: u64) -> u64 {
    (dev & 0xff) | ((dev >> 12) & !0xff)
}

fn sysfs_render_for_card(card_dev: u64) -> Option<String> {
    let dir = format!(
        "/sys/dev/char/{}:{}/device/drm",
        linux_major(card_dev),
        linux_minor(card_dev)
    );
    fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .find_map(|e| {
            let name = e.file_name().into_string().ok()?;
            name.starts_with("renderD").then_some(name)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dev_t_and_format_table_modifiers() {
        let dev: u64 = 0xe280;
        assert_eq!(parse_dev_t(&dev.to_ne_bytes()), Some(dev));
        assert_eq!(parse_dev_t(&[1, 2, 3]), None);

        let mut table = Vec::new();
        let push = |out: &mut Vec<u8>, fmt: u32, mod_: u64| {
            out.extend_from_slice(&fmt.to_ne_bytes());
            out.extend_from_slice(&0_u32.to_ne_bytes());
            out.extend_from_slice(&mod_.to_ne_bytes());
        };
        push(&mut table, DrmFourcc::Xrgb8888 as u32, 1);
        push(&mut table, ARGB8888_FOURCC, 0x0100_0000_0000_0001);
        push(&mut table, ARGB8888_FOURCC, 0);
        push(&mut table, ARGB8888_FOURCC, 0x0100_0000_0000_0001);

        let mut raw_indices = Vec::new();
        for i in [0_u16, 1, 2, 3, 99] {
            raw_indices.extend_from_slice(&i.to_ne_bytes());
        }
        let indices = parse_tranche_indices(&raw_indices);
        let mut mods = Vec::new();
        collect_argb_modifiers(&table, &indices, &mut mods);
        assert_eq!(mods, vec![0x0100_0000_0000_0001, 0]);
    }

    #[test]
    fn render_node_matcher_prefers_exact_render_then_card_sysfs() {
        let entries = vec![
            ("card0".to_string(), PathBuf::from("/dev/dri/card0"), 0xe200),
            (
                "renderD128".to_string(),
                PathBuf::from("/dev/dri/renderD128"),
                0xe280,
            ),
            (
                "renderD129".to_string(),
                PathBuf::from("/dev/dri/renderD129"),
                0xe281,
            ),
        ];
        assert_eq!(
            find_render_node_in(&entries, 0xe281, |_| None),
            Some(PathBuf::from("/dev/dri/renderD129"))
        );
        assert_eq!(
            find_render_node_in(&entries, 0xe200, |dev| {
                (dev == 0xe200).then(|| "renderD128".to_string())
            }),
            Some(PathBuf::from("/dev/dri/renderD128"))
        );
        assert_eq!(find_render_node_in(&entries, 0xdead, |_| None), None);
        assert_eq!(linux_major(0xe280), 226);
        assert_eq!(linux_minor(0xe280), 128);
    }
}
