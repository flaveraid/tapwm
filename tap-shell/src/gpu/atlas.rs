//! Pure-Rust shelf packer and weak-pointer texture cache tracking for GPU uploads.

use std::{collections::HashMap, rc::Weak};

use tapdraw::tiny_skia::Pixmap;

/// Maximum sprite dimension packed into the shared atlas; larger sprites use standalone textures.
pub const MAX_ATLAS_SPRITE: u32 = 512;

/// Default atlas side length in texels (1024x1024 RGBA8 = 4 MB).
pub const ATLAS_SIZE: u32 = 1024;

/// Transparent border texels around each packed slot so bilinear sampling never bleeds.
pub const PADDING: u32 = 1;

/// Slot inside a shelf-packed texture atlas (inner content rectangle, excluding padding).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AtlasSlot {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl AtlasSlot {
    /// Convert a sub-rect `(sx, sy, sw, sh)` in sprite pixels to normalized `[u, v, uw, vh]`.
    pub fn uv(self, atlas_size: u32, src: Option<(u32, u32, u32, u32)>) -> [f32; 4] {
        let inv = 1.0 / atlas_size as f32;
        let (sx, sy, sw, sh) = src.unwrap_or((0, 0, self.w, self.h));
        [
            (self.x + sx) as f32 * inv,
            (self.y + sy) as f32 * inv,
            sw as f32 * inv,
            sh as f32 * inv,
        ]
    }
}

/// Simple shelf packer for small sprites inside a square atlas texture.
#[derive(Debug)]
pub struct ShelfPacker {
    size: u32,
    cursor_x: u32,
    cursor_y: u32,
    row_height: u32,
}

impl ShelfPacker {
    pub fn new(size: u32) -> Self {
        Self {
            size,
            cursor_x: PADDING,
            cursor_y: PADDING,
            row_height: 0,
        }
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    pub fn reset(&mut self) {
        self.cursor_x = PADDING;
        self.cursor_y = PADDING;
        self.row_height = 0;
    }

    /// Reserve a slot for a `w x h` sprite with `PADDING` transparent border around it.
    pub fn alloc(&mut self, w: u32, h: u32) -> Option<AtlasSlot> {
        if w == 0 || h == 0 || w > MAX_ATLAS_SPRITE || h > MAX_ATLAS_SPRITE {
            return None;
        }
        let need_w = w.checked_add(PADDING)?;
        let need_h = h.checked_add(PADDING)?;
        if need_w > self.size.saturating_sub(PADDING) || need_h > self.size.saturating_sub(PADDING)
        {
            return None;
        }
        if self.cursor_x.saturating_add(need_w) > self.size {
            let next_y = self.cursor_y.checked_add(self.row_height)?;
            if next_y.saturating_add(need_h) > self.size {
                return None;
            }
            self.cursor_x = PADDING;
            self.cursor_y = next_y;
            self.row_height = 0;
        } else if self.cursor_y.saturating_add(need_h) > self.size {
            return None;
        }
        let slot = AtlasSlot {
            x: self.cursor_x,
            y: self.cursor_y,
            w,
            h,
        };
        self.cursor_x += need_w;
        self.row_height = self.row_height.max(need_h);
        Some(slot)
    }
}

/// Where a cached `Pixmap` lives on the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TexLoc {
    Atlas(AtlasSlot),
    Standalone { tex: u32, w: u32, h: u32 },
}

struct Entry {
    /// Prevents pointer-reuse aliasing when an old `Pixmap` is freed and a new one reuses its address.
    owner: Weak<Pixmap>,
    loc: TexLoc,
    last_frame: u64,
}

/// Maximum cached rasterized `Shape`/`Line` path patches kept simultaneously.
pub const MAX_PATH_CACHE: usize = 64;

struct PathEntry {
    loc: TexLoc,
    last_frame: u64,
}

/// Metadata table mapping live `Rc<Pixmap>` allocations and path fingerprints to atlas slots or standalone GL textures.
pub struct TextureIndex {
    packer: ShelfPacker,
    entries: HashMap<usize, Entry>,
    paths: HashMap<u64, PathEntry>,
    frame: u64,
}

impl TextureIndex {
    pub fn new(atlas_size: u32) -> Self {
        Self {
            packer: ShelfPacker::new(atlas_size),
            entries: HashMap::new(),
            paths: HashMap::new(),
            frame: 0,
        }
    }

    pub fn atlas_size(&self) -> u32 {
        self.packer.size()
    }

    pub fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }

    /// Look up a live entry for `key`, pruning stale weak references at the same address.
    pub fn get(&mut self, key: usize, owner: &Weak<Pixmap>) -> Option<TexLoc> {
        let entry = self.entries.get_mut(&key)?;
        if entry.owner.strong_count() > 0 && entry.owner.ptr_eq(owner) {
            entry.last_frame = self.frame;
            return Some(entry.loc);
        }
        None
    }

    /// Look up a cached rasterized path patch by fingerprint.
    pub fn get_path(&mut self, key: u64) -> Option<TexLoc> {
        let entry = self.paths.get_mut(&key)?;
        entry.last_frame = self.frame;
        Some(entry.loc)
    }

    pub fn alloc_slot(&mut self, w: u32, h: u32) -> Option<AtlasSlot> {
        self.packer.alloc(w, h)
    }

    /// Insert or replace an entry, returning any displaced standalone GL texture ID for deletion.
    pub fn insert(&mut self, key: usize, owner: Weak<Pixmap>, loc: TexLoc) -> Option<u32> {
        let old = self.entries.insert(
            key,
            Entry {
                owner,
                loc,
                last_frame: self.frame,
            },
        );
        match old.map(|entry| entry.loc) {
            Some(TexLoc::Standalone { tex, .. }) => Some(tex),
            _ => None,
        }
    }

    /// Insert or replace a cached path patch, evicting the oldest entry if at capacity.
    /// Returns any displaced or evicted standalone GL texture IDs for deletion.
    pub fn insert_path(&mut self, key: u64, loc: TexLoc) -> Vec<u32> {
        let mut dead = Vec::new();
        if !self.paths.contains_key(&key) && self.paths.len() >= MAX_PATH_CACHE {
            if let Some((&oldest_key, _)) = self.paths.iter().min_by_key(|(_, e)| e.last_frame) {
                if let Some(evicted) = self.paths.remove(&oldest_key) {
                    if let TexLoc::Standalone { tex, .. } = evicted.loc {
                        dead.push(tex);
                    }
                }
            }
        }
        if let Some(old) = self.paths.insert(
            key,
            PathEntry {
                loc,
                last_frame: self.frame,
            },
        ) {
            if let TexLoc::Standalone { tex, .. } = old.loc {
                dead.push(tex);
            }
        }
        dead
    }

    /// Remove entries whose `Rc<Pixmap>` has been dropped, returning dead standalone GL texture IDs.
    pub fn prune_dead(&mut self) -> Vec<u32> {
        let mut dead_tex = Vec::new();
        self.entries.retain(|_, entry| {
            let alive = entry.owner.strong_count() > 0;
            if !alive {
                if let TexLoc::Standalone { tex, .. } = entry.loc {
                    dead_tex.push(tex);
                }
            }
            alive
        });
        dead_tex
    }

    /// Reset the atlas shelf packer and drop all atlas-backed entries (keeping standalone textures).
    pub fn reset_atlas(&mut self) {
        self.packer.reset();
        self.entries
            .retain(|_, entry| matches!(entry.loc, TexLoc::Standalone { .. }));
        self.paths
            .retain(|_, entry| matches!(entry.loc, TexLoc::Standalone { .. }));
    }

    /// Clear all cached entries and return all standalone GL texture IDs for deletion.
    pub fn clear(&mut self) -> Vec<u32> {
        self.packer.reset();
        let mut tex = Vec::new();
        for (_, entry) in self.entries.drain() {
            if let TexLoc::Standalone { tex: id, .. } = entry.loc {
                tex.push(id);
            }
        }
        for (_, entry) in self.paths.drain() {
            if let TexLoc::Standalone { tex: id, .. } = entry.loc {
                tex.push(id);
            }
        }
        tex
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub fn path_len(&self) -> usize {
        self.paths.len()
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;

    #[test]
    fn shelf_packer_packs_wraps_and_rejects_overflow() {
        let mut packer = ShelfPacker::new(64);
        let a = packer.alloc(30, 20).unwrap();
        assert_eq!(
            a,
            AtlasSlot {
                x: 1,
                y: 1,
                w: 30,
                h: 20
            }
        );
        let b = packer.alloc(30, 10).unwrap();
        assert_eq!(
            b,
            AtlasSlot {
                x: 32,
                y: 1,
                w: 30,
                h: 10
            }
        );
        // Does not fit on first row (32 + 31 + 10 > 64), wraps to next row at y = 1 + 21 = 22.
        let c = packer.alloc(10, 40).unwrap();
        assert_eq!(
            c,
            AtlasSlot {
                x: 1,
                y: 22,
                w: 10,
                h: 40
            }
        );
        // Too tall for remaining space.
        assert!(packer.alloc(60, 45).is_none());
        // Larger than MAX_ATLAS_SPRITE goes standalone.
        assert!(packer.alloc(MAX_ATLAS_SPRITE + 1, 16).is_none());
        packer.reset();
        assert_eq!(packer.alloc(30, 20), Some(a));
    }

    #[test]
    fn texture_index_checks_weak_identity_and_prunes_dead_entries() {
        let mut index = TextureIndex::new(128);
        index.begin_frame();
        let a = Rc::new(Pixmap::new(8, 8).unwrap());
        let b = Rc::new(Pixmap::new(8, 8).unwrap());
        let key_a = Rc::as_ptr(&a) as usize;
        let weak_a = Rc::downgrade(&a);
        let weak_b = Rc::downgrade(&b);
        let slot = index.alloc_slot(8, 8).unwrap();
        index.insert(key_a, weak_a.clone(), TexLoc::Atlas(slot));
        assert_eq!(index.get(key_a, &weak_a), Some(TexLoc::Atlas(slot)));
        // Different Rc at same key must not hit.
        assert_eq!(index.get(key_a, &weak_b), None);

        let big = Rc::new(Pixmap::new(600, 16).unwrap());
        let key_big = Rc::as_ptr(&big) as usize;
        index.insert(
            key_big,
            Rc::downgrade(&big),
            TexLoc::Standalone {
                tex: 42,
                w: 600,
                h: 16,
            },
        );
        drop(a);
        drop(big);
        assert_eq!(index.prune_dead(), vec![42]);
        assert_eq!(index.len(), 0);
    }

    #[test]
    fn atlas_slot_uv_maps_subrect_accurately() {
        let slot = AtlasSlot {
            x: 16,
            y: 32,
            w: 64,
            h: 32,
        };
        assert_eq!(slot.uv(128, None), [0.125, 0.25, 0.5, 0.25]);
        assert_eq!(
            slot.uv(128, Some((16, 8, 16, 8))),
            [0.25, 0.3125, 0.125, 0.0625]
        );
    }

    #[test]
    fn path_cache_evicts_oldest_and_clears_on_rest() {
        let mut index = TextureIndex::new(256);
        for i in 0..(MAX_PATH_CACHE as u64 + 4) {
            index.begin_frame();
            let dead = index.insert_path(
                i + 1,
                TexLoc::Standalone {
                    tex: (i + 100) as u32,
                    w: 16,
                    h: 16,
                },
            );
            if i < MAX_PATH_CACHE as u64 {
                assert!(dead.is_empty());
            } else {
                assert_eq!(dead, vec![(i - MAX_PATH_CACHE as u64 + 100) as u32]);
            }
        }
        assert_eq!(index.path_len(), MAX_PATH_CACHE);
        assert!(index.get_path(1).is_none());
        assert!(index.get_path(MAX_PATH_CACHE as u64 + 4).is_some());

        let cleared = index.clear();
        assert_eq!(cleared.len(), MAX_PATH_CACHE);
        assert_eq!(index.path_len(), 0);
    }
}
