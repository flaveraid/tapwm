//! Direct text shaping, width measurement, and glyph outline rasterization using
//! `fontdb`, `harfrust`, `skrifa`, and `tiny_skia`.

use std::{collections::HashMap, sync::Arc};

use resvg::{
    tiny_skia::{Path, PathBuilder, Transform},
    usvg::fontdb::{Database, Family, Query, Source, Stretch, Style, Weight, ID},
};
use skrifa::{
    charmap::Charmap,
    font::{
        glyph::outline::{DrawOptions, PathSink},
        Variation,
    },
    raw::{types::GlyphId, FontRef, TableProvider as _},
    DrawMemory, Tag,
};

use crate::trim_map;

const REST_FACES: usize = 16;
const REST_OUTLINES: usize = 256;
const REST_FALLBACK_CHARS: usize = 256;
const REST_RECENT_FALLBACKS: usize = 8;
const REST_PLANS: usize = 8;

/// Why direct layout could not build an outline path for a string.
pub(crate) enum Skip {
    /// Empty, control-only, zero-width, or outline-free (e.g. spaces only).
    Empty,
    /// Contains a color/bitmap/SVG glyph; caller should render via `usvg`.
    ColorGlyph,
}

/// Shaped and outlined text ready to fill into a `tiny_skia` canvas.
pub(crate) struct ShapedPath {
    pub(crate) path: Path,
    pub(crate) width: f64,
}

/// Font cache, shaper state, and glyph outline cache shared across text calls.
pub(crate) struct Fonts {
    db: Arc<Database>,
    /// Selected primary sans-serif face per requested weight.
    selected: HashMap<u32, Option<ID>>,
    /// Cached parsed fonts keyed by `fontdb::ID` (`None` marks unloadable faces).
    loaded: HashMap<ID, Option<LoadedFace>>,
    /// Cached fallback font per `(base_id, char)`.
    char_fallbacks: HashMap<(ID, char), Option<ID>>,
    /// Recently matched fallback faces, tried before scanning all system faces.
    recent_fallbacks: Vec<ID>,
    /// Reused shaping buffer to avoid per-call allocations.
    buffer: harfrust::Buffer,
    /// Reused run list to avoid per-call allocations when splitting mixed scripts.
    runs: Vec<(ID, usize, usize)>,
}

struct LoadedFace {
    font: skrifa::Font,
    units_per_em: u16,
    has_wght: bool,
    instances: HashMap<u16, FaceInstance>,
}

struct FaceInstance {
    font: skrifa::Font,
    plans: Vec<harfrust::ShapePlan>,
    outlines: HashMap<u32, Option<Path>>,
}

impl Fonts {
    pub(crate) fn new(db: Arc<Database>) -> Self {
        Self {
            db,
            selected: HashMap::new(),
            loaded: HashMap::new(),
            char_fallbacks: HashMap::new(),
            recent_fallbacks: Vec::new(),
            buffer: harfrust::Buffer::new(),
            runs: Vec::new(),
        }
    }

    /// Bound cached faces, glyph outlines, and fallback lookups while keeping `db` loaded.
    pub(crate) fn rest(&mut self) {
        trim_map(&mut self.loaded, REST_FACES);
        for face in self.loaded.values_mut().flatten() {
            for instance in face.instances.values_mut() {
                trim_map(&mut instance.outlines, REST_OUTLINES);
                instance.plans.truncate(REST_PLANS);
            }
        }
        trim_map(&mut self.char_fallbacks, REST_FALLBACK_CHARS);
        self.recent_fallbacks.truncate(REST_RECENT_FALLBACKS);
    }

    /// Measure the advance width of `text` in logical pixels without building glyph paths.
    pub(crate) fn measure(&mut self, text: &str, size: u32, weight: u32) -> f64 {
        if size == 0 || is_blank_or_control(text) {
            return 0.0;
        }
        let Some(base_id) = self.select_primary(weight) else {
            return 0.0;
        };
        let runs = self.split_runs(text, base_id);
        let mut width = 0.0;
        let size_f = f64::from(size);
        for i in 0..runs {
            let (id, start, end) = self.runs[i];
            let sub = &text[start..end];
            if let Some(advance) = self.shape_run_advance(id, weight, sub, size_f) {
                width += advance;
            }
        }
        width
    }

    /// Shape `text` and combine all glyph outlines into a single `tiny_skia::Path` in logical
    /// pixel coordinates with baseline at `y = 0`.
    pub(crate) fn lay_out(
        &mut self,
        text: &str,
        size: u32,
        weight: u32,
    ) -> Result<ShapedPath, Skip> {
        if size == 0 || is_blank_or_control(text) {
            return Err(Skip::Empty);
        }
        let Some(base_id) = self.select_primary(weight) else {
            return Err(Skip::Empty);
        };
        let runs = self.split_runs(text, base_id);
        let size_f = f64::from(size);
        let mut builder = PathBuilder::new();
        let mut pen_x = 0.0_f64;

        for i in 0..runs {
            let (id, start, end) = self.runs[i];
            let sub = &text[start..end];
            self.append_run(id, weight, sub, size_f, &mut pen_x, &mut builder)?;
        }

        if pen_x <= 0.0 {
            return Err(Skip::Empty);
        }
        let path = builder.finish().ok_or(Skip::Empty)?;
        Ok(ShapedPath { path, width: pen_x })
    }

    fn select_primary(&mut self, weight: u32) -> Option<ID> {
        if let Some(&id) = self.selected.get(&weight) {
            return id;
        }
        let query = Query {
            families: &[Family::SansSerif, Family::Serif],
            weight: Weight(weight.min(u32::from(u16::MAX)) as u16),
            stretch: Stretch::Normal,
            style: Style::Normal,
        };
        let id = self.db.query(&query);
        self.selected.insert(weight, id);
        id
    }

    fn load_face(&mut self, id: ID) -> Option<&mut LoadedFace> {
        let db = &self.db;
        self.loaded
            .entry(id)
            .or_insert_with(|| LoadedFace::new(id, db))
            .as_mut()
    }

    fn split_runs(&mut self, text: &str, base_id: ID) -> usize {
        self.runs.clear();
        let all_in_base = self
            .load_face(base_id)
            .is_some_and(|face| text.chars().all(|ch| face.has_char(ch)));
        if all_in_base {
            self.runs.push((base_id, 0, text.len()));
            return 1;
        }
        let mut current: Option<(ID, usize)> = None;
        for (idx, ch) in text.char_indices() {
            let in_base = self
                .load_face(base_id)
                .is_some_and(|face| face.has_char(ch));
            let id = if in_base {
                base_id
            } else {
                self.find_fallback(base_id, ch).unwrap_or(base_id)
            };
            match current {
                Some((cur_id, _)) if cur_id == id => {}
                Some((cur_id, start)) => {
                    self.runs.push((cur_id, start, idx));
                    current = Some((id, idx));
                }
                None => current = Some((id, idx)),
            }
        }
        if let Some((cur_id, start)) = current {
            self.runs.push((cur_id, start, text.len()));
        }
        self.runs.len()
    }

    fn find_fallback(&mut self, base_id: ID, ch: char) -> Option<ID> {
        if let Some(&cached) = self.char_fallbacks.get(&(base_id, ch)) {
            return cached;
        }
        // Check recently used fallback faces first so repeated CJK/symbol runs avoid full scans.
        let recent = self.recent_fallbacks.iter().copied().find(|&id| {
            id != base_id
                && self
                    .db
                    .with_face_data(id, |d, i| face_has_char(d, i, ch))
                    .unwrap_or(false)
        });
        let found = recent.or_else(|| self.scan_fallback(base_id, ch));
        if let Some(id) = found {
            if !self.recent_fallbacks.contains(&id) {
                self.recent_fallbacks.push(id);
            }
        }
        self.char_fallbacks.insert((base_id, ch), found);
        found
    }

    fn scan_fallback(&self, base_id: ID, ch: char) -> Option<ID> {
        let base_face = self.db.face(base_id)?;
        // Prefer exact style + weight, then matching style, then any face with the glyph.
        let mut style_match: Option<ID> = None;
        let mut any_match: Option<ID> = None;

        for face in self.db.faces() {
            if face.id == base_id {
                continue;
            }
            let exact = face.style == base_face.style
                && face.weight == base_face.weight
                && face.stretch == base_face.stretch;
            if !exact && style_match.is_some() && face.style == base_face.style {
                continue;
            }
            if !exact && any_match.is_some() && face.style != base_face.style {
                continue;
            }
            let has = self
                .db
                .with_face_data(face.id, |d, i| face_has_char(d, i, ch))
                .unwrap_or(false);
            if !has {
                continue;
            }
            if exact {
                return Some(face.id);
            }
            if face.style == base_face.style {
                style_match = Some(face.id);
            } else {
                any_match = Some(face.id);
            }
        }
        style_match.or(any_match)
    }

    fn shape_run_advance(&mut self, id: ID, weight: u32, text: &str, size: f64) -> Option<f64> {
        let db = &self.db;
        let face = self
            .loaded
            .entry(id)
            .or_insert_with(|| LoadedFace::new(id, db))
            .as_mut()?;
        let upem = f64::from(face.units_per_em);
        let instance = face.instance(weight);
        shape_into(&mut self.buffer, instance, text);
        let scale = size / upem;
        let total: i64 = self
            .buffer
            .glyph_positions()
            .iter()
            .map(|p| i64::from(p.x_advance))
            .sum();
        Some(total as f64 * scale)
    }

    fn append_run(
        &mut self,
        id: ID,
        weight: u32,
        text: &str,
        size: f64,
        pen_x: &mut f64,
        builder: &mut PathBuilder,
    ) -> Result<(), Skip> {
        let db = &self.db;
        let Some(face) = self
            .loaded
            .entry(id)
            .or_insert_with(|| LoadedFace::new(id, db))
            .as_mut()
        else {
            return Ok(());
        };
        let upem = f64::from(face.units_per_em);
        let instance = face.instance(weight);
        shape_into(&mut self.buffer, instance, text);
        let scale = size / upem;

        let infos = self.buffer.glyph_infos();
        let positions = self.buffer.glyph_positions();
        for (info, pos) in infos.iter().zip(positions.iter()) {
            let gid = info.glyph_id;
            if gid != 0 && is_color_glyph(&instance.font, GlyphId::new(gid)) {
                return Err(Skip::ColorGlyph);
            }
            if let Some(outline) = instance.outline(gid) {
                let gx = (*pen_x + f64::from(pos.x_offset) * scale) as f32;
                let gy = (-(f64::from(pos.y_offset) * scale)) as f32;
                let sf = scale as f32;
                // Font outlines use Y-up; tiny_skia canvas uses Y-down.
                let ts = Transform::from_row(sf, 0.0, 0.0, -sf, gx, gy);
                if let Some(placed) = outline.clone().transform(ts) {
                    builder.push_path(&placed);
                }
            }
            *pen_x += f64::from(pos.x_advance) * scale;
        }
        Ok(())
    }
}

impl LoadedFace {
    fn new(id: ID, db: &Database) -> Option<Self> {
        let font = match db.face_source(id)? {
            (Source::Binary(data), index) => skrifa::Font::new(data, index),
            (Source::SharedFile(_, data), index) => skrifa::Font::new(data, index),
            _ => db.with_face_data(id, |data, index| skrifa::Font::new(data.to_vec(), index))?,
        }?;
        let upem = font.metrics().raw_units_per_em;
        if !(16..=16384).contains(&upem) {
            return None;
        }
        let has_wght = font.axes().get_by_tag(Tag::new(b"wght")).is_some();
        Some(Self {
            font,
            units_per_em: upem,
            has_wght,
            instances: HashMap::new(),
        })
    }

    fn has_char(&self, ch: char) -> bool {
        self.font
            .charmap()
            .map_unicode(ch)
            .is_some_and(|gid| gid.to_u32() != 0)
    }

    fn instance(&mut self, weight: u32) -> &mut FaceInstance {
        let key = if self.has_wght {
            weight.min(u32::from(u16::MAX)) as u16
        } else {
            0
        };
        let base = &self.font;
        let has_wght = self.has_wght;
        self.instances.entry(key).or_insert_with(|| {
            let font = if has_wght {
                base.instance_builder()
                    .variations([Variation::new(Tag::new(b"wght"), f32::from(key))])
                    .build()
            } else {
                base.clone()
            };
            FaceInstance {
                font,
                plans: Vec::new(),
                outlines: HashMap::new(),
            }
        })
    }
}

impl FaceInstance {
    fn outline(&mut self, gid: u32) -> Option<&Path> {
        let font = &self.font;
        self.outlines
            .entry(gid)
            .or_insert_with(|| extract_outline(font, GlyphId::new(gid)))
            .as_ref()
    }
}

fn shape_into(buffer: &mut harfrust::Buffer, instance: &mut FaceInstance, text: &str) {
    buffer.clear();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    if buffer.direction() == harfrust::Direction::Invalid {
        buffer.set_direction(harfrust::Direction::LeftToRight);
    }
    let direction = buffer.direction();
    let script = buffer.script();
    let language = buffer.language();
    let key = harfrust::ShapePlanKey::new(&instance.font, script, direction).language(language);
    let plan = match instance.plans.iter().position(|p| key.matches(p)) {
        Some(idx) => &instance.plans[idx],
        None => {
            instance.plans.push(harfrust::ShapePlan::new(
                &instance.font,
                direction,
                script,
                language,
                &[],
            ));
            match instance.plans.last() {
                Some(p) => p,
                None => return,
            }
        }
    };
    let shaper = harfrust::ShaperFont::new(&instance.font);
    let _ = harfrust::shape(
        &shaper,
        buffer,
        harfrust::ShapeOptions::new().plan(Some(plan)),
    );
}

fn extract_outline(font: &skrifa::Font, glyph_id: GlyphId) -> Option<Path> {
    let outline = font.outline_glyphs().get(glyph_id)?;
    let mut builder = OutlineSink(PathBuilder::new());
    outline
        .draw(&DrawOptions::default(), DrawMemory::Scratch, &mut builder)
        .ok()?;
    builder.0.finish()
}

struct OutlineSink(PathBuilder);

impl PathSink for OutlineSink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.0.quad_to(cx0, cy0, x, y);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.0.cubic_to(cx0, cy0, cx1, cy1, x, y);
    }

    fn close(&mut self) {
        self.0.close();
    }
}

fn is_color_glyph(font: &skrifa::Font, glyph_id: GlyphId) -> bool {
    if !font.color_glyphs().is_empty() && font.color_glyphs().get(glyph_id).is_some() {
        return true;
    }
    if !font.bitmap_strikes().is_empty()
        && font
            .bitmap_strikes()
            .select_bitmap(glyph_id, None)
            .is_some()
    {
        return true;
    }
    font.tables()
        .svg()
        .ok()
        .and_then(|svg| svg.glyph_data(glyph_id))
        .is_some()
}

fn face_has_char(data: &[u8], index: u32, ch: char) -> bool {
    FontRef::from_index(data, index)
        .ok()
        .and_then(|font| Charmap::new(&font).map(ch))
        .is_some_and(|gid| gid.to_u32() != 0)
}

fn is_blank_or_control(text: &str) -> bool {
    text.is_empty() || text.chars().all(char::is_control)
}
