//! Draws the keyboard into memory.

use ab_glyph::{point, Font, FontRef, GlyphId, PxScale, ScaleFont};

use crate::{
    board::Board,
    config::{Color, Colors},
    layout::{Action, Area, Key, Modifier},
};

/// Space around each key and roundness of its corners, in logical pixels.
const MARGIN: f64 = 2.5;
const RADIUS: f64 = 6.0;

/// Everything about a key that can change how it looks.
#[derive(Debug, Clone, PartialEq)]
struct Look {
    area: Area,
    label: String,
    fill: Color,
    text: Color,
    underlined: bool,
}

/// A rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Damage {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub struct Canvas {
    font: FontRef<'static>,
    colors: Colors,
    /// Logical size.
    size: (u32, u32),
    scale: u32,
    pixels: Vec<u8>,
    /// How each key was last drawn.
    looks: Vec<Look>,
}

impl Canvas {
    pub fn new(colors: Colors) -> Self {
        let font = FontRef::try_from_slice(include_bytes!("../assets/DejaVuSans.ttf"))
            .expect("the built-in font is valid");
        Self {
            font,
            colors,
            size: (0, 0),
            scale: 1,
            pixels: Vec::new(),
            looks: Vec::new(),
        }
    }

    /// Use other colors from the next drawing on.
    pub fn set_colors(&mut self, colors: Colors) {
        if self.colors != colors {
            self.colors = colors;
            // This has it paint everything again.
            self.looks.clear();
        }
    }

    /// Size in physical pixels.
    pub fn physical_size(&self) -> (u32, u32) {
        (self.size.0 * self.scale, self.size.1 * self.scale)
    }

    /// Rows of blue, green, red, unused bytes.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Bring the picture up to date. Returns the parts that changed.
    pub fn draw<P: Copy + PartialEq>(
        &mut self,
        board: &Board<P>,
        size: (u32, u32),
        scale: u32,
    ) -> Vec<Damage> {
        let keys = &board.layout().keys;
        let looks: Vec<_> = keys
            .iter()
            .enumerate()
            .map(|(index, key)| self.look(board, index, key, size))
            .collect();
        let everything = (self.size, self.scale) != (size, scale)
            || looks.len() != self.looks.len()
            || looks.iter().zip(&self.looks).any(|(a, b)| a.area != b.area);
        if everything {
            self.size = size;
            self.scale = scale;
            let (width, height) = self.physical_size();
            self.pixels = self
                .colors
                .background
                .repeat(width as usize * height as usize);
        }

        let mut damage = Vec::new();
        for (index, look) in looks.iter().enumerate() {
            if everything || self.looks[index] != *look {
                damage.push(self.draw_key(look.area, look));
            }
        }
        if everything {
            let (width, height) = self.physical_size();
            damage = vec![Damage {
                x: 0,
                y: 0,
                width: width as i32,
                height: height as i32,
            }];
        }
        self.looks = looks;
        damage
    }

    fn look<P: Copy + PartialEq>(
        &self,
        board: &Board<P>,
        index: usize,
        key: &Key,
        size: (u32, u32),
    ) -> Look {
        let on = match key.action {
            Action::Modifier(modifier) => board.is_on(modifier),
            _ => false,
        };
        let colors = &self.colors;
        let (fill, text) = if board.is_pressed(index) {
            (colors.pressed, colors.pressed_text)
        } else if on {
            (colors.active, colors.active_text)
        } else if key.is_character() {
            (colors.key, None)
        } else {
            (colors.special, colors.special_text)
        };
        Look {
            area: key.area(f64::from(size.0), f64::from(size.1)),
            label: key.label(board.is_on(Modifier::Shift)).to_string(),
            fill,
            text: text.unwrap_or(colors.text),
            underlined: matches!(key.action, Action::Modifier(m) if board.is_locked(m)),
        }
    }

    /// Repaint a key and the space around it.
    fn draw_key(&mut self, area: Area, look: &Look) -> Damage {
        let scale = f64::from(self.scale);
        let left = (area.x * scale).round() as i32;
        let top = (area.y * scale).round() as i32;
        let right = ((area.x + area.width) * scale).round() as i32;
        let bottom = ((area.y + area.height) * scale).round() as i32;
        let cell = Damage {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        };
        for y in top..bottom {
            for x in left..right {
                self.blend(x, y, self.colors.background, 1.0);
            }
        }
        let margin = (MARGIN * scale).round() as i32;
        let key = Damage {
            x: left + margin,
            y: top + margin,
            width: cell.width - 2 * margin,
            height: cell.height - 2 * margin,
        };
        self.fill_rounded(key, RADIUS * scale, look.fill);
        self.draw_label(key, &look.label, look.text);
        if look.underlined {
            let thickness = (2.0 * scale) as i32;
            let line = Damage {
                x: key.x + key.width / 3,
                y: key.y + key.height - 4 * thickness,
                width: key.width / 3,
                height: thickness,
            };
            self.fill_rounded(line, scale, look.text);
        }
        cell
    }

    fn fill_rounded(&mut self, r: Damage, radius: f64, color: Color) {
        let radius = radius.min(f64::from(r.width.min(r.height)) / 2.0).max(0.0);
        for y in 0..r.height {
            for x in 0..r.width {
                // Distance into the corner square, if in one.
                let inset = |at: i32, length: i32| {
                    let at = f64::from(at) + 0.5;
                    (radius - at)
                        .max(at - (f64::from(length) - radius))
                        .max(0.0)
                };
                let distance = inset(x, r.width).hypot(inset(y, r.height));
                let cover = (radius - distance + 0.5).clamp(0.0, 1.0);
                self.blend(r.x + x, r.y + y, color, cover as f32);
            }
        }
    }

    fn draw_label(&mut self, key: Damage, label: &str, color: Color) {
        // Words are smaller than characters, and have to fit.
        let share = if label.chars().count() > 1 {
            0.32
        } else {
            0.46
        };
        let mut size = key.height as f32 * share;
        let width = |size: f32| {
            let font = self.font.as_scaled(PxScale::from(size));
            label
                .chars()
                .map(|c| font.h_advance(font.glyph_id(c)))
                .sum::<f32>()
        };
        let room = key.width as f32 * 0.9;
        if width(size) > room {
            size *= room / width(size);
        }
        let font = self.font.as_scaled(PxScale::from(size));
        let mut x = key.x as f32 + (key.width as f32 - width(size)) / 2.0;
        // Centre on the height of a capital letter, so that all labels in a row
        // line up.
        let capital = font.glyph_id('H').with_scale(size);
        let capital = self
            .font
            .outline_glyph(capital)
            .map_or(size * 0.7, |outline| -outline.px_bounds().min.y);
        let baseline = key.y as f32 + (key.height as f32 + capital) / 2.0;
        let mut dots = Vec::new();
        for c in label.chars() {
            let id: GlyphId = font.glyph_id(c);
            let glyph = id.with_scale_and_position(size, point(x, baseline));
            x += font.h_advance(id);
            if let Some(outline) = self.font.outline_glyph(glyph) {
                let bounds = outline.px_bounds();
                outline.draw(|dx, dy, cover| {
                    dots.push((
                        bounds.min.x as i32 + dx as i32,
                        bounds.min.y as i32 + dy as i32,
                        cover,
                    ));
                });
            }
        }
        for (x, y, cover) in dots {
            self.blend(x, y, color, cover);
        }
    }

    fn blend(&mut self, x: i32, y: i32, color: Color, cover: f32) {
        let (width, height) = self.physical_size();
        if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
            return;
        }
        let start = (y as usize * width as usize + x as usize) * 4;
        for (old, new) in self.pixels[start..start + 4].iter_mut().zip(color) {
            let mixed = f32::from(*old) * (1.0 - cover) + f32::from(new) * cover;
            *old = mixed.round() as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn only_changed_keys_are_redrawn() {
        let config = Config::default();
        let mut board: Board<u32> = Board::new(config.letters, config.symbols);
        let mut canvas = Canvas::new(config.colors.clone());
        let size = (1250, 300);
        let all = canvas.draw(&board, size, 2);
        assert_eq!((all.len(), all[0].width, all[0].height), (1, 2500, 600));
        assert_eq!(canvas.pixels().len(), 2500 * 600 * 4);
        assert_eq!(canvas.draw(&board, size, 2), []);

        let q = board.layout().keys.iter().position(|k| k.name == "q");
        board.press(0, q.unwrap());
        let changed = canvas.draw(&board, size, 2);
        assert_eq!(changed.len(), 1);
        let start = ((changed[0].y + 60) * 2500 + changed[0].x + 20) as usize * 4;
        assert_eq!(canvas.pixels()[start..start + 4], config.colors.pressed);

        canvas.set_colors(config.light_colors.clone());
        assert_eq!(canvas.draw(&board, size, 2), all);
        assert_eq!(canvas.pixels()[..4], config.light_colors.background);
        assert_eq!(
            canvas.pixels()[start..start + 4],
            config.light_colors.pressed
        );
        canvas.set_colors(config.light_colors);
        assert_eq!(canvas.draw(&board, size, 2), []);
    }

    #[test]
    fn special_keys_can_have_their_own_text_color() {
        let mut config = Config::default();
        let red = [0, 0, 255, 255];
        config.colors.special_text = Some(red);
        let mut board: Board<u32> = Board::new(config.letters, config.symbols);
        let mut canvas = Canvas::new(config.colors.clone());
        let find = |board: &Board<u32>, name: &str| {
            let mut keys = board.layout().keys.iter();
            keys.position(|k| k.name == name).unwrap()
        };
        let (q, tab) = (find(&board, "q"), find(&board, "tab"));
        canvas.draw(&board, (1250, 300), 1);
        assert_eq!(canvas.looks[tab].text, red);
        assert_eq!(canvas.looks[q].text, config.colors.text);
        assert!(canvas.pixels().chunks(4).any(|pixel| pixel == red));
        // While pressed, a key has the text of pressed keys.
        board.press(0, tab);
        canvas.draw(&board, (1250, 300), 1);
        assert_eq!(canvas.looks[tab].text, config.colors.text);
    }

    #[test]
    fn labels_have_glyphs() {
        let config = Config::default();
        let canvas = Canvas::new(config.colors);
        for key in config.letters.keys.iter().chain(&config.symbols.keys) {
            for c in key.label(false).chars().chain(key.label(true).chars()) {
                assert_ne!(canvas.font.glyph_id(c), GlyphId(0), "{c}");
            }
        }
    }
}
