use ab_glyph::{point, Font, FontRef, GlyphId, ScaleFont};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;
const FONTS: [&[u8]; 3] = [
    include_bytes!("../fonts/Inter-Regular.ttf"),
    include_bytes!("../fonts/Inter-Medium.ttf"),
    include_bytes!("../fonts/Inter-SemiBold.ttf"),
];
fn inter(index: usize) -> &'static FontRef<'static> {
    static FAMILY: OnceLock<[FontRef<'static>; 3]> = OnceLock::new();
    &FAMILY.get_or_init(|| FONTS.map(|bytes| FontRef::try_from_slice(bytes).unwrap()))[index]
}
pub fn face(bold: bool, size: f32) -> usize {
    if bold && size < 60. {
        2
    } else if size < 13. {
        0
    } else {
        1
    }
}
// Shape before rasterizing so the font's kerning and alternate glyphs
// participate in both text measurement and ellipsis placement.
fn layout(s: &str, face: usize, size: f32, limit: f32) -> (Vec<(GlyphId, f32, f32)>, f32) {
    use rustybuzz::{ttf_parser::Tag, Feature, UnicodeBuffer};
    static SHAPERS: OnceLock<[rustybuzz::Face<'static>; 3]> = OnceLock::new();
    let font = &SHAPERS
        .get_or_init(|| FONTS.map(|bytes| rustybuzz::Face::from_slice(bytes, 0).unwrap()))[face];
    let unit = size / font.units_per_em() as f32;
    let timer =
        s.len() >= 8 && s.contains(':') && s.bytes().all(|v| v.is_ascii_digit() || v == b':');
    let feature = Feature::new(
        Tag::from_bytes(if timer { b"tnum" } else { b"cv11" }),
        1,
        ..,
    );
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(s);
    let shaped = rustybuzz::shape(font, &[feature], buffer);
    let mut line: Vec<(GlyphId, f32, f32)> = Vec::with_capacity(shaped.len());
    let mut x = 0.;
    let spacing = if timer { 0. } else { -0.015 * size };
    for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
        if info.glyph_id == 0 {
            continue;
        }
        if !line.is_empty() && pos.x_advance != 0 {
            x += spacing;
        }
        let advance = pos.x_advance as f32 * unit;
        if x + advance > limit + 0.5 {
            let end = inter(face).glyph_id('…');
            let ew = inter(face).h_advance_unscaled(end) * unit;
            while x + ew > limit && !line.is_empty() {
                x = line.pop().unwrap().1;
            }
            line.push((end, x, 0.));
            x += ew;
            break;
        }
        line.push((
            GlyphId(info.glyph_id as u16),
            x + pos.x_offset as f32 * unit,
            -(pos.y_offset as f32) * unit,
        ));
        x += advance;
    }
    (line, x)
}
pub fn measure(s: &str, index: usize, px: f32) -> f32 {
    // The same names and status labels are measured on every animation frame.
    GLYPHS.with(|cache| {
        let mut c = cache.borrow_mut();
        let key = (s.to_owned(), index, px.to_bits());
        if let Some(&width) = c.widths.get(&key) {
            return width;
        }
        let width = layout(s, index, px, f32::INFINITY).1;
        if c.widths.len() >= 256 {
            c.widths.clear();
        }
        if s.len() <= 512 {
            c.widths.insert(key, width);
        }
        width
    })
}
pub struct Mask {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}
fn raster(s: &str, index: usize, px: f32, limit: f32) -> Mask {
    let font = inter(index);
    let scaled = font.as_scaled(px * font.height_unscaled() / font.units_per_em().unwrap());
    let (line, advance) = layout(s, index, px, limit);
    let width = advance.ceil() as usize + 4;
    let height = (scaled.height() + 4.).ceil() as usize;
    let baseline = (height as f32 * 0.5 + (scaled.ascent() + scaled.descent()) * 0.5).round();
    let mut pixels = vec![0u8; width * height];
    for (id, x, dy) in line {
        let glyph = id.with_scale_and_position(scaled.scale(), point(x + 2., baseline + dy));
        if let Some(outline) = font.outline_glyph(glyph) {
            let bounds = outline.px_bounds();
            outline.draw(|col, row, opacity| {
                let x = (bounds.min.x as i32 + col as i32) as usize;
                let y = (bounds.min.y as i32 + row as i32) as usize;
                if x < width && y < height {
                    let p = &mut pixels[y * width + x];
                    *p = p.saturating_add((opacity * 255.).round() as u8);
                }
            });
        }
    }
    Mask {
        width,
        height,
        pixels,
    }
}
#[derive(Default)]
struct Cache {
    widths: HashMap<(String, usize, u32), f32>,
    items: HashMap<(String, usize, u32, u32), Mask>,
    bytes: usize,
}
thread_local! {static GLYPHS:RefCell<Cache>=RefCell::new(Cache::default());}
pub fn clear_cache() {
    GLYPHS.with(|cache| *cache.borrow_mut() = Cache::default());
}
pub fn with_mask(text: &str, index: usize, px: f32, max: f32, draw: impl FnOnce(&Mask)) {
    GLYPHS.with(|cache| {
        let mut c = cache.borrow_mut();
        let k = (text.to_owned(), index, px.to_bits(), max.to_bits());
        if !c.items.contains_key(&k) {
            let mask = raster(text, index, px, max);
            if c.bytes > 900_000 || c.items.len() >= 256 {
                c.items.clear();
                c.bytes = 0;
            }
            c.bytes += mask.pixels.len();
            c.items.insert(k.clone(), mask);
        }
        draw(&c.items[&k]);
    })
}
