use ab_glyph::{point, Font, FontRef, GlyphId, ScaleFont};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;
type Face = FontRef<'static>;
fn inter(index: usize) -> &'static Face {
    static FAMILY: OnceLock<[Face; 3]> = OnceLock::new();
    &FAMILY.get_or_init(|| {
        [
            FontRef::try_from_slice(include_bytes!("../fonts/Inter-Regular.ttf")).unwrap(),
            FontRef::try_from_slice(include_bytes!("../fonts/Inter-Medium.ttf")).unwrap(),
            FontRef::try_from_slice(include_bytes!("../fonts/Inter-SemiBold.ttf")).unwrap(),
        ]
    })[index]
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
fn layout(s: &str, face: usize, size: f32, limit: f32) -> (Vec<(GlyphId, f32)>, f32) {
    let font = inter(face);
    let scaled = font.as_scaled(size * font.height_unscaled() / font.units_per_em().unwrap());
    let mut line: Vec<(GlyphId, f32)> = Vec::new();
    let mut x = 0.;
    let fixed = s.len() >= 8
        && s.as_bytes()
            .iter()
            .all(|c| c.is_ascii_digit() || *c == b':')
        && s.contains(':');
    let advance = scaled.h_advance(scaled.glyph_id('0'));
    let mut last = None;
    for ch in s.chars() {
        let id = scaled.glyph_id(ch);
        if id.0 == 0 {
            continue;
        }
        if let Some(prev) = last {
            if !fixed {
                x += scaled.kern(prev, id);
            }
        }
        let w = scaled.h_advance(id);
        let step = if fixed && ch.is_ascii_digit() {
            advance
        } else {
            w
        };
        if x + step > limit + 0.5 {
            let end = scaled.glyph_id('…');
            let ew = scaled.h_advance(end);
            while x + ew > limit && !line.is_empty() {
                x = line.pop().unwrap().1;
            }
            line.push((end, x));
            x += ew;
            break;
        }
        line.push((id, x + (step - w) * 0.5));
        x += step;
        last = Some(id);
    }
    (line, x)
}
pub fn measure(s: &str, index: usize, px: f32) -> f32 {
    layout(s, index, px, f32::INFINITY).1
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
    for (id, x) in line {
        let glyph = id.with_scale_and_position(scaled.scale(), point(x + 2., baseline));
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
