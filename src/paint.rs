use crate::typeface;
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::{Gdi::*, GdiPlus::*};
use windows_sys::Win32::UI::Shell::{IUnknown_AtomicRelease, SHCreateMemStream};

pub struct Flags {
    bitmap: *mut GpBitmap,
}
impl Flags {
    pub fn load() -> Option<Self> {
        let png = include_bytes!("../assets/flags.png");
        unsafe {
            let mut stream = SHCreateMemStream(png.as_ptr(), png.len() as u32);
            if stream.is_null() {
                return None;
            }
            let mut bitmap = null_mut();
            if GdipCreateBitmapFromStream(stream, &mut bitmap) != 0 {
                IUnknown_AtomicRelease(&mut stream);
                return None;
            }
            // Convert once to premultiplied BGRA, not on each scaled tile draw.
            let mut atlas = null_mut();
            let status = GdipCloneBitmapAreaI(0, 0, 1280, 1280, 0xe200b, bitmap, &mut atlas);
            GdipDisposeImage(bitmap.cast());
            IUnknown_AtomicRelease(&mut stream);
            (status == 0).then(|| Self { bitmap: atlas })
        }
    }
    pub fn draw(&self, c: &Canvas, tile: usize, x: f32, y: f32, radius: f32) {
        let sx = (tile % 16 * 80 + 4) as f32;
        let sy = (tile / 16 * 80 + 4) as f32;
        unsafe {
            let mut state = 0;
            GdipSaveGraphics(c.g, &mut state);
            GdipSetInterpolationMode(c.g, InterpolationModeHighQualityBicubic);
            GdipSetPixelOffsetMode(c.g, PixelOffsetModeHalf);
            GdipDrawImageRectRect(
                c.g,
                self.bitmap.cast(),
                x - radius,
                y - radius,
                radius * 2.,
                radius * 2.,
                sx,
                sy,
                72.,
                72.,
                UnitPixel,
                std::ptr::null(),
                0,
                null_mut(),
            );
            GdipRestoreGraphics(c.g, state);
        }
    }
}
impl Drop for Flags {
    fn drop(&mut self) {
        unsafe {
            GdipDisposeImage(self.bitmap.cast());
        }
    }
}

pub struct Fonts(Vec<windows_sys::Win32::Foundation::HANDLE>);
impl Fonts {
    pub fn load() -> Self {
        let mut handles = Vec::new();
        for bytes in [include_bytes!("../fonts/Inter-Regular.ttf").as_slice()] {
            let mut count = 0;
            let h = unsafe {
                AddFontMemResourceEx(
                    bytes.as_ptr().cast(),
                    bytes.len() as u32,
                    null_mut(),
                    &mut count,
                )
            };
            if !h.is_null() {
                handles.push(h)
            }
        }
        Self(handles)
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for h in self.0.drain(..) {
                RemoveFontMemResourceEx(h);
            }
        }
    }
}
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect(pub f32, pub f32, pub f32, pub f32);
impl Rect {
    pub fn inside(self, x: f32, y: f32) -> bool {
        x >= self.0 && x < self.0 + self.2 && y >= self.1 && y < self.1 + self.3
    }
    pub fn shrink(self, a: f32) -> Rect {
        Rect(self.0 + a, self.1 + a, self.2 - 2. * a, self.3 - 2. * a)
    }
}
pub const fn gray(v: u32) -> u32 {
    0xff000000 | v * 0x010101
}
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    gray(
        ((a & 255) as f32 * (1. - t) + (b & 255) as f32 * t)
            .round()
            .clamp(0., 255.) as u32,
    )
}
pub fn fade(col: u32, alpha: u32) -> u32 {
    (col & 0xffffff) | (alpha.min(255) << 24)
}
#[derive(Default)]
struct Dots {
    scale: f32,
    width: i32,
    height: i32,
    pixels: Vec<u32>,
    ink: u32,
}
thread_local! {static MAP:std::cell::RefCell<Dots>=std::cell::RefCell::new(Dots::default());}
impl Dots {
    fn new(scale: f32, ink: u32) -> Self {
        let width = (1000. * scale).ceil() as i32;
        let height = (488. * scale).ceil() as i32;
        let mut pixels = vec![0u32; (width * height) as usize];
        let r = 1.42 * scale;
        for row in crate::earth::EARTH.chunks_exact(3) {
            let y = row[1] as f32;
            for off in (0..=row[2]).step_by(6) {
                let x = (row[0] + off) as f32;
                let opacity = map_opacity(x, y) * 46.;
                if opacity <= 0. {
                    continue;
                }
                let cx = x * scale;
                let cy = (y + 56.42) * scale;
                for py in ((cy - r - 1.) as i32).max((73. * scale) as i32)
                    ..((cy + r + 1.).ceil() as i32).min(height)
                {
                    for px in
                        ((cx - r - 1.) as i32).max(0)..((cx + r + 1.).ceil() as i32).min(width)
                    {
                        let d = ((px as f32 + 0.5 - cx).powi(2) + (py as f32 + 0.5 - cy).powi(2))
                            .sqrt();
                        let a = ((r + 0.5 - d).clamp(0., 1.) * opacity).round() as u32;
                        pixels[(py * width + px) as usize] =
                            (a << 24) | (((ink & 255) * a + 127) / 255) * 0x10101;
                    }
                }
            }
        }
        Self {
            scale,
            width,
            height,
            pixels,
            ink,
        }
    }
}
fn map_opacity(x: f32, y: f32) -> f32 {
    ((x - 500.).abs() / 120. - 1.48).clamp(0., 1.)
        * ((y - 18.) / 90.).clamp(0., 1.)
        * ((423. - y) / 90.).clamp(0., 1.)
}
pub struct Canvas {
    pub g: *mut GpGraphics,
    pub bg: u32,
    pub ink: u32,
    pub muted: u32,
    pub card: u32,
    pub line: u32,
    pub hi: u32,
    scale: f32,
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteGraphics(self.g);
        }
    }
}
impl Canvas {
    pub unsafe fn new(dc: HDC, dark: bool, scale: f32) -> Self {
        let mut g = null_mut();
        GdipCreateFromHDC(dc, &mut g);
        GdipSetPageUnit(g, UnitPixel);
        GdipScaleWorldTransform(g, scale, scale, MatrixOrderPrepend);
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        let [bg, ink, muted, card, line, hi] = if dark {
            [16, 250, 176, 28, 44, 40]
        } else {
            [255, 10, 95, 246, 225, 235]
        };
        Self {
            g,
            scale,
            bg: gray(bg),
            ink: gray(ink),
            muted: gray(muted),
            card: gray(card),
            line: gray(line),
            hi: gray(hi),
        }
    }
    pub fn clear(&self) {
        unsafe {
            GdipGraphicsClear(self.g, self.bg);
        }
    }
    pub fn width(&self, s: &str, size: f32, bold: bool) -> f32 {
        typeface::measure(s, typeface::face(bold, size), size * self.scale) / self.scale
    }
    pub fn text(&self, s: &str, r: Rect, size: f32, bold: bool, c: u32, align: i32) {
        if r.2 <= 0. || s.is_empty() {
            return;
        }
        let scale = self.scale;
        typeface::with_mask(
            s,
            typeface::face(bold, size),
            size * scale,
            r.2 * scale,
            |mask| unsafe {
                let w = mask.width as i32;
                let h = mask.height as i32;
                let dx = match align {
                    1 => (r.2 * scale - w as f32) * 0.5,
                    2 => r.2 * scale - w as f32 + 2.,
                    _ => -2.,
                };
                let x = (r.0 * scale + dx).round() as i32;
                let y = ((r.1 + r.3 * 0.5) * scale - h as f32 * 0.5).round() as i32;
                let mut pixels = mask
                    .pixels
                    .iter()
                    .map(|&v| {
                        let a = v as u32;
                        (a << 24) | (((c & 255) * a + 127) / 255) * 0x010101
                    })
                    .collect::<Vec<_>>();
                self.blit(&mut pixels, x, y, w, h);
            },
        )
    }
    unsafe fn blit(&self, pixels: &mut [u32], x: i32, y: i32, w: i32, h: i32) {
        let mut bitmap = null_mut();
        if GdipCreateBitmapFromScan0(
            w,
            h,
            4 * w,
            0xe200b,
            pixels.as_mut_ptr().cast(),
            &mut bitmap,
        ) == 0
        {
            let mut state = 0;
            GdipSaveGraphics(self.g, &mut state);
            GdipResetWorldTransform(self.g);
            GdipSetInterpolationMode(self.g, InterpolationModeNearestNeighbor);
            GdipSetPixelOffsetMode(self.g, PixelOffsetModeHalf);
            GdipDrawImageRectRectI(
                self.g,
                bitmap.cast(),
                x,
                y,
                w,
                h,
                0,
                0,
                w,
                h,
                UnitPixel,
                std::ptr::null(),
                0,
                null_mut(),
            );
            GdipRestoreGraphics(self.g, state);
            GdipDisposeImage(bitmap.cast());
        }
    }
    pub fn center(&self, s: &str, r: Rect, size: f32, bold: bool, c: u32) {
        self.text(s, r, size, bold, c, 1)
    }
    pub fn rounded(&self, r: Rect, radius: f32, c: u32) {
        unsafe {
            let Rect(x, y, w, h) = r;
            let d = (radius * 2.).min(w).min(h);
            let mut b = null_mut();
            GdipCreateSolidFill(c, &mut b);
            if d < 1. {
                GdipFillRectangle(self.g, b.cast(), x, y, w, h);
            } else {
                let mut path = null_mut();
                GdipCreatePath(FillModeWinding, &mut path);
                for (xx, yy, start) in [
                    (x, y, 180.),
                    (x + w - d, y, 270.),
                    (x + w - d, y + h - d, 0.),
                    (x, y + h - d, 90.),
                ] {
                    GdipAddPathArc(path, xx, yy, d, d, start, 90.);
                }
                GdipClosePathFigure(path);
                GdipFillPath(self.g, b.cast(), path);
                GdipDeletePath(path);
            }
            GdipDeleteBrush(b.cast());
        }
    }
    pub fn dot(&self, x: f32, y: f32, r: f32, c: u32) {
        unsafe {
            let mut b = null_mut();
            GdipCreateSolidFill(c, &mut b);
            GdipFillEllipse(self.g, b.cast(), x - r, y - r, 2. * r, 2. * r);
            GdipDeleteBrush(b.cast());
        }
    }
    pub fn stroke(&self, pts: &[(f32, f32)], w: f32, c: u32) {
        unsafe {
            if pts.len() < 2 {
                return;
            }
            let mut p = null_mut();
            GdipCreatePen1(c, w, UnitWorld, &mut p);
            GdipSetPenStartCap(p, LineCapRound);
            GdipSetPenEndCap(p, LineCapRound);
            GdipSetPenLineJoin(p, LineJoinRound);
            let v = pts
                .iter()
                .map(|&(x, y)| PointF { X: x, Y: y })
                .collect::<Vec<_>>();
            GdipDrawLines(self.g, p, v.as_ptr(), v.len() as i32);
            GdipDeletePen(p);
        }
    }
    pub fn arc(&self, x: f32, y: f32, r: f32, start: f32, angle: f32, width: f32, c: u32) {
        unsafe {
            let mut p = null_mut();
            GdipCreatePen1(c, width, UnitWorld, &mut p);
            GdipSetPenStartCap(p, LineCapRound);
            GdipSetPenEndCap(p, LineCapRound);
            GdipDrawArc(self.g, p, x - r, y - r, r * 2., r * 2., start, angle);
            GdipDeletePen(p);
        }
    }
    pub fn earth(&self, active: bool, pos: f32) {
        unsafe {
            MAP.with(|m| {
                let mut dots = m.borrow_mut();
                if dots.scale != self.scale || dots.ink != self.ink {
                    *dots = Dots::new(self.scale, self.ink);
                }
                let (w, h) = (dots.width, dots.height);
                self.blit(&mut dots.pixels, 0, 0, w, h);
            });
            if !active {
                return;
            }
            for (x, y, k) in [(135., 158., 0.005), (822., 185., -0.004)] {
                for i in -28..28 {
                    let t = i as f32 * 9.;
                    let pt = |u: f32| (x + u, y + 56. + k * u * u + u * 0.49);
                    let (a, b) = pt(t);
                    if (0.0..=1000.).contains(&a) && b > 73. && b < 475. {
                        self.stroke(
                            &[(a, b), pt(t + 4.)],
                            1.45,
                            fade(self.ink, (map_opacity(a, b - 56.) * 149.) as u32),
                        );
                    }
                }
                let pulse = (pos * std::f32::consts::PI / 1.2).sin();
                self.dot(
                    x,
                    y + 56.,
                    13. + pulse,
                    fade(self.ink, (30. + pulse * 9.) as u32),
                );
                self.dot(x, y + 56., 7., self.bg);
                self.dot(x, y + 56., 4.8, self.ink);
            }
        }
    }
    pub fn terminal(&self, x: f32, y: f32, col: u32) {
        self.stroke(&[(x - 7., y - 5.), (x - 2., y), (x - 7., y + 5.)], 1.9, col);
        self.stroke(&[(x + 1., y + 5.), (x + 8., y + 5.)], 1.9, col);
    }
    pub fn check(&self, x: f32, y: f32, r: f32, bg: u32, fg: u32) {
        self.dot(x, y, r, bg);
        self.stroke(
            &[
                (x - r * 0.46, y),
                (x - r * 0.12, y + r * 0.34),
                (x + r * 0.48, y - r * 0.32),
            ],
            1.8,
            fg,
        );
    }
    pub fn star(&self, x: f32, y: f32, full: bool, col: u32) {
        let points = (0..=10)
            .map(|i| {
                let r = if i % 2 == 0 { 9.5 } else { 4.7 };
                let (s, c) = (std::f32::consts::PI * i as f32 / 5.).sin_cos();
                (x + r * s, y - r * c)
            })
            .collect::<Vec<_>>();
        if full {
            unsafe {
                let vertices = points
                    .iter()
                    .map(|(x, y)| PointF { X: *x, Y: *y })
                    .collect::<Vec<_>>();
                let mut brush = null_mut();
                GdipCreateSolidFill(self.ink, &mut brush);
                GdipFillPolygon(self.g, brush.cast(), vertices.as_ptr(), 10, FillModeWinding);
                GdipDeleteBrush(brush.cast());
            }
        }
        self.stroke(&points, 1.55, if full { self.ink } else { col });
    }
    pub fn graph(&self, r: Rect, values: &[Option<f32>], big: bool) {
        let peak = values.iter().flatten().copied().fold(0.001f32, f32::max);
        if big {
            for i in 0..5 {
                self.rounded(Rect(r.0, r.1 + r.3 * i as f32 / 4., r.2, 1.), 0., self.line)
            }
        }
        if values.iter().flatten().count() == 0 {
            if big {
                self.center("Пока нет измерений", r, 15., false, self.muted)
            } else {
                self.stroke(
                    &[(r.0, r.1 + r.3 * 0.75), (r.0 + r.2, r.1 + r.3 * 0.75)],
                    1.4,
                    self.line,
                )
            }
            return;
        }
        let mut points = Vec::new();
        for (i, v) in values.iter().enumerate() {
            let x = r.0 + r.2 * i as f32 / (values.len().max(2) - 1) as f32;
            if let Some(val) = v {
                points.push((x, r.1 + r.3 * (0.94 - 0.88 * val / peak)));
            } else if !points.is_empty() {
                self.stroke(&points, 1.7, self.ink);
                points.clear()
            }
        }
        if let Some(&(x, y)) = points.last() {
            self.stroke(&points, if big { 2.1 } else { 1.5 }, self.ink);
            self.dot(x, y, if big { 3.2 } else { 2. }, self.ink);
        }
    }
}
